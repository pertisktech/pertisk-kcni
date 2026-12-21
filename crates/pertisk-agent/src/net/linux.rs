use std::fs::File;
use std::net::{Ipv4Addr, Ipv6Addr};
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
    netns_fd: Option<std::os::fd::RawFd>,
    ifname: &str,
    host_veth: &str,
    ip: Ipv4Addr,
    prefix: u8,
    gateway: Ipv4Addr,
    mtu: u16,
    ip6: Option<Ipv6Addr>,
    prefix6: Option<u8>,
    gateway6: Option<Ipv6Addr>,
) -> Result<()> {
    let (conn, handle, _) = new_connection()?;
    tokio::spawn(conn);

    let resolved = resolve_netns(netns);
    let netns = resolved.as_str();

    ensure_host_gateway(&handle, gateway, prefix).await?;
    if let (Some(gw6), Some(p6)) = (gateway6, prefix6) {
        ensure_host_gateway6(&handle, gw6, p6).await?;
    }

    if link_exists(&handle, host_veth).await? {
        return configure_existing(
            &handle, netns, netns_fd, ifname, host_veth, ip, prefix, gateway, mtu, ip6, prefix6,
            gateway6,
        )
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
    enable_accept_local(host_veth)?;
    enable_proxy_arp(host_veth)?;
    if ip6.is_some() {
        enable_ipv6_iface(host_veth)?;
    }

    let ns = open_netns(netns, netns_fd)?;
    handle
        .link()
        .set(peer_idx)
        .setns_by_fd(ns.as_raw_fd())
        .execute()
        .await
        .with_context(|| format!("move peer into pod netns {netns}"))?;

    handle.link().set(host_idx).up().execute().await?;

    let netns = netns.to_string();
    let ifname = ifname.to_string();
    tokio::task::spawn_blocking(move || {
        configure_pod_iface(
            &netns, netns_fd, &peer_tmp, &ifname, ip, prefix, gateway, mtu, ip6, prefix6, gateway6,
        )
    })
    .await
    .context("join pod netns task")??;

    enable_forwarding()?;
    install_host_route(&handle, ip, host_idx).await?;
    if let Some(addr6) = ip6 {
        install_host_route6(&handle, addr6, host_idx).await?;
        if let Some(gw6) = gateway6 {
            install_proxy_ndp6(host_veth, gw6)?;
        }
    }
    Ok(())
}

pub async fn iface_mac_in_netns(
    netns: &str,
    netns_fd: Option<std::os::fd::RawFd>,
    ifname: &str,
) -> Result<[u8; 6]> {
    let netns = netns.to_string();
    let ifname = ifname.to_string();
    tokio::task::spawn_blocking(move || read_mac_in_netns(&netns, netns_fd, &ifname))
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

pub async fn iface_has_ipv4_in_netns(
    netns: &str,
    netns_fd: Option<std::os::fd::RawFd>,
    ifname: &str,
    ip: Ipv4Addr,
) -> Result<bool> {
    let netns = netns.to_string();
    let ifname = ifname.to_string();
    tokio::task::spawn_blocking(move || with_netns(&netns, netns_fd, || iface_has_ip(&ifname, ip)))
        .await
        .context("join pod netns for address check")?
}

pub async fn iface_has_ipv6_in_netns(
    netns: &str,
    netns_fd: Option<std::os::fd::RawFd>,
    ifname: &str,
    ip: Ipv6Addr,
) -> Result<bool> {
    let netns = netns.to_string();
    let ifname = ifname.to_string();
    tokio::task::spawn_blocking(move || with_netns(&netns, netns_fd, || iface_has_ip6(&ifname, ip)))
        .await
        .context("join pod netns for IPv6 address check")?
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
    netns_fd: Option<std::os::fd::RawFd>,
    ifname: &str,
    host_veth: &str,
    ip: Ipv4Addr,
    prefix: u8,
    gateway: Ipv4Addr,
    mtu: u16,
    ip6: Option<Ipv6Addr>,
    prefix6: Option<u8>,
    gateway6: Option<Ipv6Addr>,
) -> Result<()> {
    let host_idx = find_index(handle, host_veth).await?;
    handle.link().set(host_idx).up().execute().await?;
    disable_rp_filter(host_veth)?;
    enable_accept_local(host_veth)?;
    enable_proxy_arp(host_veth)?;
    if ip6.is_some() {
        enable_ipv6_iface(host_veth)?;
    }

    let netns = netns.to_string();
    let ifname_owned = ifname.to_string();
    tokio::task::spawn_blocking(move || {
        configure_pod_iface(
            &netns,
            netns_fd,
            &ifname_owned,
            &ifname_owned,
            ip,
            prefix,
            gateway,
            mtu,
            ip6,
            prefix6,
            gateway6,
        )
    })
    .await
    .context("join pod netns task")??;

    enable_forwarding()?;
    install_host_route(handle, ip, host_idx).await?;
    if let Some(addr6) = ip6 {
        install_host_route6(handle, addr6, host_idx).await?;
        if let Some(gw6) = gateway6 {
            install_proxy_ndp6(host_veth, gw6)?;
        }
    }
    Ok(())
}

fn read_mac_in_netns(
    netns: &str,
    netns_fd: Option<std::os::fd::RawFd>,
    ifname: &str,
) -> Result<[u8; 6]> {
    with_netns(netns, netns_fd, || mac_in_current_ns(ifname))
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
        if let Ok(mac) = with_netns(path_str, None, || {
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

fn resolve_netns(netns: &str) -> String {
    if netns.is_empty() || netns_usable(netns) {
        return netns.to_string();
    }
    if netns.starts_with('/') {
        let host_view = format!("/proc/1/root{netns}");
        if netns_usable(&host_view) {
            return host_view;
        }
    }
    netns.to_string()
}

fn netns_usable(path: &str) -> bool {
    use std::os::unix::fs::MetadataExt;
    // Named netns bind mounts are nsfs; those inode numbers start at 0xf000_0000.
    std::fs::metadata(path)
        .map(|meta| meta.ino() >= 0xf000_0000)
        .unwrap_or(false)
}

fn open_netns(netns: &str, netns_fd: Option<std::os::fd::RawFd>) -> Result<File> {
    if let Some(raw) = netns_fd {
        use std::os::fd::BorrowedFd;
        let borrowed = unsafe { BorrowedFd::borrow_raw(raw) };
        let owned = borrowed
            .try_clone_to_owned()
            .with_context(|| format!("dup netns fd for {netns}"))?;
        return Ok(File::from(owned));
    }
    let path = resolve_netns(netns);
    File::open(&path).with_context(|| format!("open netns {path}"))
}

fn with_netns<T>(
    netns: &str,
    netns_fd: Option<std::os::fd::RawFd>,
    f: impl FnOnce() -> Result<T>,
) -> Result<T> {
    let ns = open_netns(netns, netns_fd)?;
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

fn iface_has_ip6(ifname: &str, ip: Ipv6Addr) -> Result<bool> {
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
                if let AddressAttribute::Address(std::net::IpAddr::V6(found)) = attr {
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

async fn ensure_host_gateway6(handle: &Handle, gateway: Ipv6Addr, prefix: u8) -> Result<()> {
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
        .add(idx, std::net::IpAddr::V6(gateway), prefix)
        .execute()
        .await;
    enable_ipv6_iface(HOST_DUMMY)?;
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
    enable_forwarding()?;
    let _ = write_sysctl(
        &format!("/proc/sys/net/ipv4/conf/{OVERLAY_IFACE}/rp_filter"),
        "0",
    );
    let _ = write_sysctl(
        &format!("/proc/sys/net/ipv4/conf/{OVERLAY_IFACE}/accept_local"),
        "1",
    );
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

pub fn iface_ipv6(name: &str) -> Result<Ipv6Addr> {
    let output = std::process::Command::new("ip")
        .args(["-6", "-o", "addr", "show", "dev", name, "scope", "global"])
        .output()
        .with_context(|| format!("list IPv6 addresses on {name}"))?;
    if !output.status.success() {
        anyhow::bail!("ip -6 addr show {name} failed");
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let mut fallback = None;
    for part in text.split_whitespace() {
        if let Some((addr, prefix)) = part.split_once('/') {
            if let Ok(ip) = addr.parse::<Ipv6Addr>() {
                if prefix != "128" {
                    return Ok(ip);
                }
                fallback = Some(ip);
            }
        }
    }
    fallback.ok_or_else(|| anyhow!("no IPv6 address on {name}"))
}

pub fn add_vip(iface: &str, ip: std::net::IpAddr) -> Result<()> {
    match ip {
        std::net::IpAddr::V4(v4) => {
            let spec = format!("{v4}/32");
            let status = std::process::Command::new("ip")
                .args(["addr", "replace", &spec, "dev", iface])
                .status()
                .with_context(|| format!("add VIP {spec} on {iface}"))?;
            if !status.success() {
                anyhow::bail!("ip addr replace {spec} dev {iface} failed");
            }
        }
        std::net::IpAddr::V6(v6) => {
            let spec = format!("{v6}/128");
            if ipv6_vip_ready(iface, v6)? {
                return Ok(());
            }
            let _ = std::process::Command::new("ip")
                .args(["addr", "del", &spec, "dev", iface])
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status();
            // Deprecated (preferred_lft 0) keeps the VIP out of source address
            // selection and node InternalIP discovery; it still receives traffic.
            let status = std::process::Command::new("ip")
                .args([
                    "-6",
                    "addr",
                    "add",
                    &spec,
                    "dev",
                    iface,
                    "nodad",
                    "preferred_lft",
                    "0",
                ])
                .status()
                .with_context(|| format!("add VIP {spec} on {iface}"))?;
            if !status.success() {
                anyhow::bail!("ip -6 addr add {spec} dev {iface} nodad preferred_lft 0 failed");
            }
        }
    }
    Ok(())
}

fn ipv6_vip_ready(iface: &str, vip: Ipv6Addr) -> Result<bool> {
    let output = std::process::Command::new("ip")
        .args(["-6", "addr", "show", "dev", iface])
        .output()
        .with_context(|| format!("list IPv6 addresses on {iface}"))?;
    if !output.status.success() {
        anyhow::bail!("ip -6 addr show {iface} failed");
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let needle = vip.to_string();
    for line in text.lines() {
        if line.contains(&needle) && line.contains("/128") {
            return Ok(!line.contains("dadfailed")
                && !line.contains("tentative")
                && line.contains("deprecated"));
        }
    }
    Ok(false)
}

pub fn del_vip(iface: &str, ip: std::net::IpAddr) -> Result<()> {
    let spec = match ip {
        std::net::IpAddr::V4(v4) => format!("{v4}/32"),
        std::net::IpAddr::V6(v6) => format!("{v6}/128"),
    };
    // Non-holders call this every reconcile; "address not found" is expected.
    let _ = std::process::Command::new("ip")
        .args(["addr", "del", &spec, "dev", iface])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
    Ok(())
}

pub fn send_garp(iface: &str, mac: [u8; 6], ip: Ipv4Addr) -> Result<()> {
    let ifindex = iface_ifindex(iface)? as i32;
    let mut frame = [0u8; 42];
    frame[0..6].copy_from_slice(&[0xff; 6]);
    frame[6..12].copy_from_slice(&mac);
    frame[12..14].copy_from_slice(&0x0806u16.to_be_bytes());
    frame[14..16].copy_from_slice(&1u16.to_be_bytes());
    frame[16..18].copy_from_slice(&0x0800u16.to_be_bytes());
    frame[18] = 6;
    frame[19] = 4;
    frame[20..22].copy_from_slice(&2u16.to_be_bytes());
    frame[22..28].copy_from_slice(&mac);
    frame[28..32].copy_from_slice(&ip.octets());
    frame[32..38].copy_from_slice(&[0xff; 6]);
    frame[38..42].copy_from_slice(&ip.octets());
    send_l2(ifindex, &frame)
}

pub fn send_unsolicited_na(iface: &str, mac: [u8; 6], ip: Ipv6Addr) -> Result<()> {
    let ifindex = iface_ifindex(iface)? as i32;
    let mut frame = [0u8; 86];
    let dst_mac = [0x33, 0x33, 0x00, 0x00, 0x00, 0x01];
    frame[0..6].copy_from_slice(&dst_mac);
    frame[6..12].copy_from_slice(&mac);
    frame[12..14].copy_from_slice(&0x86ddu16.to_be_bytes());
    frame[14] = 0x60;
    frame[18..20].copy_from_slice(&32u16.to_be_bytes());
    frame[20] = 58;
    frame[21] = 255;
    frame[22..38].copy_from_slice(&ip.octets());
    let all_nodes = [0xff, 0x02, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1];
    frame[38..54].copy_from_slice(&all_nodes);
    frame[54] = 136;
    frame[58] = 0x20;
    frame[62..78].copy_from_slice(&ip.octets());
    frame[78] = 2;
    frame[79] = 1;
    frame[80..86].copy_from_slice(&mac);
    let csum = icmpv6_checksum(&frame[22..38], &frame[38..54], &frame[54..86]);
    frame[56..58].copy_from_slice(&csum.to_be_bytes());
    send_l2(ifindex, &frame)
}

fn icmpv6_checksum(src: &[u8], dst: &[u8], payload: &[u8]) -> u16 {
    let mut sum = 0u32;
    for chunk in src.chunks(2).chain(dst.chunks(2)).chain(payload.chunks(2)) {
        let word = if chunk.len() == 2 {
            u16::from_be_bytes([chunk[0], chunk[1]])
        } else {
            u16::from_be_bytes([chunk[0], 0])
        };
        sum += u32::from(word);
    }
    sum += 58;
    sum += payload.len() as u32;
    while sum >> 16 != 0 {
        sum = (sum & 0xffff) + (sum >> 16);
    }
    !(sum as u16)
}

fn send_l2(ifindex: i32, frame: &[u8]) -> Result<()> {
    use nix::sys::socket::{socket, AddressFamily, SockFlag, SockProtocol, SockType};
    use std::os::fd::AsRawFd;
    let fd = socket(
        AddressFamily::Packet,
        SockType::Raw,
        SockFlag::empty(),
        SockProtocol::EthAll,
    )
    .context("open AF_PACKET")?;
    let mut addr: nix::libc::sockaddr_ll = unsafe { std::mem::zeroed() };
    addr.sll_family = nix::libc::AF_PACKET as u16;
    addr.sll_protocol = u16::from_be_bytes([frame[12], frame[13]]).to_be();
    addr.sll_ifindex = ifindex;
    addr.sll_halen = 6;
    addr.sll_addr[..6].copy_from_slice(&frame[0..6]);
    let sent = unsafe {
        nix::libc::sendto(
            fd.as_raw_fd(),
            frame.as_ptr().cast(),
            frame.len(),
            0,
            (&addr as *const nix::libc::sockaddr_ll).cast(),
            std::mem::size_of::<nix::libc::sockaddr_ll>() as u32,
        )
    };
    if sent < 0 {
        anyhow::bail!("send L2 frame failed");
    }
    Ok(())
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
    let mut fallback = None;
    for part in text.split_whitespace() {
        if let Some((addr, prefix)) = part.split_once('/') {
            if let Ok(ip) = addr.parse::<Ipv4Addr>() {
                if prefix != "32" {
                    return Ok(ip);
                }
                fallback = Some(ip);
            }
        }
    }
    fallback.ok_or_else(|| anyhow!("no IPv4 address on {name}"))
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

async fn install_host_route6(handle: &Handle, ip: Ipv6Addr, host_idx: u32) -> Result<()> {
    let _ = handle
        .route()
        .add()
        .v6()
        .destination_prefix(ip, 128)
        .output_interface(host_idx)
        .execute()
        .await;
    Ok(())
}

fn install_proxy_ndp6(iface: &str, gateway: Ipv6Addr) -> Result<()> {
    // IPv6 proxy_ndp is not automatic like proxy_arp. Pods NDP the gateway,
    // and the host veth must answer with its own MAC.
    let status = std::process::Command::new("ip")
        .args([
            "-6",
            "neigh",
            "replace",
            "proxy",
            &gateway.to_string(),
            "dev",
            iface,
        ])
        .status()
        .context("install IPv6 proxy neighbor for gateway")?;
    if !status.success() {
        anyhow::bail!("failed to install IPv6 proxy neighbor for {gateway} on {iface}");
    }
    Ok(())
}

/// Re-applies rp_filter=0 and accept_local=1 on pertisk-owned interfaces.
/// systemd-udevd runs systemd-sysctl for every new link, and distro defaults
/// such as `net.ipv4.conf.*.rp_filter = 1` can land after the agent's own
/// write, which makes strict reverse-path filtering drop overlay traffic.
/// Returns the interfaces that had drifted.
pub fn enforce_iface_sysctls() -> Vec<String> {
    let Ok(entries) = std::fs::read_dir("/proc/sys/net/ipv4/conf") else {
        return Vec::new();
    };
    let mut fixed = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !(name.starts_with(OVERLAY_IFACE)
            || name == HOST_DUMMY
            || name.starts_with(IFACE_PREFIX))
        {
            continue;
        }
        let mut drifted = false;
        for (key, want) in [("rp_filter", "0"), ("accept_local", "1")] {
            let path = format!("/proc/sys/net/ipv4/conf/{name}/{key}");
            let current = std::fs::read_to_string(&path).unwrap_or_default();
            if current.trim() != want && write_sysctl(&path, want).is_ok() {
                drifted = true;
            }
        }
        if drifted {
            fixed.push(name);
        }
    }
    fixed
}

fn disable_rp_filter(iface: &str) -> Result<()> {
    write_sysctl(&format!("/proc/sys/net/ipv4/conf/{iface}/rp_filter"), "0")
}

fn enable_accept_local(iface: &str) -> Result<()> {
    write_sysctl(
        &format!("/proc/sys/net/ipv4/conf/{iface}/accept_local"),
        "1",
    )
}

fn enable_proxy_arp(iface: &str) -> Result<()> {
    write_sysctl(&format!("/proc/sys/net/ipv4/conf/{iface}/proxy_arp"), "1")
}

fn enable_forwarding() -> Result<()> {
    write_sysctl("/proc/sys/net/ipv4/ip_forward", "1")?;
    // VIP /32 and NodePort SNAT make reverse-path sources local to the node.
    // Linux drops those as martians unless accept_local is set, and strict
    // rp_filter drops them because the VIP is not on the ingress veth.
    write_sysctl("/proc/sys/net/ipv4/conf/all/accept_local", "1")?;
    write_sysctl("/proc/sys/net/ipv4/conf/default/accept_local", "1")?;
    write_sysctl("/proc/sys/net/ipv4/conf/all/rp_filter", "0")?;
    write_sysctl("/proc/sys/net/ipv4/conf/default/rp_filter", "0")?;
    let _ = write_sysctl("/proc/sys/net/ipv6/conf/all/forwarding", "1");
    Ok(())
}

fn enable_ipv6_iface(iface: &str) -> Result<()> {
    write_sysctl(
        &format!("/proc/sys/net/ipv6/conf/{iface}/disable_ipv6"),
        "0",
    )?;
    write_sysctl(&format!("/proc/sys/net/ipv6/conf/{iface}/proxy_ndp"), "1")?;
    let _ = write_sysctl(&format!("/proc/sys/net/ipv6/conf/{iface}/forwarding"), "1");
    Ok(())
}

fn write_sysctl(path: &str, value: &str) -> Result<()> {
    std::fs::write(path, value).with_context(|| format!("write {path}"))
}

#[allow(clippy::too_many_arguments)]
fn configure_pod_iface(
    netns: &str,
    netns_fd: Option<std::os::fd::RawFd>,
    current_name: &str,
    target_name: &str,
    ip: Ipv4Addr,
    prefix: u8,
    gateway: Ipv4Addr,
    mtu: u16,
    ip6: Option<Ipv6Addr>,
    prefix6: Option<u8>,
    gateway6: Option<Ipv6Addr>,
) -> Result<()> {
    let ns = open_netns(netns, netns_fd)?;
    let current = File::open("/proc/self/ns/net")?;
    setns(ns.as_fd(), CloneFlags::CLONE_NEWNET).context("setns pod")?;
    let result = configure_pod_iface_in_ns(
        current_name,
        target_name,
        ip,
        prefix,
        gateway,
        mtu,
        ip6,
        prefix6,
        gateway6,
    );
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
    ip6: Option<Ipv6Addr>,
    prefix6: Option<u8>,
    gateway6: Option<Ipv6Addr>,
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
        let mtu = if ip6.is_some() { mtu.max(1280) } else { mtu };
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
        if let (Some(addr6), Some(_p6), Some(gw6)) = (ip6, prefix6, gateway6) {
            let _ = write_sysctl(
                &format!("/proc/sys/net/ipv6/conf/{target_name}/disable_ipv6"),
                "0",
            );
            let _ = write_sysctl(
                &format!("/proc/sys/net/ipv6/conf/{target_name}/accept_ra"),
                "0",
            );
            // /128 keeps peer addresses off-link so the Pod NDPs the gateway,
            // matching the IPv4 proxy-ARP model.
            if let Err(err) = handle
                .address()
                .add(idx, std::net::IpAddr::V6(addr6), 128)
                .execute()
                .await
            {
                let msg = err.to_string();
                if !msg.contains("File exists") && !msg.contains("EEXIST") {
                    return Err(err).context("assign pod IPv6 address");
                }
            }
            handle
                .route()
                .add()
                .v6()
                .destination_prefix(gw6, 128)
                .output_interface(idx)
                .replace()
                .execute()
                .await
                .context("install pod IPv6 gateway route")?;
            handle
                .route()
                .add()
                .v6()
                .destination_prefix(Ipv6Addr::UNSPECIFIED, 0)
                .gateway(gw6)
                .replace()
                .execute()
                .await
                .context("install pod IPv6 default route")?;
        }
        Ok(())
    })
}
