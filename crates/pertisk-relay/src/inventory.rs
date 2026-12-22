//! Cluster objects the relay needs to name flow endpoints. Refreshed by full
//! LIST on an interval; the snapshot is immutable and swapped atomically.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::net::IpAddr;
use std::sync::{Arc, RwLock};
use std::time::Duration;

use pertisk_common::flow::Identity;
use serde::Serialize;
use serde_json::Value;
use tracing::warn;

use crate::kube::Kube;
use crate::selector::{object_labels, selector_matches};

#[derive(Clone, Debug, Default)]
pub struct PodInfo {
    pub namespace: String,
    pub name: String,
    pub ips: Vec<IpAddr>,
    pub node: String,
    pub phase: String,
    pub host_network: bool,
    pub labels: BTreeMap<String, String>,
    pub workload: String,
    pub workload_kind: String,
    pub ports: Vec<u16>,
}

#[derive(Clone, Debug, Default)]
pub struct NodeInfo {
    pub name: String,
    pub ips: Vec<IpAddr>,
    pub ready: bool,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct ServicePort {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub port: u16,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target_port: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub node_port: Option<u16>,
    pub protocol: String,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct ServiceBackend {
    pub ip: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pod: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub node: Option<String>,
    pub ready: bool,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct ServiceView {
    pub namespace: String,
    pub name: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub cluster_ips: Vec<String>,
    pub external_ips: Vec<String>,
    pub lb_ips: Vec<String>,
    pub ports: Vec<ServicePort>,
    pub backends: Vec<ServiceBackend>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lease_holder: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pool: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub selector: Option<BTreeMap<String, String>>,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct PolicyView {
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub namespace: Option<String>,
    pub name: String,
    pub pod_selector: String,
    pub policy_types: Vec<String>,
    pub ingress_rules: usize,
    pub egress_rules: usize,
    pub selected_pods: usize,
    #[serde(skip)]
    selector: Value,
    #[serde(skip)]
    namespace_selector: Option<Value>,
}

#[derive(Default)]
pub struct Inventory {
    pub pods: Vec<PodInfo>,
    pub nodes: Vec<NodeInfo>,
    pub services: Vec<ServiceView>,
    pub policies: Vec<PolicyView>,
    pub namespaces: Vec<String>,
    pub namespace_labels: HashMap<String, BTreeMap<String, String>>,
    pub cluster: Option<Value>,
    pod_by_ip: HashMap<IpAddr, usize>,
    host_port: HashMap<(IpAddr, u16), usize>,
    svc_by_ip: HashMap<IpAddr, usize>,
    node_by_ip: HashMap<IpAddr, usize>,
}

pub type SharedInventory = Arc<RwLock<Arc<Inventory>>>;

impl Inventory {
    #[allow(clippy::too_many_arguments)]
    pub fn build(
        pods: &Value,
        nodes: &Value,
        services: &Value,
        slices: &Value,
        namespaces: &Value,
        policies: &[(String, Value)],
        pools: &Value,
        leases: &Value,
        cluster: Option<Value>,
    ) -> Self {
        let mut inv = Inventory {
            cluster,
            ..Default::default()
        };
        for item in items(namespaces) {
            let name = str_at(item, "/metadata/name");
            inv.namespace_labels
                .insert(name.clone(), object_labels(item));
            inv.namespaces.push(name);
        }
        inv.namespaces.sort();
        for item in items(nodes) {
            let name = str_at(item, "/metadata/name");
            let ips = item
                .pointer("/status/addresses")
                .and_then(|v| v.as_array())
                .map(|addrs| {
                    addrs
                        .iter()
                        .filter(|a| {
                            a.get("type").and_then(|v| v.as_str()) == Some("InternalIP")
                                || a.get("type").and_then(|v| v.as_str()) == Some("ExternalIP")
                        })
                        .filter_map(|a| a.get("address")?.as_str()?.parse().ok())
                        .collect()
                })
                .unwrap_or_default();
            let ready = item
                .pointer("/status/conditions")
                .and_then(|v| v.as_array())
                .map(|conds| {
                    conds.iter().any(|c| {
                        c.get("type").and_then(|v| v.as_str()) == Some("Ready")
                            && c.get("status").and_then(|v| v.as_str()) == Some("True")
                    })
                })
                .unwrap_or(false);
            inv.nodes.push(NodeInfo { name, ips, ready });
        }
        for item in items(pods) {
            inv.pods.push(pod_info(item));
        }
        let pod_lookup: HashMap<(String, String), usize> = inv
            .pods
            .iter()
            .enumerate()
            .map(|(i, p)| ((p.namespace.clone(), p.name.clone()), i))
            .collect();
        let pool_cidrs = parse_pools(pools);
        let lease_holders: HashMap<String, String> = items(leases)
            .filter_map(|l| {
                let holder = l.pointer("/spec/holderIdentity")?.as_str()?;
                (!holder.is_empty()).then(|| (str_at(l, "/metadata/name"), holder.to_string()))
            })
            .collect();
        let mut slices_by_svc: HashMap<(String, String), Vec<&Value>> = HashMap::new();
        for slice in items(slices) {
            let ns = str_at(slice, "/metadata/namespace");
            if let Some(svc) = slice
                .pointer("/metadata/labels/kubernetes.io~1service-name")
                .and_then(|v| v.as_str())
            {
                slices_by_svc
                    .entry((ns, svc.to_string()))
                    .or_default()
                    .push(slice);
            }
        }
        for item in items(services) {
            let mut svc = service_view(item);
            if let Some(slices) = slices_by_svc.get(&(svc.namespace.clone(), svc.name.clone())) {
                svc.backends = backends(slices, &pod_lookup, &inv.pods);
            }
            svc.pool = svc
                .lb_ips
                .iter()
                .filter_map(|ip| ip.parse::<IpAddr>().ok())
                .find_map(|ip| {
                    pool_cidrs
                        .iter()
                        .find(|(_, cidr)| cidr_contains(cidr, ip))
                        .map(|(name, _)| name.clone())
                });
            for family in ["ipv4", "ipv6"] {
                let lease = pertisk_api::l2_lease_name(&svc.namespace, &svc.name, family);
                if let Some(holder) = lease_holders.get(&lease) {
                    svc.lease_holder = Some(holder.clone());
                    break;
                }
            }
            inv.services.push(svc);
        }
        for (kind, list) in policies {
            for item in items(list) {
                inv.policies.push(policy_view(kind, item));
            }
        }
        inv.index();
        let counts: Vec<usize> = inv
            .policies
            .iter()
            .map(|p| inv.pods.iter().filter(|pod| inv.selects(p, pod)).count())
            .collect();
        for (policy, count) in inv.policies.iter_mut().zip(counts) {
            policy.selected_pods = count;
        }
        inv
    }

    fn index(&mut self) {
        for (i, pod) in self.pods.iter().enumerate() {
            if pod.phase == "Succeeded" || pod.phase == "Failed" {
                continue;
            }
            for ip in &pod.ips {
                if pod.host_network {
                    for port in &pod.ports {
                        self.host_port.insert((*ip, *port), i);
                    }
                } else {
                    self.pod_by_ip.insert(*ip, i);
                }
            }
        }
        for (i, svc) in self.services.iter().enumerate() {
            for ip in svc
                .cluster_ips
                .iter()
                .chain(&svc.external_ips)
                .chain(&svc.lb_ips)
            {
                if let Ok(ip) = ip.parse() {
                    self.svc_by_ip.insert(ip, i);
                }
            }
        }
        for (i, node) in self.nodes.iter().enumerate() {
            for ip in &node.ips {
                self.node_by_ip.insert(*ip, i);
            }
        }
    }

    /// Name an address. `port` lets a hostNetwork Pod (an ingress) be told apart
    /// from its node when it is the destination.
    pub fn identify(&self, ip: IpAddr, port: Option<u16>) -> Identity {
        if let Some(&i) = self.pod_by_ip.get(&ip) {
            return pod_identity(&self.pods[i], ip);
        }
        if let Some(port) = port {
            if let Some(&i) = self.host_port.get(&(ip, port)) {
                return pod_identity(&self.pods[i], ip);
            }
        }
        if let Some(&i) = self.svc_by_ip.get(&ip) {
            return service_identity(&self.services[i], ip);
        }
        if let Some(&i) = self.node_by_ip.get(&ip) {
            return Identity {
                kind: "node".into(),
                ip: ip.to_string(),
                name: Some(self.nodes[i].name.clone()),
                node: Some(self.nodes[i].name.clone()),
                ..Default::default()
            };
        }
        Identity {
            kind: "world".into(),
            ip: ip.to_string(),
            ..Default::default()
        }
    }

    pub fn service_for(&self, ip: IpAddr) -> Option<Identity> {
        self.svc_by_ip
            .get(&ip)
            .map(|&i| service_identity(&self.services[i], ip))
    }

    pub fn pod(&self, namespace: &str, name: &str) -> Option<&PodInfo> {
        self.pods
            .iter()
            .find(|p| p.namespace == namespace && p.name == name)
    }

    /// Policies that select either side for the direction they enforce.
    pub fn candidate_policies(&self, src: &Identity, dst: &Identity) -> Vec<String> {
        let mut out = BTreeSet::new();
        for (side, direction) in [(dst, "Ingress"), (src, "Egress")] {
            if side.kind != "pod" {
                continue;
            }
            let (Some(ns), Some(name)) = (&side.namespace, &side.name) else {
                continue;
            };
            let Some(pod) = self.pod(ns, name) else {
                continue;
            };
            for policy in &self.policies {
                if policy.policy_types.iter().any(|t| t == direction) && self.selects(policy, pod) {
                    let scope = policy
                        .namespace
                        .as_ref()
                        .map(|ns| format!("{ns}/"))
                        .unwrap_or_default();
                    out.insert(format!(
                        "{}{} ({})",
                        scope,
                        policy.name,
                        direction.to_lowercase()
                    ));
                }
            }
        }
        out.into_iter().collect()
    }

    fn selects(&self, policy: &PolicyView, pod: &PodInfo) -> bool {
        if pod.host_network {
            return false;
        }
        match &policy.namespace {
            Some(ns) if *ns != pod.namespace => return false,
            Some(_) => {}
            None => {
                if let Some(ns_sel) = &policy.namespace_selector {
                    let labels = self
                        .namespace_labels
                        .get(&pod.namespace)
                        .cloned()
                        .unwrap_or_default();
                    if !selector_matches(ns_sel, &labels) {
                        return false;
                    }
                }
            }
        }
        selector_matches(&policy.selector, &pod.labels)
    }
}

pub fn pod_identity(pod: &PodInfo, ip: IpAddr) -> Identity {
    Identity {
        kind: "pod".into(),
        ip: ip.to_string(),
        namespace: Some(pod.namespace.clone()),
        name: Some(pod.name.clone()),
        workload: Some(pod.workload.clone()),
        workload_kind: Some(pod.workload_kind.clone()),
        node: (!pod.node.is_empty()).then(|| pod.node.clone()),
    }
}

fn service_identity(svc: &ServiceView, ip: IpAddr) -> Identity {
    Identity {
        kind: "service".into(),
        ip: ip.to_string(),
        namespace: Some(svc.namespace.clone()),
        name: Some(svc.name.clone()),
        ..Default::default()
    }
}

fn items(list: &Value) -> impl Iterator<Item = &Value> {
    list.get("items")
        .and_then(|v| v.as_array())
        .into_iter()
        .flatten()
}

fn str_at(v: &Value, ptr: &str) -> String {
    v.pointer(ptr)
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_string()
}

fn pod_info(item: &Value) -> PodInfo {
    let name = str_at(item, "/metadata/name");
    let labels = object_labels(item);
    let (workload, workload_kind) = workload_of(item, &name, &labels);
    let mut ips: Vec<IpAddr> = item
        .pointer("/status/podIPs")
        .and_then(|v| v.as_array())
        .map(|list| {
            list.iter()
                .filter_map(|p| p.get("ip")?.as_str()?.parse().ok())
                .collect()
        })
        .unwrap_or_default();
    if ips.is_empty() {
        if let Ok(ip) = str_at(item, "/status/podIP").parse() {
            ips.push(ip);
        }
    }
    let ports = item
        .pointer("/spec/containers")
        .and_then(|v| v.as_array())
        .map(|containers| {
            containers
                .iter()
                .flat_map(|c| {
                    c.get("ports")
                        .and_then(|v| v.as_array())
                        .into_iter()
                        .flatten()
                })
                .flat_map(|p| {
                    [p.get("containerPort"), p.get("hostPort")]
                        .into_iter()
                        .flatten()
                        .filter_map(|v| v.as_u64())
                        .map(|v| v as u16)
                })
                .collect()
        })
        .unwrap_or_default();
    PodInfo {
        namespace: str_at(item, "/metadata/namespace"),
        name,
        ips,
        node: str_at(item, "/spec/nodeName"),
        phase: str_at(item, "/status/phase"),
        host_network: item
            .pointer("/spec/hostNetwork")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
        labels,
        workload,
        workload_kind,
        ports,
    }
}

/// Collapse a Pod to its owning workload: ReplicaSet → Deployment via
/// `pod-template-hash`, otherwise the controller owner, otherwise the Pod.
pub fn workload_of(pod: &Value, name: &str, labels: &BTreeMap<String, String>) -> (String, String) {
    let owner = pod
        .pointer("/metadata/ownerReferences")
        .and_then(|v| v.as_array())
        .and_then(|owners| {
            owners
                .iter()
                .find(|o| o.get("controller").and_then(|v| v.as_bool()) == Some(true))
                .or_else(|| owners.first())
        });
    let Some(owner) = owner else {
        return (name.to_string(), "Pod".to_string());
    };
    let kind = str_at(owner, "/kind");
    let owner_name = str_at(owner, "/name");
    if kind == "ReplicaSet" {
        if let Some(hash) = labels.get("pod-template-hash") {
            if let Some(deploy) = owner_name.strip_suffix(&format!("-{hash}")) {
                return (deploy.to_string(), "Deployment".to_string());
            }
        }
    }
    if kind == "Job" {
        if let Some((cron, suffix)) = owner_name.rsplit_once('-') {
            if !suffix.is_empty() && suffix.chars().all(|c| c.is_ascii_digit()) {
                return (cron.to_string(), "CronJob".to_string());
            }
        }
    }
    (owner_name, kind)
}

fn service_view(item: &Value) -> ServiceView {
    let list = |ptr: &str| -> Vec<String> {
        item.pointer(ptr)
            .and_then(|v| v.as_array())
            .map(|v| {
                v.iter()
                    .filter_map(|s| s.as_str().map(|s| s.to_string()))
                    .filter(|s| s != "None")
                    .collect()
            })
            .unwrap_or_default()
    };
    let mut cluster_ips = list("/spec/clusterIPs");
    if cluster_ips.is_empty() {
        let ip = str_at(item, "/spec/clusterIP");
        if !ip.is_empty() && ip != "None" {
            cluster_ips.push(ip);
        }
    }
    let lb_ips = item
        .pointer("/status/loadBalancer/ingress")
        .and_then(|v| v.as_array())
        .map(|v| {
            v.iter()
                .filter_map(|i| i.get("ip")?.as_str().map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_default();
    let ports = item
        .pointer("/spec/ports")
        .and_then(|v| v.as_array())
        .map(|ports| {
            ports
                .iter()
                .map(|p| ServicePort {
                    name: p
                        .get("name")
                        .and_then(|v| v.as_str())
                        .map(|s| s.to_string()),
                    port: p.get("port").and_then(|v| v.as_u64()).unwrap_or(0) as u16,
                    target_port: p.get("targetPort").map(|v| match v {
                        Value::String(s) => s.clone(),
                        other => other.to_string(),
                    }),
                    node_port: p.get("nodePort").and_then(|v| v.as_u64()).map(|v| v as u16),
                    protocol: p
                        .get("protocol")
                        .and_then(|v| v.as_str())
                        .unwrap_or("TCP")
                        .to_string(),
                })
                .collect()
        })
        .unwrap_or_default();
    let selector = item
        .pointer("/spec/selector")
        .and_then(|v| v.as_object())
        .map(|m| {
            m.iter()
                .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string())))
                .collect()
        });
    ServiceView {
        namespace: str_at(item, "/metadata/namespace"),
        name: str_at(item, "/metadata/name"),
        kind: item
            .pointer("/spec/type")
            .and_then(|v| v.as_str())
            .unwrap_or("ClusterIP")
            .to_string(),
        cluster_ips,
        external_ips: list("/spec/externalIPs"),
        lb_ips,
        ports,
        backends: Vec::new(),
        lease_holder: None,
        pool: None,
        selector,
    }
}

fn backends(
    slices: &[&Value],
    pods: &HashMap<(String, String), usize>,
    pod_list: &[PodInfo],
) -> Vec<ServiceBackend> {
    let mut out = Vec::new();
    for slice in slices {
        let port = slice
            .pointer("/ports/0/port")
            .and_then(|v| v.as_u64())
            .map(|v| v as u16);
        for ep in items_at(slice, "/endpoints") {
            let ready = ep
                .pointer("/conditions/ready")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            let pod = ep
                .pointer("/targetRef/name")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());
            let ns = str_at(ep, "/targetRef/namespace");
            let node = ep
                .get("nodeName")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string())
                .or_else(|| {
                    let name = pod.as_ref()?;
                    pods.get(&(ns.clone(), name.clone()))
                        .map(|&i| pod_list[i].node.clone())
                });
            for addr in items_at(ep, "/addresses") {
                if let Some(ip) = addr.as_str() {
                    out.push(ServiceBackend {
                        ip: ip.to_string(),
                        port,
                        pod: pod.clone(),
                        node: node.clone(),
                        ready,
                    });
                }
            }
        }
    }
    out
}

fn items_at<'a>(v: &'a Value, ptr: &str) -> impl Iterator<Item = &'a Value> {
    v.pointer(ptr)
        .and_then(|v| v.as_array())
        .into_iter()
        .flatten()
}

