use std::fs::File;
use std::net::Ipv4Addr;
use std::os::fd::{AsFd, AsRawFd};

use anyhow::{anyhow, Context, Result};
use futures::TryStreamExt;
use netlink_packet_route::address::AddressAttribute;
use netlink_packet_route::link::LinkAttribute;
use nix::sched::{setns, CloneFlags};
use pertisk_common::constants::{GENEVE_PORT, HOST_DUMMY, IFACE_PREFIX, OVERLAY_IFACE};
use rtnetlink::{new_connection, Handle};

#[allow(clippy::too_many_arguments)]
pub async fn setup_veth(
    netns: &str,
    ifname: &str,
    host_veth: &str,
    ip: Ipv4Addr,
    prefix: u8,
    gateway: Ipv4Addr,
    mtu: u16,
) -> Result<()> {
    let (conn, handle, _) = new_connection()?;
    tokio::spawn(conn);

    ensure_host_gateway(&handle, gateway, prefix).await?;

    if link_exists(&handle, host_veth).await? {
        return configure_existing(&handle, netns, ifname, host_veth, ip, prefix, gateway, mtu)
            .await;
    }

    let peer_tmp = pertisk_common::naming::temp_peer_name(host_veth);
    handle
        .link()
        .add()
        .veth(host_veth.to_string(), peer_tmp.clone())
        .execute()
        .await
        .context("create veth pair")?;

    let host_idx = find_index(&handle, host_veth).await?;
    let peer_idx = find_index(&handle, &peer_tmp).await?;

    handle
        .link()
        .set(host_idx)
        .mtu(mtu as u32)
        .execute()
        .await?;
    handle
        .link()
        .set(peer_idx)
        .mtu(mtu as u32)
        .execute()
        .await?;

    disable_rp_filter(host_veth)?;
    enable_proxy_arp(host_veth)?;

    let ns = File::open(netns).with_context(|| format!("open netns {netns}"))?;
    handle
        .link()
        .set(peer_idx)
        .setns_by_fd(ns.as_raw_fd())
        .execute()
        .await
        .context("move peer into pod netns")?;

    handle.link().set(host_idx).up().execute().await?;

    let netns = netns.to_string();
    let ifname = ifname.to_string();
    tokio::task::spawn_blocking(move || {
        configure_pod_iface(&netns, &peer_tmp, &ifname, ip, prefix, gateway, mtu)
    })
    .await
    .context("join pod netns task")??;

    enable_forwarding()?;
    install_host_route(&handle, ip, host_idx).await?;
    Ok(())
}

pub async fn iface_mac_in_netns(netns: &str, ifname: &str) -> Result<[u8; 6]> {
    let netns = netns.to_string();
    let ifname = ifname.to_string();
    tokio::task::spawn_blocking(move || read_mac_in_netns(&netns, &ifname))
        .await
        .context("join pod netns for MAC")?
}

pub async fn find_pod_mac(ip: Ipv4Addr, ifname: &str) -> Result<[u8; 6]> {
    let ifname = ifname.to_string();
    tokio::task::spawn_blocking(move || scan_netns_for_mac(ip, &ifname))
        .await
        .context("scan netns for pod MAC")?
}

pub async fn list_host_veths() -> Result<Vec<String>> {
    let (conn, handle, _) = new_connection()?;
    tokio::spawn(conn);
    let mut links = handle.link().get().execute();
    let mut names = Vec::new();
    while let Some(link) = links.try_next().await? {
        for attr in link.attributes {
            if let LinkAttribute::IfName(name) = attr {
                if name.starts_with(pertisk_common::IFACE_PREFIX) {
                    names.push(name);
                }
            }
        }
    }
    Ok(names)
}

pub async fn iface_has_ipv4_in_netns(netns: &str, ifname: &str, ip: Ipv4Addr) -> Result<bool> {
    let netns = netns.to_string();
    let ifname = ifname.to_string();
    tokio::task::spawn_blocking(move || with_netns(&netns, || iface_has_ip(&ifname, ip)))
        .await
        .context("join pod netns for address check")?
}

pub fn replace_peer_route(cidr: &str, underlay: Ipv4Addr) -> Result<()> {
    let status = std::process::Command::new("ip")
        .args(["route", "replace", cidr, "via", &underlay.to_string()])
        .status()
        .with_context(|| format!("replace route {cidr} via {underlay}"))?;
    if !status.success() {
        anyhow::bail!("failed to install route {cidr} via {underlay}");
    }
    Ok(())
}

