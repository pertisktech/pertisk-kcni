use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::sync::Arc;

use anyhow::{Context, Result};
use pertisk_common::rpc::{
    EndpointInfo, MapsInfo, PeerInfo, PolicyAllowInfo, PolicyEndpointInfo, Request, Response,
    ServiceInfo,
};
use pertisk_common::{Config, Ipam, GENEVE_MAX_MTU, GENEVE_OVERHEAD};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::Mutex;
use tracing::{error, info, warn};

use crate::bpf::{Dataplane, EndpointDump};
use crate::cni_install;
use crate::health;
use crate::k8s::{self, LocalPod};
use crate::net;
use crate::observe::{self, Hub, RingSource};
use crate::peers::{self, Peer};

pub type SharedState = Arc<Mutex<AgentState>>;

pub struct AgentState {
    pub cfg: Config,
    pub ipam: Ipam,
    pub dataplane: Option<Dataplane>,
    pub peers: Vec<Peer>,
    pub k8s: Option<k8s::Client>,
    pub policy_compile_failures: Arc<std::sync::atomic::AtomicU64>,
}

pub async fn serve(cfg: Config) -> Result<()> {
    std::fs::create_dir_all(&cfg.state_dir)?;
    if let Some(parent) = cfg.socket_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    if cfg.socket_path.exists() {
        std::fs::remove_file(&cfg.socket_path)?;
    }

    let mut cfg = cfg;
    let hub = Hub::new();
    health::spawn(cfg.health_addr.clone(), Arc::clone(&hub));

    if cfg.kubernetes && !cfg.ebpf_object.exists() {
        anyhow::bail!(
            "eBPF object {} not found; Kubernetes readiness requires the dataplane",
            cfg.ebpf_object.display()
        );
    }

    let k8s_client = if cfg.kubernetes {
        if cfg.node_name.is_empty() {
            anyhow::bail!("NODE_NAME is required in Kubernetes mode");
        }
        let client = k8s::Client::in_cluster()?;
        if let Err(err) = crate::crd::apply_cluster_if_present(&client, &mut cfg).await {
            warn!(error = %err, "KcniCluster read failed; using ConfigMap fallback");
        }
        cfg.pod_cidr = k8s::wait_node_cidr(&client, &cfg.node_name).await?;
        if cfg.ipv6_enabled {
            cfg.pod_cidr_v6 = k8s::wait_node_cidr6(&client, &cfg.node_name).await?;
        }
        cni_install::install(&cfg)?;
        Some(client)
    } else {
        None
    };

    if cfg.ebpf_object.exists() {
        let underlay_mtu = net::iface_mtu("eth0").unwrap_or(1500);
        let overlay_mtu = underlay_mtu
            .saturating_sub(GENEVE_OVERHEAD)
            .clamp(1280, GENEVE_MAX_MTU);
        let user_set_mtu = std::env::var("PERTISK_MTU").is_ok() || cfg.mtu != 0;
        if !user_set_mtu || cfg.mtu == 0 || cfg.mtu > overlay_mtu {
            cfg.mtu = overlay_mtu;
        }
    }

    let dataplane = if cfg.ebpf_object.exists() {
        let overlay_ifindex = net::ensure_overlay(cfg.mtu).await?;
        Some(Dataplane::load(&cfg, overlay_ifindex)?)
    } else {
        warn!(
            object = %cfg.ebpf_object.display(),
            "eBPF object missing; running with the temporary kernel datapath"
        );
        None
    };

    let mut ipam = Ipam::open(&cfg.pod_cidr, cfg.ipam_path())
        .with_context(|| format!("open IPAM for {}", cfg.pod_cidr))?;
    if cfg.ipv6_enabled {
        if cfg.pod_cidr_v6.is_empty() {
            anyhow::bail!("ipv6.enabled requires an IPv6 Node.spec.podCIDRs entry");
        }
        ipam.enable_ipv6(&cfg.pod_cidr_v6)
            .with_context(|| format!("open IPv6 IPAM for {}", cfg.pod_cidr_v6))?;
    }
    let mut peers = peers::load(&cfg.peers_path())?;
    if let Ok(raw) = std::env::var("PERTISK_PEERS") {
        for peer in peers::parse_env(&raw)? {
            if !peers.iter().any(|p| p.cidr == peer.cidr) {
                peers.push(peer);
            }
        }
        peers::save(&cfg.peers_path(), &peers)?;
    }
    let mut state = AgentState {
        cfg: cfg.clone(),
        ipam,
        dataplane,
        peers,
        k8s: k8s_client.clone(),
        policy_compile_failures: Arc::clone(&hub.policy_compile_failures),
    };
    program_peers(&mut state)?;
    reconcile(&mut state, &hub).await?;
    let mut ring = RingSource::Empty;
    if let Some(dp) = state.dataplane.as_mut() {
        match dp_take_ringbuf(dp) {
            Ok(taken) => ring = taken,
            Err(err) => warn!(error = %err, "drop event ring buffer unavailable"),
        }
    }
    let flow_hub = crate::flows::FlowHub::new(&node_label(&cfg), &cfg.flows);
    let _ = hub.flows.set(Arc::clone(&flow_hub));
    #[cfg(target_os = "linux")]
    if cfg.flows.enabled {
        if let Some(dp) = state.dataplane.as_mut() {
            match dp.take_flow_maps() {
                Ok(maps) => crate::flows::spawn_datapath(Arc::clone(&flow_hub), maps),
                Err(err) => warn!(error = %err, "flow maps unavailable; flows disabled"),
            }
        }
    }
    let state = Arc::new(Mutex::new(state));
    *hub.state.lock().await = Some(Arc::clone(&state));
    observe::spawn_drop_reader(Arc::clone(&hub), ring);
    if cfg.flows.enabled {
        crate::flows::spawn_local_identity(Arc::clone(&hub), Arc::clone(&flow_hub));
        crate::flows::spawn_api(Arc::clone(&hub), flow_hub, cfg.flows.clone());
    }

    if let Some(client) = k8s_client.clone() {
        let pods = client.list_pods_on_node(&cfg.node_name).await?;
        cleanup_missing_pods(&state, &pods).await?;
        crate::services::sync_services(&client, &state).await?;
        crate::policy::sync_policy(&client, &state).await?;
        let (lb_dirty, lb_rx) = tokio::sync::mpsc::channel(1);
        let (l2_dirty, l2_rx) = tokio::sync::mpsc::channel(1);
        k8s::spawn_watches(
            client.clone(),
            cfg.node_name.clone(),
            Arc::clone(&state),
            vec![lb_dirty.clone(), l2_dirty.clone()],
        );
        k8s::spawn_change_watch(
            client.clone(),
            pertisk_api::load_balancer_pools_path(),
            vec![lb_dirty],
        );
        k8s::spawn_change_watch(
            client.clone(),
            pertisk_api::l2_announcement_policies_path(),
            vec![l2_dirty],
        );
        crate::crd::spawn(client.clone(), Arc::clone(&state));
        crate::lb::spawn(client.clone(), Arc::clone(&state), lb_rx);
        crate::l2::spawn(client, Arc::clone(&state), l2_rx);
    }

    let listener = UnixListener::bind(&cfg.socket_path)
        .with_context(|| format!("bind {}", cfg.socket_path.display()))?;
    restrict_socket(&cfg.socket_path)?;
    hub.set_ready(true);
    info!(socket = %cfg.socket_path.display(), cidr = %cfg.pod_cidr, "agent listening");

    if let Some(client) = k8s_client.clone() {
        let node_name = cfg.node_name.clone();
        tokio::spawn(async move {
            let mut term =
                match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
                    Ok(sig) => sig,
                    Err(_) => return,
                };
            tokio::select! {
                _ = term.recv() => {}
                _ = tokio::signal::ctrl_c() => {}
            }
            let _ = crate::l2::shutdown(&client, &node_name).await;
            let _ = crate::crd::mark_node_not_ready(&client, &node_name).await;
            std::process::exit(0);
        });
    }

    tokio::spawn(async {
        let mut tick = tokio::time::interval(std::time::Duration::from_secs(10));
        loop {
            tick.tick().await;
            let fixed = net::enforce_iface_sysctls();
            if !fixed.is_empty() {
                warn!(ifaces = ?fixed, "restored rp_filter=0/accept_local=1 overwritten by host sysctl");
            }
        }
    });

    loop {
        let (stream, _) = listener.accept().await?;
        let state = Arc::clone(&state);
        let hub = Arc::clone(&hub);
        tokio::spawn(async move {
            if let Err(err) = handle_client(stream, state, hub).await {
                error!(error = format!("{err:#}"), "client error");
            }
        });
    }
}

