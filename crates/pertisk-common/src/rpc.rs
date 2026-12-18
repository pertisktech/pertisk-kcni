use serde::{Deserialize, Serialize};
use std::net::Ipv4Addr;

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
}

impl Response {
    pub fn ok() -> Self {
        Self {
            ok: true,
            error: None,
            ip: None,
            prefix: None,
            gateway: None,
            mtu: None,
            host_veth: None,
            version: Some(crate::VERSION.to_string()),
            pin_path: None,
            attached: None,
            pass_count: None,
            drop_counts: None,
            endpoints: None,
            peers: None,
        }
    }

    pub fn err(msg: impl Into<String>) -> Self {
        Self {
            ok: false,
            error: Some(msg.into()),
            ip: None,
            prefix: None,
            gateway: None,
            mtu: None,
            host_veth: None,
            version: Some(crate::VERSION.to_string()),
            pin_path: None,
            attached: None,
            pass_count: None,
            drop_counts: None,
            endpoints: None,
            peers: None,
        }
    }
}