fn policy_view(kind: &str, item: &Value) -> PolicyView {
    let spec = item.get("spec").cloned().unwrap_or(Value::Null);
    let selector = spec
        .get("podSelector")
        .or_else(|| spec.get("endpointSelector"))
        .cloned()
        .unwrap_or_else(|| Value::Object(Default::default()));
    let count = |key: &str| {
        spec.get(key)
            .and_then(|v| v.as_array())
            .map(|v| v.len())
            .unwrap_or(0)
    };
    let ingress_rules = count("ingress") + count("ingressDeny");
    let egress_rules = count("egress") + count("egressDeny");
    let mut policy_types: Vec<String> = spec
        .get("policyTypes")
        .and_then(|v| v.as_array())
        .map(|v| {
            v.iter()
                .filter_map(|s| s.as_str().map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_default();
    if policy_types.is_empty() {
        if kind == "NetworkPolicy" || ingress_rules > 0 {
            policy_types.push("Ingress".into());
        }
        if egress_rules > 0 {
            policy_types.push("Egress".into());
        }
    }
    let namespace = item
        .pointer("/metadata/namespace")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    PolicyView {
        kind: kind.to_string(),
        namespace,
        name: str_at(item, "/metadata/name"),
        pod_selector: selector_text(&selector),
        policy_types,
        ingress_rules,
        egress_rules,
        selected_pods: 0,
        namespace_selector: spec.get("namespaceSelector").cloned(),
        selector,
    }
}

fn selector_text(selector: &Value) -> String {
    let mut parts = Vec::new();
    if let Some(labels) = selector.get("matchLabels").and_then(|v| v.as_object()) {
        for (k, v) in labels {
            parts.push(format!("{k}={}", v.as_str().unwrap_or_default()));
        }
    }
    for expr in items_at(selector, "/matchExpressions") {
        let values: Vec<&str> = items_at(expr, "/values")
            .filter_map(|v| v.as_str())
            .collect();
        parts.push(format!(
            "{} {} ({})",
            str_at(expr, "/key"),
            str_at(expr, "/operator"),
            values.join(",")
        ));
    }
    if parts.is_empty() {
        "(all pods)".to_string()
    } else {
        parts.join(", ")
    }
}

fn parse_pools(pools: &Value) -> Vec<(String, String)> {
    items(pools)
        .flat_map(|p| {
            let name = str_at(p, "/metadata/name");
            items_at(p, "/spec/cidrs")
                .filter_map(|c| c.as_str().map(|s| s.to_string()))
                .map(move |cidr| (name.clone(), cidr))
                .collect::<Vec<_>>()
        })
        .collect()
}

pub fn cidr_contains(cidr: &str, ip: IpAddr) -> bool {
    let Some((net, len)) = cidr.split_once('/') else {
        return cidr.parse::<IpAddr>().ok() == Some(ip);
    };
    let (Ok(net), Ok(len)) = (net.parse::<IpAddr>(), len.parse::<u32>()) else {
        return false;
    };
    match (net, ip) {
        (IpAddr::V4(n), IpAddr::V4(a)) => {
            let mask = if len == 0 {
                0
            } else {
                u32::MAX << (32 - len.min(32))
            };
            u32::from(n) & mask == u32::from(a) & mask
        }
        (IpAddr::V6(n), IpAddr::V6(a)) => {
            let mask = if len == 0 {
                0
            } else {
                u128::MAX << (128 - len.min(128))
            };
            u128::from(n) & mask == u128::from(a) & mask
        }
        _ => false,
    }
}

pub fn spawn(kube: Kube, shared: SharedInventory, every: Duration) {
    tokio::spawn(async move {
        loop {
            match refresh(&kube).await {
                Ok(inv) => *shared.write().unwrap() = Arc::new(inv),
                Err(err) => warn!(error = %format!("{err:#}"), "inventory refresh failed"),
            }
            tokio::time::sleep(every).await;
        }
    });
}

async fn refresh(kube: &Kube) -> anyhow::Result<Inventory> {
    let empty = || serde_json::json!({"items": []});
    let (pods, nodes, services, slices, namespaces) = tokio::try_join!(
        kube.get("/api/v1/pods"),
        kube.get("/api/v1/nodes"),
        kube.get("/api/v1/services"),
        kube.get("/apis/discovery.k8s.io/v1/endpointslices"),
        kube.get("/api/v1/namespaces"),
    )?;
    let optional = |path: String| async move { kube.get_optional(&path).await.ok().flatten() };
    let (np, knp, kcnp, pools, leases, cluster) = tokio::join!(
        optional("/apis/networking.k8s.io/v1/networkpolicies".into()),
        optional(pertisk_api::network_policies_path()),
        optional(pertisk_api::clusterwide_network_policies_path()),
        optional(pertisk_api::load_balancer_pools_path()),
        optional("/apis/coordination.k8s.io/v1/namespaces/kube-system/leases".into()),
        optional(pertisk_api::cluster_path()),
    );
    let policies = vec![
        ("NetworkPolicy".to_string(), np.unwrap_or_else(empty)),
        ("KcniNetworkPolicy".to_string(), knp.unwrap_or_else(empty)),
        (
            "KcniClusterwideNetworkPolicy".to_string(),
            kcnp.unwrap_or_else(empty),
        ),
    ];
    Ok(Inventory::build(
        &pods,
        &nodes,
        &services,
        &slices,
        &namespaces,
        &policies,
        &pools.unwrap_or_else(empty),
        &leases.unwrap_or_else(empty),
        cluster,
    ))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use serde_json::json;

    pub fn fixture() -> Inventory {
        let pods = json!({"items": [
            {"metadata": {"namespace": "shop", "name": "web-7d9f-abcde", "labels": {"app": "web", "pod-template-hash": "7d9f"},
              "ownerReferences": [{"kind": "ReplicaSet", "name": "web-7d9f", "controller": true}]},
             "spec": {"nodeName": "wk-1", "containers": [{"ports": [{"containerPort": 8080}]}]},
             "status": {"phase": "Running", "podIP": "10.244.1.5", "podIPs": [{"ip": "10.244.1.5"}, {"ip": "fd00:10:244:1::5"}]}},
            {"metadata": {"namespace": "shop", "name": "db-0", "labels": {"app": "db"},
              "ownerReferences": [{"kind": "StatefulSet", "name": "db", "controller": true}]},
             "spec": {"nodeName": "wk-2"},
             "status": {"phase": "Running", "podIP": "10.244.2.9"}},
            {"metadata": {"namespace": "ingress", "name": "proxy-abc", "labels": {"app": "proxy"},
              "ownerReferences": [{"kind": "DaemonSet", "name": "proxy", "controller": true}]},
             "spec": {"nodeName": "wk-1", "hostNetwork": true, "containers": [{"ports": [{"containerPort": 443, "hostPort": 443}]}]},
             "status": {"phase": "Running", "podIP": "10.1.1.10"}}
        ]});
        let nodes = json!({"items": [
            {"metadata": {"name": "wk-1"}, "status": {"addresses": [{"type": "InternalIP", "address": "10.1.1.10"}],
              "conditions": [{"type": "Ready", "status": "True"}]}}
        ]});
        let services = json!({"items": [
            {"metadata": {"namespace": "shop", "name": "web"},
             "spec": {"type": "LoadBalancer", "clusterIP": "10.96.0.20", "clusterIPs": ["10.96.0.20"], "selector": {"app": "web"},
                      "ports": [{"port": 80, "targetPort": 8080, "nodePort": 30080, "protocol": "TCP"}]},
             "status": {"loadBalancer": {"ingress": [{"ip": "10.1.1.119"}]}}}
        ]});
        let slices = json!({"items": [
            {"metadata": {"namespace": "shop", "labels": {"kubernetes.io/service-name": "web"}},
             "ports": [{"port": 8080}],
             "endpoints": [{"addresses": ["10.244.1.5"], "conditions": {"ready": true},
                            "targetRef": {"kind": "Pod", "namespace": "shop", "name": "web-7d9f-abcde"}}]}
        ]});
        let namespaces = json!({"items": [{"metadata": {"name": "shop", "labels": {"team": "a"}}}, {"metadata": {"name": "ingress"}}]});
        let policies = vec![(
            "NetworkPolicy".to_string(),
            json!({"items": [{"metadata": {"namespace": "shop", "name": "db-only-web"},
                "spec": {"podSelector": {"matchLabels": {"app": "db"}}, "policyTypes": ["Ingress"],
                         "ingress": [{"from": [{"podSelector": {"matchLabels": {"app": "web"}}}]}]}}]}),
        )];
        let pools =
            json!({"items": [{"metadata": {"name": "lan"}, "spec": {"cidrs": ["10.1.1.119/32"]}}]});
        let leases = json!({"items": [{"metadata": {"name": "kcni-l2-shop-web-ipv4"}, "spec": {"holderIdentity": "wk-1"}}]});
        Inventory::build(
            &pods,
            &nodes,
            &services,
            &slices,
            &namespaces,
            &policies,
            &pools,
            &leases,
            None,
        )
    }

    #[test]
    fn identifies_pods_services_nodes_and_world() {
        let inv = fixture();
        let web = inv.identify("10.244.1.5".parse().unwrap(), None);
        assert_eq!(web.kind, "pod");
        assert_eq!(web.workload.as_deref(), Some("web"));
        assert_eq!(web.workload_kind.as_deref(), Some("Deployment"));
        let web6 = inv.identify("fd00:10:244:1::5".parse().unwrap(), None);
        assert_eq!(web6.name.as_deref(), Some("web-7d9f-abcde"));
        let db = inv.identify("10.244.2.9".parse().unwrap(), None);
        assert_eq!(db.workload.as_deref(), Some("db"));
        assert_eq!(db.workload_kind.as_deref(), Some("StatefulSet"));
        let svc = inv.identify("10.1.1.119".parse().unwrap(), None);
        assert_eq!(
            (svc.kind.as_str(), svc.name.as_deref()),
            ("service", Some("web"))
        );
        assert_eq!(
            inv.identify("10.1.1.10".parse().unwrap(), None).kind,
            "node"
        );
        let ingress = inv.identify("10.1.1.10".parse().unwrap(), Some(443));
        assert_eq!(ingress.workload.as_deref(), Some("proxy"));
        assert_eq!(inv.identify("1.1.1.1".parse().unwrap(), None).kind, "world");
    }

    #[test]
    fn services_carry_backends_pool_and_lease() {
        let inv = fixture();
        let svc = &inv.services[0];
        assert_eq!(svc.backends.len(), 1);
        assert_eq!(svc.backends[0].node.as_deref(), Some("wk-1"));
        assert_eq!(svc.pool.as_deref(), Some("lan"));
        assert_eq!(svc.lease_holder.as_deref(), Some("wk-1"));
        assert_eq!(svc.ports[0].target_port.as_deref(), Some("8080"));
    }

    #[test]
    fn denied_flow_names_the_selecting_policy() {
        let inv = fixture();
        let src = inv.identify("10.1.1.10".parse().unwrap(), None);
        let dst = inv.identify("10.244.2.9".parse().unwrap(), None);
        assert_eq!(
            inv.candidate_policies(&src, &dst),
            vec!["shop/db-only-web (ingress)".to_string()]
        );
        assert_eq!(inv.policies[0].selected_pods, 1);
    }

    #[test]
    fn cronjob_and_bare_pod_workloads() {
        let job = json!({"metadata": {"ownerReferences": [{"kind": "Job", "name": "backup-28900000", "controller": true}]}});
        assert_eq!(
            workload_of(&job, "backup-28900000-x", &BTreeMap::new()),
            ("backup".to_string(), "CronJob".to_string())
        );
        assert_eq!(
            workload_of(&json!({}), "solo", &BTreeMap::new()),
            ("solo".to_string(), "Pod".to_string())
        );
    }

    #[test]
    fn cidr_matching() {
        assert!(cidr_contains("10.1.1.0/24", "10.1.1.9".parse().unwrap()));
        assert!(!cidr_contains("10.1.1.0/24", "10.1.2.9".parse().unwrap()));
        assert!(cidr_contains(
            "2405:9800::/32",
            "2405:9800:b901::1".parse().unwrap()
        ));
    }
}