fn program_peers(state: &mut AgentState) -> Result<()> {
    let peers = state.peers.clone();
    if let Some(dp) = state.dataplane.as_mut() {
        for peer in &peers {
            dp.add_peer(peer)?;
        }
    }
    for peer in &peers {
        net::replace_peer_route(&peer.cidr, peer.underlay)?;
    }
    Ok(())
}

pub fn add_peer_locked(state: &mut AgentState, peer: Peer) -> Result<()> {
    if let Some(dp) = state.dataplane.as_mut() {
        dp.add_peer(&peer)?;
    }
    net::replace_peer_route(&peer.cidr, peer.underlay)?;
    state.peers.retain(|p| p.cidr != peer.cidr);
    state.peers.push(peer);
    peers::save(&state.cfg.peers_path(), &state.peers)?;
    Ok(())
}

pub fn del_peer_locked(state: &mut AgentState, cidr: &str) -> Result<()> {
    let cidr6 = state
        .peers
        .iter()
        .find(|p| p.cidr == cidr)
        .map(|p| p.cidr6.clone())
        .unwrap_or_default();
    if let Some(dp) = state.dataplane.as_mut() {
        dp.del_peer(cidr)?;
        dp.del_peer6(&cidr6)?;
    }
    net::delete_peer_route(cidr)?;
    state.peers.retain(|p| p.cidr != cidr);
    peers::save(&state.cfg.peers_path(), &state.peers)?;
    Ok(())
}

