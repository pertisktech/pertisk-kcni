use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use anyhow::{Context, Result};
use pertisk_common::rpc::{EndpointInfo, PeerInfo, Request, Response};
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
use crate::peers::{self, Peer};

pub type SharedState = Arc<Mutex<AgentState>>;

pub struct AgentState {
    pub cfg: Config,
    pub ipam: Ipam,
    pub dataplane: Option<Dataplane>,
    pub peers: Vec<Peer>,
    pub k8s: Option<k8s::Client>,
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
    let ready = Arc::new(AtomicBool::new(false));
    health::spawn(cfg.health_addr.clone(), Arc::clone(&ready));

    if cfg.ebpf_object.exists() {
        let underlay_mtu = net::iface_mtu("eth0").unwrap_or(1500);
        let overlay_mtu = underlay_mtu
            .saturating_sub(GENEVE_OVERHEAD)
            .clamp(1280, GENEVE_MAX_MTU);
        let user_set_mtu = std::env::var("PERTISK_MTU").is_ok();
        if !user_set_mtu || cfg.mtu == 0 || cfg.mtu > overlay_mtu {
            cfg.mtu = overlay_mtu;
        }
    }

    let k8s_client = if cfg.kubernetes {
        if cfg.node_name.is_empty() {
            anyhow::bail!("NODE_NAME is required in Kubernetes mode");
        }
        let client = k8s::Client::in_cluster()?;
        cfg.pod_cidr = k8s::wait_node_cidr(&client, &cfg.node_name).await?;
        cni_install::install(&cfg)?;
        Some(client)
    } else {
        None
    };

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

