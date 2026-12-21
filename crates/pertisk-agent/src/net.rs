#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
pub use linux::{
    add_vip, default_uplink, del_vip, delete_peer_route, enforce_iface_sysctls, ensure_overlay,
    find_pod_mac, iface_has_ipv4_in_netns, iface_has_ipv6_in_netns, iface_ipv4, iface_ipv6,
    iface_mac, iface_mac_in_netns, iface_mtu, link_index, list_host_veths, masq_ifaces,
    replace_peer_route, send_garp, send_unsolicited_na, setup_veth, teardown_veth,
};

#[cfg(not(target_os = "linux"))]
use std::net::Ipv4Addr;

#[cfg(not(target_os = "linux"))]
use anyhow::Result;

#[cfg(not(target_os = "linux"))]
#[allow(clippy::too_many_arguments)]
pub async fn setup_veth(
    _netns: &str,
    _netns_fd: Option<i32>,
    _ifname: &str,
    _host_veth: &str,
    _ip: Ipv4Addr,
    _prefix: u8,
    _gateway: Ipv4Addr,
    _mtu: u16,
    _ip6: Option<std::net::Ipv6Addr>,
    _prefix6: Option<u8>,
    _gateway6: Option<std::net::Ipv6Addr>,
) -> Result<()> {
    anyhow::bail!("veth setup requires Linux")
}

#[cfg(not(target_os = "linux"))]
pub async fn teardown_veth(_host_veth: &str) -> Result<()> {
    Ok(())
}

#[cfg(not(target_os = "linux"))]
pub async fn link_index(_name: &str) -> Result<u32> {
    anyhow::bail!("link index requires Linux")
}

#[cfg(not(target_os = "linux"))]
pub fn iface_mac(_name: &str) -> Result<[u8; 6]> {
    anyhow::bail!("iface MAC requires Linux")
}

#[cfg(not(target_os = "linux"))]
pub async fn iface_mac_in_netns(
    _netns: &str,
    _netns_fd: Option<i32>,
    _ifname: &str,
) -> Result<[u8; 6]> {
    anyhow::bail!("iface MAC requires Linux")
}

#[cfg(not(target_os = "linux"))]
pub async fn find_pod_mac(_ip: Ipv4Addr, _ifname: &str) -> Result<[u8; 6]> {
    anyhow::bail!("pod MAC lookup requires Linux")
}

#[cfg(not(target_os = "linux"))]
pub fn enforce_iface_sysctls() -> Vec<String> {
    Vec::new()
}

#[cfg(not(target_os = "linux"))]
pub async fn ensure_overlay(_mtu: u16) -> Result<u32> {
    anyhow::bail!("overlay requires Linux")
}

#[cfg(not(target_os = "linux"))]
pub fn iface_mtu(_name: &str) -> Result<u16> {
    anyhow::bail!("MTU requires Linux")
}

#[cfg(not(target_os = "linux"))]
pub async fn list_host_veths() -> Result<Vec<String>> {
    Ok(Vec::new())
}

#[cfg(not(target_os = "linux"))]
pub async fn iface_has_ipv4_in_netns(
    _netns: &str,
    _netns_fd: Option<i32>,
    _ifname: &str,
    _ip: Ipv4Addr,
) -> Result<bool> {
    anyhow::bail!("iface address check requires Linux")
}

#[cfg(not(target_os = "linux"))]
pub async fn iface_has_ipv6_in_netns(
    _netns: &str,
    _netns_fd: Option<i32>,
    _ifname: &str,
    _ip: std::net::Ipv6Addr,
) -> Result<bool> {
    anyhow::bail!("iface address check requires Linux")
}

#[cfg(not(target_os = "linux"))]
pub fn replace_peer_route(_cidr: &str, _underlay: Ipv4Addr) -> Result<()> {
    Ok(())
}

#[cfg(not(target_os = "linux"))]
pub fn delete_peer_route(_cidr: &str) -> Result<()> {
    Ok(())
}

#[cfg(not(target_os = "linux"))]
#[allow(dead_code)]
pub fn default_uplink() -> Result<(String, u32, Ipv4Addr)> {
    anyhow::bail!("uplink lookup requires Linux")
}

#[cfg(not(target_os = "linux"))]
#[allow(dead_code)]
pub fn masq_ifaces() -> Result<Vec<(String, u32)>> {
    Ok(Vec::new())
}

#[cfg(not(target_os = "linux"))]
#[allow(dead_code)]
pub fn iface_ipv4(_name: &str) -> Result<Ipv4Addr> {
    anyhow::bail!("iface IPv4 lookup requires Linux")
}

#[cfg(not(target_os = "linux"))]
#[allow(dead_code)]
pub fn iface_ipv6(_name: &str) -> Result<std::net::Ipv6Addr> {
    anyhow::bail!("iface IPv6 lookup requires Linux")
}

#[cfg(not(target_os = "linux"))]
#[allow(dead_code)]
pub fn add_vip(_iface: &str, _ip: std::net::IpAddr) -> Result<()> {
    anyhow::bail!("VIP assignment requires Linux")
}

#[cfg(not(target_os = "linux"))]
#[allow(dead_code)]
pub fn del_vip(_iface: &str, _ip: std::net::IpAddr) -> Result<()> {
    Ok(())
}

#[cfg(not(target_os = "linux"))]
#[allow(dead_code)]
pub fn send_garp(_iface: &str, _mac: [u8; 6], _ip: Ipv4Addr) -> Result<()> {
    anyhow::bail!("gratuitous ARP requires Linux")
}

#[cfg(not(target_os = "linux"))]
#[allow(dead_code)]
pub fn send_unsolicited_na(_iface: &str, _mac: [u8; 6], _ip: std::net::Ipv6Addr) -> Result<()> {
    anyhow::bail!("unsolicited NA requires Linux")
}