async fn reconcile(state: &mut AgentState, hub: &Hub) -> Result<()> {
    if state.dataplane.is_some() {
        let allocs: Vec<_> = state.ipam.allocations().cloned().collect();
        for alloc in allocs {
            let host_veth =
                pertisk_common::naming::host_veth_name(&alloc.container_id, &alloc.ifname);
            let Ok(ifindex) = net::link_index(&host_veth).await else {
                continue;
            };
            let host_mac = net::iface_mac(&host_veth).unwrap_or(alloc.host_mac);
            let mut pod_mac = alloc.pod_mac;
            if pod_mac == [0; 6] {
                match net::find_pod_mac(alloc.ip, &alloc.ifname).await {
                    Ok(mac) => pod_mac = mac,
                    Err(err) => {
                        warn!(ip = %alloc.ip, error = %err, "skipping reconcile; pod MAC missing");
                        continue;
                    }
                }
            }
            if let Some(dp) = state.dataplane.as_mut() {
                if let Err(err) =
                    dp.attach_endpoint(&host_veth, ifindex, alloc.ip, host_mac, pod_mac, alloc.ip6)
                {
                    hub.inc_attach_failure();
                    error!(ip = %alloc.ip, error = %err, "reconcile attach failed");
                    return Err(err);
                }
            }
            state.ipam.record_endpoint(
                &alloc.container_id,
                &alloc.ifname,
                ifindex,
                host_mac,
                pod_mac,
            )?;
            info!(%host_veth, ifindex, ip = %alloc.ip, "reconciled endpoint");
        }
    }
    cleanup_orphan_veths(state).await?;
    Ok(())
}

async fn cleanup_orphan_veths(state: &mut AgentState) -> Result<()> {
    let known: Vec<String> = state
        .ipam
        .allocations()
        .map(|a| pertisk_common::naming::host_veth_name(&a.container_id, &a.ifname))
        .collect();
    for name in net::list_host_veths().await.unwrap_or_default() {
        if !known.contains(&name) {
            warn!(%name, "removing leftover host veth");
            let _ = net::teardown_veth(&name).await;
        }
    }
    Ok(())
}

pub async fn cleanup_missing_pods(state: &SharedState, pods: &[LocalPod]) -> Result<()> {
    let (names, uids) = k8s::live_pod_keys(pods);
    let stale: Vec<(String, String)> = {
        let guard = state.lock().await;
        guard
            .ipam
            .allocations()
            .filter(|alloc| {
                if !alloc.pod_uid.is_empty() {
                    !uids.contains(&alloc.pod_uid)
                } else if !alloc.pod_name.is_empty() {
                    !names.contains(&(alloc.pod_namespace.clone(), alloc.pod_name.clone()))
                } else {
                    false
                }
            })
            .map(|alloc| (alloc.container_id.clone(), alloc.ifname.clone()))
            .collect()
    };
    for (container_id, ifname) in stale {
        info!(%container_id, %ifname, "cleaning allocation for missing Pod");
        del(state, &container_id, &ifname, "").await?;
    }
    Ok(())
}