pub fn delete_peer_route(cidr: &str) -> Result<()> {
    let _ = std::process::Command::new("ip")
        .args(["route", "del", cidr])
        .status();
    Ok(())
}

pub async fn teardown_veth(host_veth: &str) -> Result<()> {
    let (conn, handle, _) = new_connection()?;
    tokio::spawn(conn);
    if let Ok(idx) = find_index(&handle, host_veth).await {
        if let Err(err) = handle.link().del(idx).execute().await {
            if find_index(&handle, host_veth).await.is_err() {
                return Ok(());
            }
            return Err(err).with_context(|| format!("delete {host_veth}"));
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn configure_existing(
    handle: &Handle,
    netns: &str,
    ifname: &str,
    host_veth: &str,
    ip: Ipv4Addr,
    prefix: u8,
    gateway: Ipv4Addr,
    mtu: u16,
) -> Result<()> {
    let host_idx = find_index(handle, host_veth).await?;
    handle.link().set(host_idx).up().execute().await?;
    disable_rp_filter(host_veth)?;
    enable_proxy_arp(host_veth)?;

    let netns = netns.to_string();
    let ifname_owned = ifname.to_string();
    tokio::task::spawn_blocking(move || {
        configure_pod_iface(
            &netns,
            &ifname_owned,
            &ifname_owned,
            ip,
            prefix,
            gateway,
            mtu,
        )
    })
    .await
    .context("join pod netns task")??;

    enable_forwarding()?;
    install_host_route(handle, ip, host_idx).await?;
    Ok(())
}

fn read_mac_in_netns(netns: &str, ifname: &str) -> Result<[u8; 6]> {
    with_netns(netns, || mac_in_current_ns(ifname))
}

fn scan_netns_for_mac(ip: Ipv4Addr, ifname: &str) -> Result<[u8; 6]> {
    let dir = std::path::Path::new("/var/run/netns");
    if !dir.exists() {
        anyhow::bail!("no named netns under /var/run/netns");
    }
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let Some(path_str) = path.to_str() else {
            continue;
        };
        if let Ok(mac) = with_netns(path_str, || {
            if iface_has_ip(ifname, ip)? {
                mac_in_current_ns(ifname)
            } else {
                anyhow::bail!("ip mismatch")
            }
        }) {
            return Ok(mac);
        }
    }
    anyhow::bail!("pod MAC for {ip} not found in named netns")
}

fn with_netns<T>(netns: &str, f: impl FnOnce() -> Result<T>) -> Result<T> {
    let ns = File::open(netns).with_context(|| format!("open netns {netns}"))?;
    let current = File::open("/proc/self/ns/net")?;
    setns(ns.as_fd(), CloneFlags::CLONE_NEWNET).context("setns pod")?;
    let result = f();
    let restore = setns(current.as_fd(), CloneFlags::CLONE_NEWNET).context("restore host netns");
    result.and_then(|value| restore.map(|_| value))
}

fn mac_in_current_ns(ifname: &str) -> Result<[u8; 6]> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    rt.block_on(async move {
        let (conn, handle, _) = new_connection()?;
        tokio::spawn(conn);
        let mut links = handle.link().get().match_name(ifname.to_string()).execute();
        let link = links
            .try_next()
            .await?
            .ok_or_else(|| anyhow!("link {ifname} not found"))?;
        for attr in link.attributes {
            if let LinkAttribute::Address(bytes) = attr {
                if bytes.len() >= 6 {
                    let mut mac = [0u8; 6];
                    mac.copy_from_slice(&bytes[..6]);
                    return Ok(mac);
                }
            }
        }
        anyhow::bail!("MAC missing on {ifname}")
    })
}

fn iface_has_ip(ifname: &str, ip: Ipv4Addr) -> Result<bool> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    rt.block_on(async move {
        let (conn, handle, _) = new_connection()?;
        tokio::spawn(conn);
        let idx = find_index(&handle, ifname).await?;
        let mut addrs = handle.address().get().set_link_index_filter(idx).execute();
        while let Some(addr) = addrs.try_next().await? {
            for attr in addr.attributes {
                if let AddressAttribute::Address(std::net::IpAddr::V4(found)) = attr {
                    if found == ip {
                        return Ok(true);
                    }
                }
            }
        }
        Ok(false)
    })
}

