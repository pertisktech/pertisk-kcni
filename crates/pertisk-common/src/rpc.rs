use serde::{Deserialize, Serialize};
use std::net::{Ipv4Addr, Ipv6Addr};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Request {
    Status,
    Add {
        container_id: String,
        ifname: String,
        netns: String,
        #[serde(default)]
        pod_namespace: String,
        #[serde(default)]
        pod_name: String,
        #[serde(default)]
        pod_uid: String,
    },
    Del {
        container_id: String,
        ifname: String,
        netns: String,
    },
    Check {
        container_id: String,
        ifname: String,
        netns: String,
    },
    Endpoints,
    AddPeer {
        cidr: String,
        underlay: Ipv4Addr,
    },
    DelPeer {
        cidr: String,
    },
    Peers,
    Maps,
    Policy {
        #[serde(default)]
        ip: Option<Ipv4Addr>,
    },
    Drops,
    Flows {
        #[serde(default)]
        since: u64,
        #[serde(default)]
        limit: Option<usize>,
    },
    Gc {
        attachments: Vec<GcAttachment>,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GcAttachment {
    pub container_id: String,
    pub ifname: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PeerInfo {
    pub cidr: String,
    pub underlay: Ipv4Addr,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EndpointInfo {
    pub ip: Ipv4Addr,
    pub ifindex: u32,
    pub host_mac: String,
    pub pod_mac: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub container_id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub pod_namespace: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub pod_name: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ServiceInfo {
    pub vip: Ipv4Addr,
    pub port: u16,
    pub proto: u8,
    pub backends: Vec<(Ipv4Addr, u16)>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PolicyEndpointInfo {
    pub ip: Ipv4Addr,
    pub flags: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PolicyAllowInfo {
    pub owner: Ipv4Addr,
    pub peer: Ipv4Addr,
    pub port: u16,
    pub proto: u8,
    pub direction: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MapsInfo {
    pub endpoints: Vec<EndpointInfo>,
    pub services: Vec<ServiceInfo>,
    pub policy_endpoints: Vec<PolicyEndpointInfo>,
    pub policy_allows: Vec<PolicyAllowInfo>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DropInfo {
    pub src: Ipv4Addr,
    pub dst: Ipv4Addr,
    pub sport: u16,
    pub dport: u16,
    pub proto: u8,
    pub reason: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Response {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ip: Option<Ipv4Addr>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prefix: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gateway: Option<Ipv4Addr>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ip6: Option<Ipv6Addr>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prefix6: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gateway6: Option<Ipv6Addr>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mtu: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub host_veth: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pin_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attached: Option<Vec<u32>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pass_count: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub drop_counts: Option<Vec<u64>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub endpoints: Option<Vec<EndpointInfo>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub peers: Option<Vec<PeerInfo>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pod_cidr: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kernel: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ready: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ipam_allocated: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ipam_free: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub maps: Option<MapsInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub policy: Option<Vec<PolicyAllowInfo>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub policy_flags: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub drops: Option<Vec<DropInfo>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flows: Option<crate::flow::FlowsPage>,
}

impl Response {
    pub fn ok() -> Self {
        Self {
            ok: true,
            error: None,
            ip: None,
            prefix: None,
            gateway: None,
            ip6: None,
            prefix6: None,
            gateway6: None,
            mtu: None,
            host_veth: None,
            version: Some(crate::VERSION.to_string()),
            pin_path: None,
            attached: None,
            pass_count: None,
            drop_counts: None,
            endpoints: None,
            peers: None,
            pod_cidr: None,
            kernel: None,
            ready: None,
            ipam_allocated: None,
            ipam_free: None,
            maps: None,
            policy: None,
            policy_flags: None,
            drops: None,
            flows: None,
        }
    }

    pub fn err(msg: impl Into<String>) -> Self {
        let mut resp = Self::ok();
        resp.ok = false;
        resp.error = Some(msg.into());
        resp
    }
}

pub fn drop_reason_name(reason: u32) -> &'static str {
    match reason {
        crate::DROP_PARSE => "parse",
        crate::DROP_UNKNOWN_LOCAL => "unknown_local",
        crate::DROP_REDIRECT => "redirect",
        crate::DROP_TUNNEL => "tunnel",
        crate::DROP_SERVICE => "service",
        crate::DROP_POLICY => "policy",
        crate::DROP_MASQ => "masq",
        crate::DROP_EXT => "ext",
        _ => "other",
    }
}