pub async fn cleanup_pod(state: &SharedState, pod: &LocalPod) -> Result<()> {
    let stale: Vec<(String, String)> = {
        let guard = state.lock().await;
        guard
            .ipam
            .allocations()
            .filter(|alloc| allocation_of_pod(alloc, pod))
            .map(|alloc| (alloc.container_id.clone(), alloc.ifname.clone()))
            .collect()
    };
    for (container_id, ifname) in stale {
        info!(pod = %pod.name, ns = %pod.namespace, "Pod deleted; releasing endpoint");
        del(state, &container_id, &ifname, "").await?;
    }
    Ok(())
}

/// A pod recreated under the same name (StatefulSet-style `-0`) is often
/// ADDed before the old pod's DELETED event arrives, so the name only
/// identifies the pod when either side has no UID.
fn allocation_of_pod(alloc: &pertisk_common::ipam::Allocation, pod: &LocalPod) -> bool {
    if !pod.uid.is_empty() && !alloc.pod_uid.is_empty() {
        return alloc.pod_uid == pod.uid;
    }
    alloc.pod_namespace == pod.namespace && alloc.pod_name == pod.name
}

async fn handle_client(stream: UnixStream, state: SharedState, hub: Arc<Hub>) -> Result<()> {
    if !peer_is_root(&stream) {
        anyhow::bail!("refusing non-root client on agent socket");
    }
    let (first, netns_fd) = loop {
        stream.readable().await?;
        match stream.try_io(tokio::io::Interest::READABLE, || {
            recv_line_and_fd(stream.as_raw_fd())
        }) {
            Ok(v) => break v,
            Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => continue,
            Err(err) => return Err(anyhow::Error::from(err).context("recv agent request")),
        }
    };
    if first.trim().is_empty() {
        anyhow::bail!("empty agent request");
    }
    let first_response = match serde_json::from_str::<Request>(&first) {
        Ok(req) => {
            dispatch(
                req,
                netns_fd.as_ref().map(|fd| fd.as_raw_fd()),
                &state,
                &hub,
            )
            .await
        }
        Err(err) => Response::err(format!("invalid request: {err}")),
    };
    let mut payload = serde_json::to_vec(&first_response)?;
    payload.push(b'\n');
    let mut stream = stream;
    stream.write_all(&payload).await?;
    drop(netns_fd);

    let (reader, mut writer) = stream.into_split();
    let mut lines = BufReader::new(reader).lines();
    while let Some(line) = lines.next_line().await? {
        if line.trim().is_empty() {
            continue;
        }
        let response = match serde_json::from_str::<Request>(&line) {
            Ok(req) => dispatch(req, None, &state, &hub).await,
            Err(err) => Response::err(format!("invalid request: {err}")),
        };
        let mut payload = serde_json::to_vec(&response)?;
        payload.push(b'\n');
        writer.write_all(&payload).await?;
    }
    Ok(())
}

fn recv_line_and_fd(fd: RawFd) -> std::io::Result<(String, Option<OwnedFd>)> {
    use nix::sys::socket::{recvmsg, ControlMessageOwned, MsgFlags};
    use std::io::{Error, ErrorKind, IoSliceMut};

    let mut buf = vec![0u8; 65536];
    let mut cmsg = nix::cmsg_space!([RawFd; 1]);
    let (nbytes, netns_fd) = {
        let mut iov = [IoSliceMut::new(&mut buf)];
        let msg =
            recvmsg::<()>(fd, &mut iov, Some(&mut cmsg), MsgFlags::empty()).map_err(Error::from)?;
        if msg.bytes == 0 {
            return Err(Error::new(ErrorKind::UnexpectedEof, "agent client closed"));
        }
        let mut netns_fd = None;
        for cmsg in msg.cmsgs().map_err(Error::from)? {
            if let ControlMessageOwned::ScmRights(fds) = cmsg {
                if let Some(raw) = fds.first().copied() {
                    netns_fd = Some(unsafe { OwnedFd::from_raw_fd(raw) });
                }
            }
        }
        (msg.bytes, netns_fd)
    };
    let text = String::from_utf8_lossy(&buf[..nbytes]);
    let line = text.split('\n').next().unwrap_or("").to_string();
    Ok((line, netns_fd))
}