async fn ensure_host_gateway(handle: &Handle, gateway: Ipv4Addr, prefix: u8) -> Result<()> {
    if !link_exists(handle, HOST_DUMMY).await? {
        handle
            .link()
            .add()
            .dummy(HOST_DUMMY.to_string())
            .execute()
            .await
            .with_context(|| format!("create {HOST_DUMMY}"))?;
    }
    let idx = find_index(handle, HOST_DUMMY).await?;
    handle.link().set(idx).up().execute().await?;
    let _ = handle
        .address()
        .add(idx, std::net::IpAddr::V4(gateway), prefix)
        .execute()
        .await;
    disable_rp_filter(HOST_DUMMY)?;
    enable_proxy_arp(HOST_DUMMY)?;
    Ok(())
}

pub async fn link_index(name: &str) -> Result<u32> {
    let (conn, handle, _) = new_connection()?;
    tokio::spawn(conn);
    find_index(&handle, name).await
}

pub async fn ensure_overlay(mtu: u16) -> Result<u32> {
    let _ = std::process::Command::new("modprobe")
        .arg("geneve")
        .status();
    let (conn, handle, _) = new_connection()?;
    tokio::spawn(conn);
    if !link_exists(&handle, OVERLAY_IFACE).await? {
        let status = std::process::Command::new("ip")
            .args([
                "link",
                "add",
                OVERLAY_IFACE,
                "type",
                "geneve",
                "dstport",
                &GENEVE_PORT.to_string(),
                "external",
            ])
            .status()
            .context("create geneve overlay")?;
        if !status.success() {
            anyhow::bail!("failed to create {OVERLAY_IFACE} geneve device");
        }
    }
    let idx = find_index(&handle, OVERLAY_IFACE).await?;
    handle
        .link()
        .set(idx)
        .up()
        .execute()
        .await
        .with_context(|| format!("bring up {OVERLAY_IFACE}"))?;
    if handle
        .link()
        .set(idx)
        .mtu(mtu as u32)
        .execute()
        .await
        .is_err()
    {
        let fallback = mtu.saturating_sub(20).max(1280);
        handle
            .link()
            .set(idx)
            .mtu(fallback as u32)
            .execute()
            .await
            .with_context(|| format!("set MTU on {OVERLAY_IFACE}"))?;
    }
    Ok(idx)
}

pub fn iface_mtu(name: &str) -> Result<u16> {
    let raw = std::fs::read_to_string(format!("/sys/class/net/{name}/mtu"))
        .with_context(|| format!("read MTU for {name}"))?;
    raw.trim()
        .parse()
        .with_context(|| format!("parse MTU {raw}"))
}

pub fn iface_ifindex(name: &str) -> Result<u32> {
    let raw = std::fs::read_to_string(format!("/sys/class/net/{name}/ifindex"))
        .with_context(|| format!("read ifindex for {name}"))?;
    raw.trim()
        .parse()
        .with_context(|| format!("parse ifindex {raw}"))
}

pub fn iface_ipv4(name: &str) -> Result<Ipv4Addr> {
    let output = std::process::Command::new("ip")
        .args(["-4", "-o", "addr", "show", "dev", name])
        .output()
        .with_context(|| format!("list IPv4 addresses on {name}"))?;
    if !output.status.success() {
        anyhow::bail!("ip addr show {name} failed");
    }
    let text = String::from_utf8_lossy(&output.stdout);
    for part in text.split_whitespace() {
        if let Some((addr, _)) = part.split_once('/') {
            if let Ok(ip) = addr.parse() {
                return Ok(ip);
            }
        }
    }
    anyhow::bail!("no IPv4 address on {name}")
}

pub fn default_uplink() -> Result<(String, u32, Ipv4Addr)> {
    let routes = std::fs::read_to_string("/proc/net/route").context("read /proc/net/route")?;
    for line in routes.lines().skip(1) {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() < 2 || cols[1] != "00000000" {
            continue;
        }
        let name = cols[0].to_string();
        let ifindex = iface_ifindex(&name)?;
        let ip = iface_ipv4(&name)?;
        return Ok((name, ifindex, ip));
    }
    let name = "eth0".to_string();
    Ok((name.clone(), iface_ifindex(&name)?, iface_ipv4(&name)?))
}

pub fn masq_ifaces() -> Result<Vec<(String, u32)>> {
    let mut out = Vec::new();
    for entry in std::fs::read_dir("/sys/class/net").context("list host interfaces")? {
        let name = entry?.file_name().to_string_lossy().into_owned();
        if name == "lo"
            || name == OVERLAY_IFACE
            || name == HOST_DUMMY
            || name.starts_with(IFACE_PREFIX)
        {
            continue;
        }
        if let Ok(ifindex) = iface_ifindex(&name) {
            out.push((name, ifindex));
        }
    }
    if out.is_empty() {
        anyhow::bail!("no uplink interface available for masquerade");
    }
    Ok(out)
}

