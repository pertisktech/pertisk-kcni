//! Typed `kcni.pertisk.tech/v1alpha1` API objects.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const GROUP: &str = "kcni.pertisk.tech";
pub const VERSION: &str = "v1alpha1";
pub const CLUSTER_NAME: &str = "default";
pub const CLUSTER_PLURAL: &str = "kcniclusters";
pub const NODE_PLURAL: &str = "kcninodes";
pub const ENDPOINT_PLURAL: &str = "kcniendpoints";
pub const NETWORK_POLICY_PLURAL: &str = "kcninetworkpolicies";
pub const CLUSTERWIDE_NETWORK_POLICY_PLURAL: &str = "kcniclusterwidenetworkpolicies";
pub const LOAD_BALANCER_POOL_PLURAL: &str = "kcniloadbalancerpools";
pub const L2_ANNOUNCEMENT_POLICY_PLURAL: &str = "kcnil2announcementpolicies";
pub const L2_LOAD_BALANCER_CLASS: &str = "kcni.pertisk.tech/l2";

pub const IDENTITY_UNKNOWN: u32 = 0;
pub const IDENTITY_HOST: u32 = 1;
pub const IDENTITY_WORLD: u32 = 2;
pub const IDENTITY_CLUSTER: u32 = 3;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Family {
    #[serde(default = "default_true")]
    pub enabled: bool,
}

fn default_ipv4() -> Family {
    Family { enabled: true }
}

fn default_ipv6() -> Family {
    Family { enabled: false }
}

fn default_true() -> bool {
    true
}

fn default_mask_v4() -> i32 {
    24
}

fn default_mask_v6() -> i32 {
    64
}

fn default_routing() -> String {
    "Overlay".into()
}

fn default_tunnel() -> String {
    "Geneve".into()
}