async fn dispatch(
    req: Request,
    netns_fd: Option<RawFd>,
    state: &SharedState,
    hub: &Hub,
) -> Response {
    match req {
        Request::Status => {
            let guard = state.lock().await;
            let mut resp = Response::ok();
            resp.pod_cidr = Some(guard.ipam.cidr().to_string());
            resp.kernel = Some(kernel_release());
            resp.ready = Some(hub.ready.load(std::sync::atomic::Ordering::Relaxed));
            resp.ipam_allocated = Some(guard.ipam.allocated());
            resp.ipam_free = Some(guard.ipam.capacity().saturating_sub(guard.ipam.allocated()));
            if let Some(dp) = &guard.dataplane {
                resp.pin_path = Some(dp.pin_path().display().to_string());
                resp.attached = Some(dp.attached());
                resp.pass_count = Some(dp.pass_count());
                resp.drop_counts = Some(dp.drop_counts());
            }
            resp
        }
        Request::Endpoints => match dump_endpoints(state).await {
            Ok(list) => {
                let mut resp = Response::ok();
                resp.endpoints = Some(list);
                resp
            }
            Err(err) => Response::err(err.to_string()),
        },
        Request::Add {
            container_id,
            ifname,
            netns,
            pod_namespace,
            pod_name,
            pod_uid,
        } => match add(
            state,
            hub,
            &container_id,
            &ifname,
            &netns,
            netns_fd,
            &pod_namespace,
            &pod_name,
            &pod_uid,
        )
        .await
        {
            Ok(resp) => resp,
            Err(err) => {
                error!(%container_id, %ifname, error = %format!("{err:#}"), "ADD failed");
                Response::err(err.to_string())
            }
        },
        Request::Del {
            container_id,
            ifname,
            netns,
        } => match del(state, &container_id, &ifname, &netns).await {
            Ok(resp) => resp,
            Err(err) => {
                error!(%container_id, %ifname, error = %err, "DEL failed");
                Response::err(err.to_string())
            }
        },
        Request::AddPeer { cidr, underlay } => {
            let mut guard = state.lock().await;
            match add_peer_locked(
                &mut guard,
                Peer {
                    cidr,
                    underlay,
                    cidr6: String::new(),
                },
            ) {
                Ok(()) => Response::ok(),
                Err(err) => Response::err(err.to_string()),
            }
        }
        Request::DelPeer { cidr } => {
            let mut guard = state.lock().await;
            match del_peer_locked(&mut guard, &cidr) {
                Ok(()) => Response::ok(),
                Err(err) => Response::err(err.to_string()),
            }
        }
        Request::Peers => {
            let guard = state.lock().await;
            let mut resp = Response::ok();
            resp.peers = Some(
                guard
                    .peers
                    .iter()
                    .map(|p| PeerInfo {
                        cidr: p.cidr.clone(),
                        underlay: p.underlay,
                    })
                    .collect(),
            );
            resp
        }
        Request::Check {
            container_id,
            ifname,
            netns,
        } => match check(state, &container_id, &ifname, &netns, netns_fd).await {
            Ok(resp) => resp,
            Err(err) => Response::err(err.to_string()),
        },
        Request::Maps => match dump_maps(state).await {
            Ok(maps) => {
                let mut resp = Response::ok();
                resp.maps = Some(maps);
                resp
            }
            Err(err) => Response::err(err.to_string()),
        },
        Request::Policy { ip } => match dump_policy(state, ip).await {
            Ok((allows, flags)) => {
                let mut resp = Response::ok();
                resp.policy = Some(allows);
                resp.policy_flags = flags;
                resp
            }
            Err(err) => Response::err(err.to_string()),
        },
        Request::Drops => {
            let drops = hub.drops.lock().await.iter().cloned().collect();
            let mut resp = Response::ok();
            resp.drops = Some(drops);
            resp
        }
        Request::Flows { since, limit } => {
            let mut resp = Response::ok();
            resp.flows = hub.flows.get().map(|flows| flows.page(since, limit));
            if resp.flows.is_none() {
                return Response::err("flow hub is not running");
            }
            resp
        }
        Request::Gc { attachments } => match gc(state, &attachments).await {
            Ok(()) => Response::ok(),
            Err(err) => Response::err(err.to_string()),
        },
    }
}