pub fn iface_mac(name: &str) -> Result<[u8; 6]> {
    let raw = std::fs::read_to_string(format!("/sys/class/net/{name}/address"))
        .with_context(|| format!("read MAC for {name}"))?;
    let mut mac = [0u8; 6];
    for (i, part) in raw.trim().split(':').enumerate() {
        if i >= 6 {
            break;
        }
        mac[i] = u8::from_str_radix(part, 16).with_context(|| format!("parse MAC {raw}"))?;
    }
    Ok(mac)
}

async fn link_exists(handle: &Handle, name: &str) -> Result<bool> {
    Ok(find_index(handle, name).await.is_ok())
}

async fn find_index(handle: &Handle, name: &str) -> Result<u32> {
    let mut links = handle.link().get().match_name(name.to_string()).execute();
    if let Some(link) = links.try_next().await? {
        Ok(link.header.index)
    } else {
        Err(anyhow!("link {name} not found"))
    }
}

async fn install_host_route(handle: &Handle, ip: Ipv4Addr, host_idx: u32) -> Result<()> {
    let _ = handle
        .route()
        .add()
        .v4()
        .destination_prefix(ip, 32)
        .output_interface(host_idx)
        .execute()
        .await;
    Ok(())
}

fn disable_rp_filter(iface: &str) -> Result<()> {
    write_sysctl(&format!("/proc/sys/net/ipv4/conf/{iface}/rp_filter"), "0")
}

fn enable_proxy_arp(iface: &str) -> Result<()> {
    write_sysctl(&format!("/proc/sys/net/ipv4/conf/{iface}/proxy_arp"), "1")
}

fn enable_forwarding() -> Result<()> {
    write_sysctl("/proc/sys/net/ipv4/ip_forward", "1")
}

fn write_sysctl(path: &str, value: &str) -> Result<()> {
    std::fs::write(path, value).with_context(|| format!("write {path}"))
}

#[allow(clippy::too_many_arguments)]
fn configure_pod_iface(
    netns: &str,
    current_name: &str,
    target_name: &str,
    ip: Ipv4Addr,
    prefix: u8,
    gateway: Ipv4Addr,
    mtu: u16,
) -> Result<()> {
    let ns = File::open(netns).with_context(|| format!("open netns {netns}"))?;
    let current = File::open("/proc/self/ns/net")?;
    setns(ns.as_fd(), CloneFlags::CLONE_NEWNET).context("setns pod")?;
    let result = configure_pod_iface_in_ns(current_name, target_name, ip, prefix, gateway, mtu);
    let restore = setns(current.as_fd(), CloneFlags::CLONE_NEWNET).context("restore host netns");
    result.and(restore)
}

#[allow(clippy::too_many_arguments)]
fn configure_pod_iface_in_ns(
    current_name: &str,
    target_name: &str,
    ip: Ipv4Addr,
    prefix: u8,
    gateway: Ipv4Addr,
    mtu: u16,
) -> Result<()> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    rt.block_on(async move {
        let (conn, handle, _) = new_connection()?;
        tokio::spawn(conn);
        if let Ok(lo) = find_index(&handle, "lo").await {
            handle.link().set(lo).up().execute().await?;
        }
        if current_name != target_name {
            let idx = find_index(&handle, current_name).await?;
            handle.link().set(idx).down().execute().await?;
            handle
                .link()
                .set(idx)
                .name(target_name.to_string())
                .execute()
                .await?;
        }
        let idx = find_index(&handle, target_name).await?;
        handle
            .link()
            .set(idx)
            .mtu(mtu as u32)
            .up()
            .execute()
            .await?;
        if let Err(err) = handle
            .address()
            .add(idx, std::net::IpAddr::V4(ip), prefix)
            .execute()
            .await
        {
            let msg = err.to_string();
            if !msg.contains("File exists") && !msg.contains("EEXIST") {
                return Err(err).context("assign pod address");
            }
        }
        handle
            .route()
            .add()
            .v4()
            .destination_prefix(Ipv4Addr::UNSPECIFIED, 0)
            .gateway(gateway)
            .replace()
            .execute()
            .await
            .context("install pod default route")?;
        Ok(())
    })
}