fn default_policy() -> String {
    "Default".into()
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct KcniClusterSpec {
    #[serde(rename = "clusterCIDR")]
    pub cluster_cidr: String,
    #[serde(default)]
    #[serde(rename = "clusterCIDRv6")]
    pub cluster_cidrv6: String,
    #[serde(default = "default_ipv4")]
    pub ipv4: Family,
    #[serde(default = "default_ipv6")]
    pub ipv6: Family,
    #[serde(default = "default_mask_v4")]
    #[serde(rename = "nodeCIDRMaskSize")]
    pub node_cidr_mask_size: i32,
    #[serde(default = "default_mask_v6")]
    #[serde(rename = "nodeCIDRMaskSizeIPv6")]
    pub node_cidr_mask_size_ipv6: i32,
    #[serde(default = "default_routing")]
    pub routing_mode: String,
    #[serde(default = "default_tunnel")]
    pub tunnel: String,
    #[serde(default)]
    pub mtu: i32,
    #[serde(default = "default_true")]
    pub kube_proxy_replacement: bool,
    #[serde(default)]
    pub l2_announcements: bool,
    #[serde(default = "default_policy")]
    pub policy_enforcement: String,
    #[serde(default = "default_true")]
    pub masquerade: bool,
}

impl Default for KcniClusterSpec {
    fn default() -> Self {
        Self {
            cluster_cidr: "10.244.0.0/16".into(),
            cluster_cidrv6: String::new(),
            ipv4: Family { enabled: true },
            ipv6: Family { enabled: false },
            node_cidr_mask_size: 24,
            node_cidr_mask_size_ipv6: 64,
            routing_mode: default_routing(),
            tunnel: default_tunnel(),
            mtu: 0,
            kube_proxy_replacement: true,
            l2_announcements: false,
            policy_enforcement: default_policy(),
            masquerade: true,
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Condition {
    #[serde(rename = "type")]
    pub type_: String,
    pub status: String,
    #[serde(default)]
    pub reason: String,
    #[serde(default)]
    pub message: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct KcniClusterStatus {
    #[serde(default)]
    pub observed_generation: i64,
    #[serde(default)]
    pub ready_nodes: i32,
    #[serde(default)]
    pub desired_nodes: i32,
    #[serde(default)]
    pub conditions: Vec<Condition>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct KcniNodeSpec {
    #[serde(default)]
    pub mtu: Option<i32>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct KcniNodeStatus {
    #[serde(default)]
    #[serde(rename = "podCIDR")]
    pub pod_cidr: String,
    #[serde(default)]
    #[serde(rename = "podCIDRs")]
    pub pod_cidrs: Vec<String>,
    #[serde(default)]
    #[serde(rename = "internalIP")]
    pub internal_ip: String,
    #[serde(default)]
    #[serde(rename = "internalIPs")]
    pub internal_ips: Vec<String>,
    #[serde(default)]
    #[serde(rename = "overlayIP")]
    pub overlay_ip: String,
    #[serde(default)]
    pub endpoint_count: i32,
    #[serde(default)]
    pub programs_attached: bool,
    #[serde(default)]
    pub observed_generation: i64,
    #[serde(default)]
    pub conditions: Vec<Condition>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct EndpointPolicy {
    #[serde(default = "policy_disabled")]
    pub ingress: String,
    #[serde(default = "policy_disabled")]
    pub egress: String,
}

fn policy_disabled() -> String {
    "Disabled".into()
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct KcniEndpointStatus {
    #[serde(default)]
    #[serde(rename = "podIP")]
    pub pod_ip: String,
    #[serde(default)]
    #[serde(rename = "podIPs")]
    pub pod_ips: Vec<String>,
    #[serde(default)]
    pub node: String,
    #[serde(default)]
    pub mac: String,
    #[serde(default)]
    pub host_if_name: String,
    #[serde(default)]
    pub identity: u32,
    #[serde(default)]
    pub policy: EndpointPolicy,
    #[serde(default)]
    pub conditions: Vec<Condition>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct ObjectMeta {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub namespace: String,
    #[serde(default)]
    pub generation: i64,
    #[serde(default, rename = "resourceVersion")]
    pub resource_version: String,
    #[serde(default)]
    pub uid: String,
}

#[derive(Clone, Debug, Deserialize)]
pub struct KcniCluster {
    pub metadata: ObjectMeta,
    pub spec: KcniClusterSpec,
}

pub fn cluster_path() -> String {
    format!("/apis/{GROUP}/{VERSION}/{CLUSTER_PLURAL}/{CLUSTER_NAME}")
}

pub fn cluster_status_path() -> String {
    format!("{}/status", cluster_path())
}

pub fn node_path(name: &str) -> String {
    format!("/apis/{GROUP}/{VERSION}/{NODE_PLURAL}/{name}")
}

pub fn node_status_path(name: &str) -> String {
    format!("{}/status", node_path(name))
}

pub fn nodes_path() -> String {
    format!("/apis/{GROUP}/{VERSION}/{NODE_PLURAL}")
}

pub fn endpoint_path(namespace: &str, name: &str) -> String {
    format!("/apis/{GROUP}/{VERSION}/namespaces/{namespace}/{ENDPOINT_PLURAL}/{name}")
}

pub fn endpoint_status_path(namespace: &str, name: &str) -> String {
    format!("{}/status", endpoint_path(namespace, name))
}

pub fn endpoints_path(namespace: &str) -> String {
    format!("/apis/{GROUP}/{VERSION}/namespaces/{namespace}/{ENDPOINT_PLURAL}")
}

pub fn network_policies_path() -> String {
    format!("/apis/{GROUP}/{VERSION}/{NETWORK_POLICY_PLURAL}")
}

pub fn clusterwide_network_policies_path() -> String {
    format!("/apis/{GROUP}/{VERSION}/{CLUSTERWIDE_NETWORK_POLICY_PLURAL}")
}

pub fn load_balancer_pools_path() -> String {
    format!("/apis/{GROUP}/{VERSION}/{LOAD_BALANCER_POOL_PLURAL}")
}

pub fn l2_announcement_policies_path() -> String {
    format!("/apis/{GROUP}/{VERSION}/{L2_ANNOUNCEMENT_POLICY_PLURAL}")
}

pub fn l2_lease_name(namespace: &str, service: &str, family: &str) -> String {
    format!("kcni-l2-{namespace}-{service}-{family}")
}

pub fn validate_cluster_spec(spec: &KcniClusterSpec) -> Result<(), String> {
    if !spec.ipv4.enabled {
        return Err("ipv4.enabled must stay true; IPv6 single-stack is a follow-up".into());
    }
    if spec.ipv6.enabled
        && (spec.cluster_cidrv6.is_empty()
            || !spec.cluster_cidrv6.contains('/')
            || !spec.cluster_cidrv6.contains(':'))
    {
        return Err("clusterCIDRv6 must be an IPv6 CIDR when ipv6.enabled is true".into());
    }
    if spec.cluster_cidr.is_empty() || !spec.cluster_cidr.contains('/') {
        return Err("clusterCIDR must be an IPv4 CIDR".into());
    }
    if spec.routing_mode != "Overlay" {
        return Err("routingMode Native is unavailable until the BGP datapath ships".into());
    }
    if spec.tunnel != "Geneve" {
        return Err("only tunnel Geneve is implemented".into());
    }
    if spec.mtu != 0 && !(1280..=9000).contains(&spec.mtu) {
        return Err("mtu must be 0 or 1280-9000".into());
    }
    if spec.policy_enforcement != "Default" {
        return Err("policyEnforcement must be Default in this release".into());
    }
    Ok(())
}

pub fn condition(type_: &str, status: bool, reason: &str, message: &str) -> Condition {
    Condition {
        type_: type_.into(),
        status: if status { "True" } else { "False" }.into(),
        reason: reason.into(),
        message: message.into(),
    }
}

/// Stable identity from namespace plus sorted labels. IDs 0–3 are reserved.
pub fn identity_hash(namespace: &str, labels: &BTreeMap<String, String>) -> u32 {
    let mut hasher = Sha256::new();
    hasher.update(namespace.as_bytes());
    hasher.update([0]);
    for (key, value) in labels {
        hasher.update(key.as_bytes());
        hasher.update([0]);
        hasher.update(value.as_bytes());
        hasher.update([0xff]);
    }
    let digest = hasher.finalize();
    let mut raw = [0u8; 4];
    raw.copy_from_slice(&digest[..4]);
    let mut id = u32::from_be_bytes(raw);
    if id <= IDENTITY_CLUSTER {
        id = id.saturating_add(IDENTITY_CLUSTER + 1);
    }
    id
}

pub fn is_datapath_ready(status: &KcniNodeStatus) -> bool {
    status
        .conditions
        .iter()
        .any(|c| c.type_ == "DatapathReady" && c.status == "True")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_spec_is_valid() {
        validate_cluster_spec(&KcniClusterSpec::default()).unwrap();
    }

    #[test]
    fn cluster_spec_uses_kubernetes_field_names() {
        let raw = serde_json::json!({
            "clusterCIDR": "10.244.0.0/16",
            "clusterCIDRv6": "",
            "nodeCIDRMaskSize": 24,
            "nodeCIDRMaskSizeIPv6": 64,
            "routingMode": "Overlay",
            "tunnel": "Geneve",
            "kubeProxyReplacement": true,
            "policyEnforcement": "Default",
            "masquerade": true
        });
        let spec: KcniClusterSpec = serde_json::from_value(raw).unwrap();
        assert_eq!(spec.cluster_cidr, "10.244.0.0/16");
        assert_eq!(spec.node_cidr_mask_size, 24);
    }

    #[test]
    fn ipv6_requires_cluster_cidrv6() {
        let spec = KcniClusterSpec {
            ipv6: Family { enabled: true },
            ..KcniClusterSpec::default()
        };
        assert!(validate_cluster_spec(&spec).is_err());
        let spec = KcniClusterSpec {
            ipv6: Family { enabled: true },
            cluster_cidrv6: "fd00:244::/48".into(),
            ..KcniClusterSpec::default()
        };
        validate_cluster_spec(&spec).unwrap();
    }

    #[test]
    fn native_routing_is_rejected() {
        let spec = KcniClusterSpec {
            routing_mode: "Native".into(),
            ..KcniClusterSpec::default()
        };
        assert!(validate_cluster_spec(&spec).is_err());
    }

    #[test]
    fn l2_announcements_can_be_enabled() {
        let spec = KcniClusterSpec {
            l2_announcements: true,
            ..KcniClusterSpec::default()
        };
        validate_cluster_spec(&spec).unwrap();
    }

    #[test]
    fn l2_lease_name_includes_family() {
        assert_eq!(
            l2_lease_name("default", "web", "ipv4"),
            "kcni-l2-default-web-ipv4"
        );
    }

    #[test]
    fn identity_skips_reserved_ids() {
        let labels = BTreeMap::new();
        assert!(identity_hash("default", &labels) > IDENTITY_CLUSTER);
    }
}