#[allow(clippy::too_many_arguments)]
async fn add(
    state: &SharedState,
    hub: &Hub,
    container_id: &str,
    ifname: &str,
    netns: &str,
    netns_fd: Option<RawFd>,
    pod_namespace: &str,
    pod_name: &str,
    pod_uid: &str,
) -> Result<Response> {
    let mut guard = state.lock().await;
    let ip = guard.ipam.allocate(container_id, ifname)?;
    let ip6 = if guard.cfg.ipv6_enabled {
        Some(guard.ipam.allocate_v6(container_id, ifname)?)
    } else {
        None
    };
    if !pod_name.is_empty() || !pod_uid.is_empty() {
        guard
            .ipam
            .record_pod(container_id, ifname, pod_namespace, pod_name, pod_uid)?;
    }
    let prefix = guard.ipam.prefix();
    let gateway = guard.ipam.gateway();
    let prefix6 = guard.ipam.prefix6();
    let gateway6 = guard.ipam.gateway6();
    let mtu = guard.cfg.mtu;
    let host_veth = pertisk_common::naming::host_veth_name(container_id, ifname);
    if let Err(err) = net::setup_veth(
        netns, netns_fd, ifname, &host_veth, ip, prefix, gateway, mtu, ip6, prefix6, gateway6,
    )
    .await
    {
        let _ = guard.ipam.release(container_id, ifname);
        let _ = net::teardown_veth(&host_veth).await;
        return Err(err);
    }
    if guard.dataplane.is_some() {
        let ifindex = net::link_index(&host_veth).await?;
        let host_mac = net::iface_mac(&host_veth).unwrap_or([0; 6]);
        let pod_mac = net::iface_mac_in_netns(netns, netns_fd, ifname)
            .await
            .unwrap_or([0; 6]);
        guard
            .ipam
            .record_endpoint(container_id, ifname, ifindex, host_mac, pod_mac)?;
        if let Some(dp) = guard.dataplane.as_mut() {
            if let Err(err) = dp.attach_endpoint(&host_veth, ifindex, ip, host_mac, pod_mac, ip6) {
                hub.inc_attach_failure();
                let _ = dp.detach_endpoint(ifindex, Some(ip), ip6);
                let _ = guard.ipam.release(container_id, ifname);
                let _ = net::teardown_veth(&host_veth).await;
                return Err(err);
            }
        }
    }
    let client = guard.k8s.clone();
    drop(guard);
    if let Some(client) = client {
        if let Err(err) = crate::policy::sync_policy(&client, state).await {
            error!(error = %err, "policy sync after ADD failed; keeping last good maps");
            return Err(err);
        }
        let publish_client = client.clone();
        let publish_state = Arc::clone(state);
        let ns = pod_namespace.to_string();
        let pod = pod_name.to_string();
        tokio::spawn(async move {
            if let Err(err) =
                crate::crd::publish_endpoint(&publish_client, &publish_state, &ns, &pod).await
            {
                warn!(error = %err, ns, pod, "KcniEndpoint publish failed; retrying in background");
            }
        });
    }
    info!(
        %container_id,
        %ifname,
        %ip,
        pod = %pod_name,
        ns = %pod_namespace,
        "ADD endpoint"
    );
    let mut resp = Response::ok();
    resp.ip = Some(ip);
    resp.prefix = Some(prefix);
    resp.gateway = Some(gateway);
    resp.ip6 = ip6;
    resp.prefix6 = ip6.map(|_| 128);
    resp.gateway6 = gateway6;
    resp.mtu = Some(mtu);
    resp.host_veth = Some(host_veth);
    Ok(resp)
}

async fn del(
    state: &SharedState,
    container_id: &str,
    ifname: &str,
    _netns: &str,
) -> Result<Response> {
    let mut guard = state.lock().await;
    let host_veth = pertisk_common::naming::host_veth_name(container_id, ifname);
    let ip = guard.ipam.get(container_id, ifname);
    let ip6 = guard.ipam.get_v6(container_id, ifname);
    let stored = guard
        .ipam
        .allocations()
        .find(|a| a.container_id == container_id && a.ifname == ifname)
        .cloned();
    let stored_ifindex = stored.as_ref().map(|a| a.ifindex).unwrap_or(0);
    let endpoint_ns = stored
        .as_ref()
        .map(|a| a.pod_namespace.clone())
        .unwrap_or_default();
    let endpoint_name = stored
        .as_ref()
        .map(|a| a.pod_name.clone())
        .unwrap_or_default();
    if let Some(dp) = guard.dataplane.as_mut() {
        let ifindex = net::link_index(&host_veth).await.unwrap_or(stored_ifindex);
        dp.detach_endpoint(ifindex, ip, ip6)?;
    }
    net::teardown_veth(&host_veth).await?;
    let _ = guard.ipam.release(container_id, ifname)?;
    let client = guard.k8s.clone();
    drop(guard);
    if let Some(client) = client {
        let _ = crate::policy::sync_policy(&client, state).await;
        if let Err(err) = crate::crd::delete_endpoint(&client, &endpoint_ns, &endpoint_name).await {
            warn!(error = %err, ns = %endpoint_ns, pod = %endpoint_name, "KcniEndpoint delete failed");
        }
    }
    info!(%container_id, %ifname, ip = ?ip, "DEL endpoint");
    Ok(Response::ok())
}