    let ipam = Ipam::open(&cfg.pod_cidr, cfg.ipam_path())
        .with_context(|| format!("open IPAM for {}", cfg.pod_cidr))?;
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
    };
    program_peers(&mut state)?;
    reconcile(&mut state).await?;
    let state = Arc::new(Mutex::new(state));

    if let Some(client) = k8s_client.clone() {
        let pods = client.list_pods_on_node(&cfg.node_name).await?;
        cleanup_missing_pods(&state, &pods).await?;
        crate::services::sync_services(&client, &state).await?;
        crate::policy::sync_policy(&client, &state).await?;
        k8s::spawn_watches(client, cfg.node_name.clone(), Arc::clone(&state));
    }

    let listener = UnixListener::bind(&cfg.socket_path)
        .with_context(|| format!("bind {}", cfg.socket_path.display()))?;
    ready.store(true, Ordering::Relaxed);
    info!(socket = %cfg.socket_path.display(), cidr = %cfg.pod_cidr, "agent listening");

    loop {
        let (stream, _) = listener.accept().await?;
        let state = Arc::clone(&state);
        tokio::spawn(async move {
            if let Err(err) = handle_client(stream, state).await {
                error!(error = %err, "client error");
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
    if let Some(dp) = state.dataplane.as_mut() {
        dp.del_peer(cidr)?;
    }
    net::delete_peer_route(cidr)?;
    state.peers.retain(|p| p.cidr != cidr);
    peers::save(&state.cfg.peers_path(), &state.peers)?;
    Ok(())
}

async fn reconcile(state: &mut AgentState) -> Result<()> {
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
                dp.attach_endpoint(&host_veth, ifindex, alloc.ip, host_mac, pod_mac)?;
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
            .filter(|alloc| {
                (!pod.uid.is_empty() && alloc.pod_uid == pod.uid)
                    || (alloc.pod_namespace == pod.namespace && alloc.pod_name == pod.name)
            })
            .map(|alloc| (alloc.container_id.clone(), alloc.ifname.clone()))
            .collect()
    };
    for (container_id, ifname) in stale {
        info!(pod = %pod.name, ns = %pod.namespace, "Pod deleted; releasing endpoint");
        del(state, &container_id, &ifname, "").await?;
    }
    Ok(())
}

async fn handle_client(stream: UnixStream, state: SharedState) -> Result<()> {
    let (reader, mut writer) = stream.into_split();
    let mut lines = BufReader::new(reader).lines();
    while let Some(line) = lines.next_line().await? {
        if line.trim().is_empty() {
            continue;
        }
        let response = match serde_json::from_str::<Request>(&line) {
            Ok(req) => dispatch(req, &state).await,
            Err(err) => Response::err(format!("invalid request: {err}")),
        };
        let mut payload = serde_json::to_vec(&response)?;
        payload.push(b'\n');
        writer.write_all(&payload).await?;
    }
    Ok(())
}

async fn dispatch(req: Request, state: &SharedState) -> Response {
    match req {
        Request::Status => {
            let guard = state.lock().await;
            let mut resp = Response::ok();
            if let Some(dp) = &guard.dataplane {
                resp.pin_path = Some(dp.pin_path().display().to_string());
                resp.attached = Some(dp.attached());
                resp.pass_count = Some(dp.pass_count());
                resp.drop_counts = Some(dp.drop_counts());
            }
            resp
        }
        Request::Endpoints => {
            let guard = state.lock().await;
            match guard.dataplane.as_ref() {
                Some(dp) => match dp.endpoints() {
                    Ok(list) => {
                        let mut resp = Response::ok();
                        resp.endpoints = Some(list.into_iter().map(endpoint_info).collect());
                        resp
                    }
                    Err(err) => Response::err(err.to_string()),
                },
                None => Response::err("eBPF dataplane is not loaded"),
            }
        }
        Request::Add {
            container_id,
            ifname,
            netns,
            pod_namespace,
            pod_name,
            pod_uid,
        } => match add(
            state,
            &container_id,
            &ifname,
            &netns,
            &pod_namespace,
            &pod_name,
            &pod_uid,
        )
        .await
        {
            Ok(resp) => resp,
            Err(err) => Response::err(err.to_string()),
        },
        Request::Del {
            container_id,
            ifname,
            netns,
        } => match del(state, &container_id, &ifname, &netns).await {
            Ok(resp) => resp,
            Err(err) => Response::err(err.to_string()),
        },
        Request::AddPeer { cidr, underlay } => {
            let mut guard = state.lock().await;
            match add_peer_locked(&mut guard, Peer { cidr, underlay }) {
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
        } => match check(state, &container_id, &ifname, &netns).await {
            Ok(resp) => resp,
            Err(err) => Response::err(err.to_string()),
        },
    }
}

async fn add(
    state: &SharedState,
    container_id: &str,
    ifname: &str,
    netns: &str,
    pod_namespace: &str,
    pod_name: &str,
    pod_uid: &str,
) -> Result<Response> {
    let mut guard = state.lock().await;
    let ip = guard.ipam.allocate(container_id, ifname)?;
    if !pod_name.is_empty() || !pod_uid.is_empty() {
        guard
            .ipam
            .record_pod(container_id, ifname, pod_namespace, pod_name, pod_uid)?;
    }
    let prefix = guard.ipam.prefix();
    let gateway = guard.ipam.gateway();
    let mtu = guard.cfg.mtu;
    let host_veth = pertisk_common::naming::host_veth_name(container_id, ifname);
    if let Err(err) = net::setup_veth(netns, ifname, &host_veth, ip, prefix, gateway, mtu).await {
        let _ = guard.ipam.release(container_id, ifname);
        let _ = net::teardown_veth(&host_veth).await;
        return Err(err);
    }
    if guard.dataplane.is_some() {
        let ifindex = net::link_index(&host_veth).await?;
        let host_mac = net::iface_mac(&host_veth).unwrap_or([0; 6]);
        let pod_mac = net::iface_mac_in_netns(netns, ifname)
            .await
            .unwrap_or([0; 6]);
        guard
            .ipam
            .record_endpoint(container_id, ifname, ifindex, host_mac, pod_mac)?;
        if let Some(dp) = guard.dataplane.as_mut() {
            if let Err(err) = dp.attach_endpoint(&host_veth, ifindex, ip, host_mac, pod_mac) {
                let _ = dp.detach_endpoint(ifindex, Some(ip));
                let _ = guard.ipam.release(container_id, ifname);
                let _ = net::teardown_veth(&host_veth).await;
                return Err(err);
            }
        }
    }
    let client = guard.k8s.clone();
    drop(guard);
    if let Some(client) = client {
        crate::policy::sync_policy(&client, state).await?;
    }
    let mut resp = Response::ok();
    resp.ip = Some(ip);
    resp.prefix = Some(prefix);
    resp.gateway = Some(gateway);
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
    let stored_ifindex = guard
        .ipam
        .allocations()
        .find(|a| a.container_id == container_id && a.ifname == ifname)
        .map(|a| a.ifindex)
        .unwrap_or(0);
    if let Some(dp) = guard.dataplane.as_mut() {
        let ifindex = net::link_index(&host_veth).await.unwrap_or(stored_ifindex);
        dp.detach_endpoint(ifindex, ip)?;
    }
    net::teardown_veth(&host_veth).await?;
    let _ = guard.ipam.release(container_id, ifname)?;
    let client = guard.k8s.clone();
    drop(guard);
    if let Some(client) = client {
        let _ = crate::policy::sync_policy(&client, state).await;
    }
    Ok(Response::ok())
}

async fn check(
    state: &SharedState,
    container_id: &str,
    ifname: &str,
    netns: &str,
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
        let has_ip = net::iface_has_ipv4_in_netns(netns, ifname, alloc.ip).await?;
        if !has_ip {
            anyhow::bail!("pod interface {ifname} missing {}", alloc.ip);
        }
    }
    let mut resp = Response::ok();
    resp.ip = Some(alloc.ip);
    resp.prefix = Some(guard.ipam.prefix());
    resp.gateway = Some(guard.ipam.gateway());
    Ok(resp)
}

fn endpoint_info(ep: EndpointDump) -> EndpointInfo {
    EndpointInfo {
        ip: ep.ip,
        ifindex: ep.ifindex,
        host_mac: fmt_mac(ep.host_mac),
        pod_mac: fmt_mac(ep.pod_mac),
    }
}

fn fmt_mac(mac: [u8; 6]) -> String {
    format!(
        "{:02x}:{:02x}:{:02x}:{:02x}:{:02x}:{:02x}",
        mac[0], mac[1], mac[2], mac[3], mac[4], mac[5]
    )
}
