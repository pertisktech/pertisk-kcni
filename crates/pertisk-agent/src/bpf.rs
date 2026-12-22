#[cfg(target_os = "linux")]
mod linux;
#[cfg(any(target_os = "linux", test))]
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
mod stale_ct;
#[cfg(target_os = "linux")]
pub use linux::{
    Dataplane, EndpointDump, FlowKeyVal, FlowMaps, PolicyProgram, ServiceProgram, ServiceProgram6,
};

#[cfg(not(target_os = "linux"))]
use anyhow::Result;
#[cfg(not(target_os = "linux"))]
use pertisk_common::Config;

#[cfg(not(target_os = "linux"))]
#[derive(Clone, Debug)]
pub struct EndpointDump {
    pub ip: std::net::Ipv4Addr,
    pub ifindex: u32,
    pub host_mac: [u8; 6],
    pub pod_mac: [u8; 6],
}

#[cfg(not(target_os = "linux"))]
pub struct Dataplane;

#[cfg(not(target_os = "linux"))]
impl Dataplane {
    pub fn load(_cfg: &Config, _overlay_ifindex: u32) -> Result<Self> {
        Ok(Self)
    }

    pub fn add_peer(&mut self, _peer: &crate::peers::Peer) -> Result<()> {
        Ok(())
    }

    pub fn del_peer(&mut self, _cidr: &str) -> Result<()> {
        Ok(())
    }

    pub fn attach_endpoint(
        &mut self,
        _host_veth: &str,
        _ifindex: u32,
        _ip: std::net::Ipv4Addr,
        _host_mac: [u8; 6],
        _pod_mac: [u8; 6],
        _ip6: Option<std::net::Ipv6Addr>,
    ) -> Result<()> {
        Ok(())
    }

    pub fn detach_endpoint(
        &mut self,
        _ifindex: u32,
        _ip: Option<std::net::Ipv4Addr>,
        _ip6: Option<std::net::Ipv6Addr>,
    ) -> Result<()> {
        Ok(())
    }

    pub fn attached(&self) -> Vec<u32> {
        Vec::new()
    }

    pub fn pin_path(&self) -> &std::path::Path {
        std::path::Path::new("")
    }

    pub fn pass_count(&self) -> u64 {
        0
    }

    pub fn drop_counts(&self) -> Vec<u64> {
        Vec::new()
    }

    pub fn endpoints(&self) -> Result<Vec<EndpointDump>> {
        Ok(Vec::new())
    }

    pub fn apply_config(&mut self, _cfg: &pertisk_common::Config) -> Result<()> {
        Ok(())
    }

    pub fn programs_attached(&self) -> bool {
        false
    }

    pub fn replace_services(&mut self, _services: &[ServiceProgram]) -> Result<()> {
        Ok(())
    }

    pub fn replace_services6(&mut self, _services: &[ServiceProgram6]) -> Result<()> {
        Ok(())
    }

    pub fn replace_node_ips(&mut self, _ips: &[std::net::Ipv4Addr]) -> Result<()> {
        Ok(())
    }

    pub fn replace_node_ips6(
        &mut self,
        _ips: &[(std::net::Ipv6Addr, std::net::Ipv4Addr)],
    ) -> Result<()> {
        Ok(())
    }

    pub fn del_peer6(&mut self, _cidr6: &str) -> Result<()> {
        Ok(())
    }

    pub fn replace_policy(&mut self, _policy: &PolicyProgram) -> Result<()> {
        Ok(())
    }

    pub fn policy_allow_count(&self) -> u64 {
        0
    }

    pub fn services(&self) -> Result<Vec<ServiceDump>> {
        Ok(Vec::new())
    }

    pub fn policy_endpoints(&self) -> Result<Vec<(std::net::Ipv4Addr, u32)>> {
        Ok(Vec::new())
    }

    pub fn policy_allows(
        &self,
        _owner: Option<std::net::Ipv4Addr>,
    ) -> Result<Vec<PolicyAllowDump>> {
        Ok(Vec::new())
    }
}

#[cfg(not(target_os = "linux"))]
#[derive(Clone, Debug)]
#[allow(dead_code)]
pub struct ServiceProgram {
    pub vip: std::net::Ipv4Addr,
    pub port: u16,
    pub proto: u8,
    pub id: u32,
    pub backends: Vec<(std::net::Ipv4Addr, u16)>,
}

#[cfg(not(target_os = "linux"))]
#[derive(Clone, Debug, Default)]
pub struct PolicyProgram {
    pub endpoints: std::collections::HashMap<u32, pertisk_common::PolicyEp>,
    pub ingress_allows:
        std::collections::HashMap<pertisk_common::PolicyAllowKey, pertisk_common::PolicyAllowVal>,
    pub egress_allows:
        std::collections::HashMap<pertisk_common::PolicyAllowKey, pertisk_common::PolicyAllowVal>,
    pub ingress_cidrs: std::collections::HashMap<
        (pertisk_common::PolicyLpmData, u32),
        pertisk_common::PolicyCidrVal,
    >,
    pub egress_cidrs: std::collections::HashMap<
        (pertisk_common::PolicyLpmData, u32),
        pertisk_common::PolicyCidrVal,
    >,
    pub ports: std::collections::HashMap<pertisk_common::PolicyPortKey, u8>,
    pub endpoints6: std::collections::HashMap<[u8; 16], pertisk_common::PolicyEp>,
    pub ingress_allows6:
        std::collections::HashMap<pertisk_common::PolicyAllowKey6, pertisk_common::PolicyAllowVal>,
    pub egress_allows6:
        std::collections::HashMap<pertisk_common::PolicyAllowKey6, pertisk_common::PolicyAllowVal>,
    pub ingress_cidrs6: std::collections::HashMap<
        (pertisk_common::PolicyLpmData6, u32),
        pertisk_common::PolicyCidrVal,
    >,
    pub egress_cidrs6: std::collections::HashMap<
        (pertisk_common::PolicyLpmData6, u32),
        pertisk_common::PolicyCidrVal,
    >,
}

#[cfg(not(target_os = "linux"))]
#[derive(Clone, Debug)]
pub struct ServiceProgram6 {
    pub vip: std::net::Ipv6Addr,
    pub port: u16,
    pub proto: u8,
    pub id: u32,
    pub backends: Vec<(std::net::Ipv6Addr, u16)>,
}

#[cfg(not(target_os = "linux"))]
#[derive(Clone, Debug)]
pub struct ServiceDump {
    pub vip: std::net::Ipv4Addr,
    pub port: u16,
    pub proto: u8,
    pub backends: Vec<(std::net::Ipv4Addr, u16)>,
}

#[cfg(not(target_os = "linux"))]
#[derive(Clone, Debug)]
pub struct PolicyAllowDump {
    pub owner: std::net::Ipv4Addr,
    pub peer: std::net::Ipv4Addr,
    pub port: u16,
    pub proto: u8,
    pub direction: String,
}