async fn check(
    state: &SharedState,
    container_id: &str,
    ifname: &str,
    netns: &str,
    netns_fd: Option<RawFd>,
) -> Result<Response> {
    let guard = state.lock().await;
    let Some(alloc) = guard.ipam.allocation(container_id, ifname).cloned() else {
        anyhow::bail!("endpoint not found");
    };
    let host_veth = pertisk_common::naming::host_veth_name(container_id, ifname);
    net::link_index(&host_veth)
        .await
        .with_context(|| format!("host veth {host_veth} missing"))?;
    if let Some(dp) = guard.dataplane.as_ref() {
        let found = dp.endpoints()?.into_iter().any(|ep| ep.ip == alloc.ip);
        if !found {
            anyhow::bail!("endpoint map missing {}", alloc.ip);
        }
    }
    if !netns.is_empty() {
        let has_ip = net::iface_has_ipv4_in_netns(netns, netns_fd, ifname, alloc.ip).await?;
        if !has_ip {
            anyhow::bail!("pod interface {ifname} missing {}", alloc.ip);
        }
        if let Some(ip6) = alloc.ip6 {
            let has_ip6 = net::iface_has_ipv6_in_netns(netns, netns_fd, ifname, ip6).await?;
            if !has_ip6 {
                anyhow::bail!("pod interface {ifname} missing {ip6}");
            }
        }
    }
    let mut resp = Response::ok();
    resp.ip = Some(alloc.ip);
    resp.prefix = Some(guard.ipam.prefix());
    resp.gateway = Some(guard.ipam.gateway());
    resp.ip6 = alloc.ip6;
    resp.prefix6 = alloc.ip6.map(|_| 128);
    resp.gateway6 = guard.ipam.gateway6();
    Ok(resp)
}

fn endpoint_info(ep: EndpointDump, ipam: &Ipam) -> EndpointInfo {
    let alloc = ipam.allocations().find(|a| a.ip == ep.ip);
    EndpointInfo {
        ip: ep.ip,
        ifindex: ep.ifindex,
        host_mac: fmt_mac(ep.host_mac),
        pod_mac: fmt_mac(ep.pod_mac),
        container_id: alloc.map(|a| a.container_id.clone()).unwrap_or_default(),
        pod_namespace: alloc.map(|a| a.pod_namespace.clone()).unwrap_or_default(),
        pod_name: alloc.map(|a| a.pod_name.clone()).unwrap_or_default(),
    }
}

async fn dump_endpoints(state: &SharedState) -> Result<Vec<EndpointInfo>> {
    let guard = state.lock().await;
    let Some(dp) = guard.dataplane.as_ref() else {
        anyhow::bail!("eBPF dataplane is not loaded");
    };
    Ok(dp
        .endpoints()?
        .into_iter()
        .map(|ep| endpoint_info(ep, &guard.ipam))
        .collect())
}

async fn dump_maps(state: &SharedState) -> Result<MapsInfo> {
    let endpoints = dump_endpoints(state).await?;
    let guard = state.lock().await;
    let Some(dp) = guard.dataplane.as_ref() else {
        anyhow::bail!("eBPF dataplane is not loaded");
    };
    Ok(MapsInfo {
        endpoints,
        services: dp
            .services()?
            .into_iter()
            .map(|svc| ServiceInfo {
                vip: svc.vip,
                port: svc.port,
                proto: svc.proto,
                backends: svc.backends,
            })
            .collect(),
        policy_endpoints: dp
            .policy_endpoints()?
            .into_iter()
            .map(|(ip, flags)| PolicyEndpointInfo { ip, flags })
            .collect(),
        policy_allows: dp
            .policy_allows(None)?
            .into_iter()
            .map(|row| PolicyAllowInfo {
                owner: row.owner,
                peer: row.peer,
                port: row.port,
                proto: row.proto,
                direction: row.direction,
            })
            .collect(),
    })
}

async fn dump_policy(
    state: &SharedState,
    ip: Option<std::net::Ipv4Addr>,
) -> Result<(Vec<PolicyAllowInfo>, Option<u32>)> {
    let guard = state.lock().await;
    let Some(dp) = guard.dataplane.as_ref() else {
        anyhow::bail!("eBPF dataplane is not loaded");
    };
    let allows = dp
        .policy_allows(ip)?
        .into_iter()
        .map(|row| PolicyAllowInfo {
            owner: row.owner,
            peer: row.peer,
            port: row.port,
            proto: row.proto,
            direction: row.direction,
        })
        .collect();
    let flags = match ip {
        Some(want) => dp
            .policy_endpoints()?
            .into_iter()
            .find(|(addr, _)| *addr == want)
            .map(|(_, flags)| flags),
        None => None,
    };
    Ok((allows, flags))
}

async fn gc(state: &SharedState, attachments: &[pertisk_common::rpc::GcAttachment]) -> Result<()> {
    let stale: Vec<(String, String)> = {
        let guard = state.lock().await;
        guard
            .ipam
            .allocations()
            .filter(|alloc| {
                !attachments.iter().any(|item| {
                    item.container_id == alloc.container_id && item.ifname == alloc.ifname
                })
            })
            .map(|alloc| (alloc.container_id.clone(), alloc.ifname.clone()))
            .collect()
    };
    for (container_id, ifname) in stale {
        info!(%container_id, %ifname, "GC releasing attachment missing from valid list");
        del(state, &container_id, &ifname, "").await?;
    }
    let mut guard = state.lock().await;
    cleanup_orphan_veths(&mut guard).await?;
    Ok(())
}

fn restrict_socket(path: &std::path::Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Some(parent) = path.parent() {
            std::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o750))?;
        }
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o660))?;
    }
    Ok(())
}

fn peer_is_root(stream: &UnixStream) -> bool {
    #[cfg(target_os = "linux")]
    {
        use std::os::fd::AsFd;
        nix::sys::socket::getsockopt(&stream.as_fd(), nix::sys::socket::sockopt::PeerCredentials)
            .map(|cred| cred.uid() == 0)
            .unwrap_or(false)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = stream;
        true
    }
}

fn node_label(cfg: &Config) -> String {
    if !cfg.node_name.is_empty() {
        return cfg.node_name.clone();
    }
    std::fs::read_to_string("/proc/sys/kernel/hostname")
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|_| "localhost".to_string())
}

fn kernel_release() -> String {
    std::fs::read_to_string("/proc/sys/kernel/osrelease")
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|_| "unknown".to_string())
}

fn dp_take_ringbuf(dp: &mut Dataplane) -> Result<RingSource> {
    #[cfg(target_os = "linux")]
    {
        Ok(RingSource::Live(dp.take_ringbuf()?))
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = dp;
        Ok(RingSource::Empty)
    }
}

fn fmt_mac(mac: [u8; 6]) -> String {
    format!(
        "{:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}",
        mac[0], mac[1], mac[2], mac[3], mac[4], mac[5]
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn alloc(name: &str, uid: &str) -> pertisk_common::ipam::Allocation {
        serde_json::from_value(serde_json::json!({
            "container_id": format!("c-{uid}"), "ifname": "eth0", "ip": "10.244.1.5",
            "pod_namespace": "kube-system", "pod_name": name, "pod_uid": uid,
        }))
        .unwrap()
    }

    fn pod(name: &str, uid: &str) -> LocalPod {
        LocalPod {
            namespace: "kube-system".into(),
            name: name.into(),
            uid: uid.into(),
        }
    }

    #[test]
    fn deleting_old_pod_keeps_same_name_replacement() {
        let replacement = alloc("relay-0", "new");
        assert!(!allocation_of_pod(&replacement, &pod("relay-0", "old")));
        assert!(allocation_of_pod(&replacement, &pod("relay-0", "new")));
        assert!(
            allocation_of_pod(&alloc("relay-0", ""), &pod("relay-0", "old")),
            "legacy alloc without UID"
        );
        assert!(
            allocation_of_pod(&replacement, &pod("relay-0", "")),
            "event without UID"
        );
        assert!(!allocation_of_pod(&replacement, &pod("relay-1", "")));
    }
}
