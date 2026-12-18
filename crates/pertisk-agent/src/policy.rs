use std::collections::{HashMap, HashSet};
use std::net::{Ipv4Addr, Ipv6Addr};

use anyhow::Result;
use pertisk_common::{
    ipv4_lpm_data, PolicyAllowKey, PolicyAllowKey6, PolicyAllowVal, PolicyCidrVal, PolicyEp,
    PolicyLpmData, PolicyLpmData6, PolicyPortKey, POLICY_CIDR_ALLOW, POLICY_FLAG_EGRESS,
    POLICY_FLAG_INGRESS,
};
use serde_json::Value;

use crate::bpf::PolicyProgram;
use crate::k8s::Client;
use crate::server::SharedState;
use tracing::info;

const PROTO_TCP: u8 = 6;
const PROTO_UDP: u8 = 17;
const MAX_PORT_EXPAND: u32 = 1024;

#[derive(Clone, Debug)]
struct PodInfo {
    namespace: String,
    ip: Option<Ipv4Addr>,
    ip6: Option<Ipv6Addr>,
    labels: HashMap<String, String>,
    named_ports: HashMap<String, Vec<(u8, u16)>>,
}

#[derive(Clone, Copy, Debug)]
struct Cidr {
    addr: u32,
    prefix: u8,
}

#[derive(Clone, Debug)]
struct PortSpec {
    proto: u8,
    port: Option<PortVal>,
}

#[derive(Clone, Debug)]
enum PortVal {
    Number(u16, u16),
    Name(String),
}

pub async fn sync_policy(client: &Client, state: &SharedState) -> Result<()> {
    match sync_policy_inner(client, state).await {
        Ok(()) => Ok(()),
        Err(err) => {
            let guard = state.lock().await;
            guard
                .policy_compile_failures
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            tracing::error!(
                error = %err,
                "NetworkPolicy sync failed; keeping last good maps"
            );
            Err(err)
        }
    }
}

async fn sync_policy_inner(client: &Client, state: &SharedState) -> Result<()> {
    let pods = client.get("/api/v1/pods").await?;
    let namespaces = client.get("/api/v1/namespaces").await?;
    let policies = client
        .get("/apis/networking.k8s.io/v1/networkpolicies")
        .await?;
    let knp = list_or_empty(client, &pertisk_api::network_policies_path()).await?;
    let kcnp = list_or_empty(client, &pertisk_api::clusterwide_network_policies_path()).await?;
    let policies = merge_policies(&policies, &knp, &kcnp);
    let services = client.get("/api/v1/services").await?;
    let local_ips = {
        let guard = state.lock().await;
        guard
            .ipam
            .allocations()
            .map(|alloc| alloc.ip)
            .collect::<HashSet<_>>()
    };
    let program = compile(&pods, &namespaces, &policies, &services, &local_ips);
    let mut guard = state.lock().await;
    if let Some(dp) = guard.dataplane.as_mut() {
        dp.replace_policy(&program)?;
    }
    info!(
        endpoints = program.endpoints.len(),
        ingress = program.ingress_allows.len(),
        egress = program.egress_allows.len(),
        "compiled NetworkPolicy"
    );
    Ok(())
}

async fn list_or_empty(client: &Client, path: &str) -> Result<Value> {
    Ok(client
        .get_optional(path)
        .await?
        .unwrap_or_else(|| serde_json::json!({"items":[]})))
}

pub fn merge_policies(network: &Value, knp: &Value, clusterwide: &Value) -> Value {
    let mut items = network
        .get("items")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    if let Some(list) = knp.get("items").and_then(|v| v.as_array()) {
        for obj in list {
            items.push(crd_to_network_policy(obj, false));
        }
    }
    if let Some(list) = clusterwide.get("items").and_then(|v| v.as_array()) {
        for obj in list {
            items.push(crd_to_network_policy(obj, true));
        }
    }
    serde_json::json!({ "items": items })
}

fn crd_to_network_policy(obj: &Value, clusterwide: bool) -> Value {
    let spec = obj.get("spec").cloned().unwrap_or(Value::Null);
    let mut policy_types = Vec::new();
    if spec.get("ingress").is_some() {
        policy_types.push(Value::String("Ingress".into()));
    }
    if spec.get("egress").is_some() {
        policy_types.push(Value::String("Egress".into()));
    }
    if policy_types.is_empty() {
        policy_types.push(Value::String("Ingress".into()));
    }
    let endpoint_selector = spec
        .get("endpointSelector")
        .cloned()
        .unwrap_or_else(|| serde_json::json!({}));
    serde_json::json!({
        "metadata": obj.get("metadata").cloned().unwrap_or(Value::Null),
        "pertiskClusterwide": clusterwide,
        "spec": {
            "podSelector": endpoint_selector,
            "policyTypes": policy_types,
            "ingress": convert_rules(spec.get("ingress"), true, clusterwide),
            "egress": convert_rules(spec.get("egress"), false, clusterwide),
        }
    })
}

fn convert_rules(rules: Option<&Value>, ingress: bool, clusterwide: bool) -> Value {
    let Some(rules) = rules.and_then(|v| v.as_array()) else {
        return Value::Array(Vec::new());
    };
    let converted: Vec<Value> = rules
        .iter()
        .map(|rule| {
            let peers_key = if ingress {
                "fromEndpoints"
            } else {
                "toEndpoints"
            };
            let cidr_key = if ingress { "fromCIDR" } else { "toCIDR" };
            let dir_key = if ingress { "from" } else { "to" };
            let mut peers = Vec::new();
            if let Some(list) = rule.get(peers_key).and_then(|v| v.as_array()) {
                for sel in list {
                    let mut peer = serde_json::json!({ "podSelector": sel });
                    if clusterwide {
                        peer["namespaceSelector"] = serde_json::json!({});
                    }
                    peers.push(peer);
                }
            }
            if let Some(list) = rule.get(cidr_key).and_then(|v| v.as_array()) {
                for cidr in list {
                    if let Some(cidr) = cidr.as_str() {
                        peers.push(serde_json::json!({ "ipBlock": { "cidr": cidr } }));
                    }
                }
            }
            let mut out = serde_json::Map::new();
            if !peers.is_empty() {
                out.insert(dir_key.into(), Value::Array(peers));
            }
            if let Some(ports) = rule.get("toPorts") {
                out.insert("ports".into(), convert_ports(ports));
            }
            Value::Object(out)
        })
        .collect();
    Value::Array(converted)
}

fn convert_ports(ports: &Value) -> Value {
    let Some(list) = ports.as_array() else {
        return Value::Array(Vec::new());
    };
    Value::Array(
        list.iter()
            .map(|port| {
                let mut out = serde_json::Map::new();
                if let Some(proto) = port.get("protocol") {
                    out.insert("protocol".into(), proto.clone());
                }
                if let Some(p) = port.get("port") {
                    out.insert("port".into(), p.clone());
                }
                if let Some(end) = port.get("endPort") {
                    out.insert("endPort".into(), end.clone());
                }
                Value::Object(out)
            })
            .collect(),
    )
}

pub fn compile(
    pods: &Value,
    namespaces: &Value,
    policies: &Value,
    services: &Value,
    local_ips: &HashSet<Ipv4Addr>,
) -> PolicyProgram {
    let ns_labels = namespace_labels(namespaces);
    let pod_list = parse_pods(pods);
    let policy_list = policies
        .get("items")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let svc_list = services
        .get("items")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();

    let mut program = PolicyProgram::default();
    let mut rule_id = 1u32;

    for owner in &pod_list {
        let Some(owner_ip) = owner.ip else {
            continue;
        };
        if !local_ips.is_empty() && !local_ips.contains(&owner_ip) {
            continue;
        }
        let mut flags = 0u32;
        let mut ingress_selected = false;
        let mut egress_selected = false;
        for policy in &policy_list {
            if !policy_selects(policy, owner, &ns_labels) {
                continue;
            }
            if policy_types(policy).0 {
                ingress_selected = true;
            }
            if policy_types(policy).1 {
                egress_selected = true;
            }
        }
        if ingress_selected {
            flags |= POLICY_FLAG_INGRESS;
        }
        if egress_selected {
            flags |= POLICY_FLAG_EGRESS;
        }
        if flags == 0 {
            continue;
        }
        program
            .endpoints
            .insert(u32::from(owner_ip), PolicyEp { flags });
        if let Some(owner_ip6) = owner.ip6 {
            program
                .endpoints6
                .insert(owner_ip6.octets(), PolicyEp { flags });
        }

        for policy in &policy_list {
            if !policy_selects(policy, owner, &ns_labels) {
                continue;
            }
            let (want_in, want_eg) = policy_types(policy);
            if want_in {
                compile_direction(
                    &mut program,
                    true,
                    owner,
                    owner_ip,
                    policy,
                    &pod_list,
                    &ns_labels,
                    &svc_list,
                    &mut rule_id,
                );
            }
            if want_eg {
                compile_direction(
                    &mut program,
                    false,
                    owner,
                    owner_ip,
                    policy,
                    &pod_list,
                    &ns_labels,
                    &svc_list,
                    &mut rule_id,
                );
            }
        }
        compile_owner6(
            &mut program,
            owner,
            owner_ip,
            &policy_list,
            &pod_list,
            &ns_labels,
            &svc_list,
            &mut rule_id,
            flags,
        );
    }
    program
}

#[allow(clippy::too_many_arguments)]
fn compile_direction(
    program: &mut PolicyProgram,
    ingress: bool,
    owner: &PodInfo,
    owner_ip: Ipv4Addr,
    policy: &Value,
    pods: &[PodInfo],
    ns_labels: &HashMap<String, HashMap<String, String>>,
    services: &[Value],
    rule_id: &mut u32,
) {
    let rules = if ingress {
        policy.pointer("/spec/ingress")
    } else {
        policy.pointer("/spec/egress")
    };
    let Some(rules) = rules.and_then(|v| v.as_array()) else {
        return;
    };
    for rule in rules {
        let ports = parse_ports(rule.get("ports"));
        let peers = if ingress {
            rule.get("from")
        } else {
            rule.get("to")
        };
        let rid = assign_rule_id(program, &ports, owner, ingress, pods, rule_id);
        match peers.and_then(|v| v.as_array()) {
            None => {
                allow_cidr(program, ingress, owner_ip, Cidr { addr: 0, prefix: 0 }, rid);
            }
            Some(list) if list.is_empty() => {
                allow_cidr(program, ingress, owner_ip, Cidr { addr: 0, prefix: 0 }, rid);
            }
            Some(list) => {
                for peer in list {
                    compile_peer(
                        program, ingress, owner, owner_ip, peer, pods, ns_labels, services, &ports,
                        rid,
                    );
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn compile_peer(
    program: &mut PolicyProgram,
    ingress: bool,
    owner: &PodInfo,
    owner_ip: Ipv4Addr,
    peer: &Value,
    pods: &[PodInfo],
    ns_labels: &HashMap<String, HashMap<String, String>>,
    services: &[Value],
    ports: &[PortSpec],
    rid: u32,
) {
    if let Some(block) = peer.get("ipBlock") {
        if let Some(raw) = block.get("cidr").and_then(|v| v.as_str()) {
            if raw.contains(':') {
                compile_ipblock6(program, ingress, owner, raw, block, rid);
                return;
            }
        }
        if let Some(cidr) = block
            .get("cidr")
            .and_then(|v| v.as_str())
            .and_then(parse_cidr)
        {
            let excepts: Vec<Cidr> = block
                .get("except")
                .and_then(|v| v.as_array())
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|v| v.as_str().and_then(parse_cidr))
                        .collect()
                })
                .unwrap_or_default();
            for allowed in cidrs_minus(cidr, &excepts) {
                if allowed.prefix == 32 {
                    allow_peer_ip(
                        program,
                        ingress,
                        owner,
                        owner_ip,
                        Ipv4Addr::from(allowed.addr),
                        ports,
                        rid,
                        None,
                    );
                } else {
                    allow_cidr(program, ingress, owner_ip, allowed, rid);
                }
            }
        }
        return;
    }

    let empty_peer = peer.get("podSelector").is_none()
        && peer.get("namespaceSelector").is_none()
        && peer.get("ipBlock").is_none();
    for other in pods {
        let Some(ip) = other.ip else {
            continue;
        };
        let ns_ok = if let Some(sel) = peer.get("namespaceSelector") {
            selector_matches(sel, ns_labels.get(&other.namespace))
        } else if empty_peer {
            true
        } else {
            other.namespace == owner.namespace
        };
        if !ns_ok {
            continue;
        }
        if let Some(sel) = peer.get("podSelector") {
            if !selector_matches(sel, Some(&other.labels)) {
                continue;
            }
        }
        allow_peer_ip(
            program,
            ingress,
            owner,
            owner_ip,
            ip,
            ports,
            rid,
            Some(other),
        );
        if let (Some(owner6), Some(peer6)) = (owner.ip6, other.ip6) {
            allow_peer_ip6(
                program,
                ingress,
                owner6,
                peer6,
                ports,
                rid,
                Some(other),
                owner,
            );
        }
        if !ingress {
            allow_service_vips(program, owner_ip, other, services, ports, rid);
        }
    }
}

fn allow_service_vips(
    program: &mut PolicyProgram,
    owner_ip: Ipv4Addr,
    backend: &PodInfo,
    services: &[Value],
    ports: &[PortSpec],
    rid: u32,
) {
    for svc in services {
        let ns = svc
            .pointer("/metadata/namespace")
            .and_then(|v| v.as_str())
            .unwrap_or_default();
        if ns != backend.namespace {
            continue;
        }
        let Some(selector) = svc.pointer("/spec/selector").and_then(|v| v.as_object()) else {
            continue;
        };
        if !selector.iter().all(|(k, v)| {
            v.as_str()
                .map(|want| {
                    backend
                        .labels
                        .get(k)
                        .map(|got| got == want)
                        .unwrap_or(false)
                })
                .unwrap_or(false)
        }) {
            continue;
        }
        let vip = svc
            .pointer("/spec/clusterIP")
            .and_then(|v| v.as_str())
            .and_then(|s| s.parse().ok());
        let Some(vip) = vip else {
            continue;
        };
        if ports.is_empty() {
            insert_allow(program, false, owner_ip, vip, 0, 0, 0);
            continue;
        }
        let Some(svc_ports) = svc.pointer("/spec/ports").and_then(|v| v.as_array()) else {
            continue;
        };
        for spec in ports {
            for svc_port in svc_ports {
                let proto = match svc_port
                    .get("protocol")
                    .and_then(|v| v.as_str())
                    .unwrap_or("TCP")
                {
                    "UDP" => PROTO_UDP,
                    _ => PROTO_TCP,
                };
                if spec.proto != 0 && spec.proto != proto {
                    continue;
                }
                let port = svc_port.get("port").and_then(|v| v.as_u64()).unwrap_or(0) as u16;
                let target = svc_port
                    .get("targetPort")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(port as u64) as u16;
                let target_name = svc_port.get("targetPort").and_then(|v| v.as_str());
                if port_matches_backend(spec, backend, proto, target, target_name) {
                    insert_allow(program, false, owner_ip, vip, port, proto, rid);
                }
            }
        }
    }
}

fn port_matches_backend(
    spec: &PortSpec,
    backend: &PodInfo,
    proto: u8,
    target: u16,
    target_name: Option<&str>,
) -> bool {
    match &spec.port {
        None => spec.proto == 0 || spec.proto == proto,
        Some(PortVal::Number(start, end)) => target >= *start && target <= *end,
        Some(PortVal::Name(name)) => {
            target_name == Some(name.as_str())
                || backend
                    .named_ports
                    .get(name)
                    .map(|ports| ports.iter().any(|(p, n)| *p == proto && *n == target))
                    .unwrap_or(false)
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn allow_peer_ip(
    program: &mut PolicyProgram,
    ingress: bool,
    owner: &PodInfo,
    owner_ip: Ipv4Addr,
    peer_ip: Ipv4Addr,
    ports: &[PortSpec],
    rid: u32,
    dest_pod: Option<&PodInfo>,
) {
    if ports.is_empty() {
        insert_allow(program, ingress, owner_ip, peer_ip, 0, 0, 0);
        return;
    }
    let dest = if ingress { Some(owner) } else { dest_pod };
    for spec in ports {
        for (proto, port) in resolve_ports(spec, dest) {
            insert_allow(program, ingress, owner_ip, peer_ip, port, proto, rid);
        }
    }
}

fn resolve_ports(spec: &PortSpec, dest: Option<&PodInfo>) -> Vec<(u8, u16)> {
    let proto = spec.proto;
    match &spec.port {
        None => vec![(proto, 0)],
        Some(PortVal::Number(start, end)) => {
            let mut out = Vec::new();
            let mut port = *start;
            loop {
                out.push((proto, port));
                if port == *end {
                    break;
                }
                port = port.saturating_add(1);
                if out.len() as u32 >= MAX_PORT_EXPAND {
                    break;
                }
            }
            out
        }
        Some(PortVal::Name(name)) => dest
            .and_then(|pod| pod.named_ports.get(name))
            .map(|ports| {
                ports
                    .iter()
                    .copied()
                    .filter(|(p, _)| proto == 0 || *p == proto)
                    .collect()
            })
            .unwrap_or_default(),
    }
}

fn assign_rule_id(
    program: &mut PolicyProgram,
    ports: &[PortSpec],
    owner: &PodInfo,
    ingress: bool,
    pods: &[PodInfo],
    rule_id: &mut u32,
) -> u32 {
    if ports.is_empty() {
        return 0;
    }
    let id = *rule_id;
    *rule_id = rule_id.saturating_add(1);
    let dests: Vec<&PodInfo> = if ingress {
        vec![owner]
    } else {
        pods.iter().collect()
    };
    for spec in ports {
        for dest in &dests {
            for (proto, port) in resolve_ports(spec, Some(dest)) {
                program.ports.insert(port_key(id, port, proto), 1);
            }
        }
        if spec.port.is_none() {
            program.ports.insert(port_key(id, 0, spec.proto), 1);
        }
    }
    id
}

fn allow_cidr(
    program: &mut PolicyProgram,
    ingress: bool,
    owner_ip: Ipv4Addr,
    cidr: Cidr,
    rule_id: u32,
) {
    let key = (
        PolicyLpmData {
            owner: ipv4_lpm_data(u32::from(owner_ip)),
            addr: ipv4_lpm_data(cidr.addr),
        },
        32 + u32::from(cidr.prefix),
    );
    let val = PolicyCidrVal {
        rule_id,
        action: POLICY_CIDR_ALLOW,
        pad: [0; 3],
    };
    if ingress {
        program.ingress_cidrs.insert(key, val);
    } else {
        program.egress_cidrs.insert(key, val);
    }
}

fn insert_allow(
    program: &mut PolicyProgram,
    ingress: bool,
    owner: Ipv4Addr,
    peer: Ipv4Addr,
    port: u16,
    proto: u8,
    rule_id: u32,
) {
    let key = PolicyAllowKey {
        owner: u32::from(owner),
        peer: u32::from(peer),
        port,
        proto,
        pad: 0,
    };
    let val = PolicyAllowVal { rule_id };
    if ingress {
        program.ingress_allows.insert(key, val);
    } else {
        program.egress_allows.insert(key, val);
    }
}

fn port_key(rule_id: u32, port: u16, proto: u8) -> PolicyPortKey {
    PolicyPortKey {
        rule_id,
        port,
        proto,
        pad: 0,
    }
}

fn parse_ports(value: Option<&Value>) -> Vec<PortSpec> {
    let Some(items) = value.and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    items
        .iter()
        .map(|item| {
            let proto = match item
                .get("protocol")
                .and_then(|v| v.as_str())
                .unwrap_or("TCP")
            {
                "UDP" => PROTO_UDP,
                "SCTP" => 132,
                _ => PROTO_TCP,
            };
            let end = item.get("endPort").and_then(|v| v.as_u64()).unwrap_or(0) as u16;
            let port = if let Some(n) = item.get("port").and_then(|v| v.as_u64()) {
                let start = n as u16;
                Some(PortVal::Number(
                    start,
                    if end >= start { end } else { start },
                ))
            } else {
                item.get("port")
                    .and_then(|v| v.as_str())
                    .map(|name| PortVal::Name(name.to_string()))
            };
            PortSpec { proto, port }
        })
        .collect()
}

fn policy_selects(
    policy: &Value,
    pod: &PodInfo,
    _ns_labels: &HashMap<String, HashMap<String, String>>,
) -> bool {
    let clusterwide = policy
        .get("pertiskClusterwide")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let ns = policy
        .pointer("/metadata/namespace")
        .and_then(|v| v.as_str())
        .unwrap_or_default();
    if !clusterwide && ns != pod.namespace {
        return false;
    }
    match policy.pointer("/spec/podSelector") {
        Some(sel) => selector_matches(sel, Some(&pod.labels)),
        None => true,
    }
}

fn policy_types(policy: &Value) -> (bool, bool) {
    let types = policy
        .pointer("/spec/policyTypes")
        .and_then(|v| v.as_array());
    if let Some(types) = types {
        let ingress = types.iter().any(|v| v.as_str() == Some("Ingress"));
        let egress = types.iter().any(|v| v.as_str() == Some("Egress"));
        return (ingress, egress);
    }
    let has_egress = policy
        .pointer("/spec/egress")
        .and_then(|v| v.as_array())
        .map(|v| !v.is_empty())
        .unwrap_or(false);
    (true, has_egress)
}

fn selector_matches(selector: &Value, labels: Option<&HashMap<String, String>>) -> bool {
    let labels = labels.cloned().unwrap_or_default();
    if let Some(match_labels) = selector.get("matchLabels").and_then(|v| v.as_object()) {
        for (key, value) in match_labels {
            let Some(want) = value.as_str() else {
                return false;
            };
            if labels.get(key).map(|got| got.as_str()) != Some(want) {
                return false;
            }
        }
    }
    if let Some(exprs) = selector.get("matchExpressions").and_then(|v| v.as_array()) {
        for expr in exprs {
            let key = expr.get("key").and_then(|v| v.as_str()).unwrap_or_default();
            let op = expr
                .get("operator")
                .and_then(|v| v.as_str())
                .unwrap_or_default();
            let values: Vec<&str> = expr
                .get("values")
                .and_then(|v| v.as_array())
                .map(|items| items.iter().filter_map(|v| v.as_str()).collect())
                .unwrap_or_default();
            let current = labels.get(key).map(|s| s.as_str());
            let ok = match op {
                "In" => current.map(|v| values.contains(&v)).unwrap_or(false),
                "NotIn" => current.map(|v| !values.contains(&v)).unwrap_or(true),
                "Exists" => current.is_some(),
                "DoesNotExist" => current.is_none(),
                _ => false,
            };
            if !ok {
                return false;
            }
        }
    }
    true
}

fn namespace_labels(value: &Value) -> HashMap<String, HashMap<String, String>> {
    let mut out = HashMap::new();
    if let Some(items) = value.get("items").and_then(|v| v.as_array()) {
        for ns in items {
            let name = ns
                .pointer("/metadata/name")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string();
            if name.is_empty() {
                continue;
            }
            out.insert(name, labels_of(ns));
        }
    }
    out
}

fn parse_pods(value: &Value) -> Vec<PodInfo> {
    value
        .get("items")
        .and_then(|v| v.as_array())
        .map(|items| items.iter().filter_map(parse_pod).collect())
        .unwrap_or_default()
}

fn parse_pod(value: &Value) -> Option<PodInfo> {
    let namespace = value.pointer("/metadata/namespace")?.as_str()?.to_string();
    let (ip, ip6) = parse_pod_ips(value);
    let mut named_ports = HashMap::new();
    if let Some(containers) = value.pointer("/spec/containers").and_then(|v| v.as_array()) {
        for container in containers {
            if let Some(ports) = container.get("ports").and_then(|v| v.as_array()) {
                for port in ports {
                    let Some(name) = port.get("name").and_then(|v| v.as_str()) else {
                        continue;
                    };
                    let number = port
                        .get("containerPort")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(0) as u16;
                    let proto = match port
                        .get("protocol")
                        .and_then(|v| v.as_str())
                        .unwrap_or("TCP")
                    {
                        "UDP" => PROTO_UDP,
                        _ => PROTO_TCP,
                    };
                    named_ports
                        .entry(name.to_string())
                        .or_insert_with(Vec::new)
                        .push((proto, number));
                }
            }
        }
    }
    Some(PodInfo {
        namespace,
        ip,
        ip6,
        labels: labels_of(value),
        named_ports,
    })
}

fn parse_pod_ips(value: &Value) -> (Option<Ipv4Addr>, Option<Ipv6Addr>) {
    let mut ip = None;
    let mut ip6 = None;
    if let Some(raw) = value.pointer("/status/podIP").and_then(|v| v.as_str()) {
        if let Ok(v4) = raw.parse() {
            ip = Some(v4);
        } else if let Ok(v6) = raw.parse() {
            ip6 = Some(v6);
        }
    }
    if let Some(ips) = value.pointer("/status/podIPs").and_then(|v| v.as_array()) {
        for item in ips {
            let Some(raw) = item.get("ip").and_then(|v| v.as_str()) else {
                continue;
            };
            if ip.is_none() {
                ip = raw.parse().ok();
            }
            if ip6.is_none() {
                ip6 = raw.parse().ok();
            }
        }
    }
    (ip, ip6)
}

fn labels_of(value: &Value) -> HashMap<String, String> {
    value
        .pointer("/metadata/labels")
        .and_then(|v| v.as_object())
        .map(|map| {
            map.iter()
                .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string())))
                .collect()
        })
        .unwrap_or_default()
}

#[allow(clippy::too_many_arguments)]
fn compile_owner6(
    program: &mut PolicyProgram,
    owner: &PodInfo,
    _owner_ip: Ipv4Addr,
    policies: &[Value],
    pods: &[PodInfo],
    ns_labels: &HashMap<String, HashMap<String, String>>,
    services: &[Value],
    rule_id: &mut u32,
    flags: u32,
) {
    let Some(owner6) = owner.ip6 else {
        return;
    };
    if flags == 0 {
        return;
    }
    for policy in policies {
        if !policy_selects(policy, owner, ns_labels) {
            continue;
        }
        let (want_in, want_eg) = policy_types(policy);
        if want_in {
            compile_direction6(
                program, true, owner, owner6, policy, pods, ns_labels, services, rule_id,
            );
        }
        if want_eg {
            compile_direction6(
                program, false, owner, owner6, policy, pods, ns_labels, services, rule_id,
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn compile_direction6(
    program: &mut PolicyProgram,
    ingress: bool,
    owner: &PodInfo,
    owner6: Ipv6Addr,
    policy: &Value,
    pods: &[PodInfo],
    ns_labels: &HashMap<String, HashMap<String, String>>,
    services: &[Value],
    rule_id: &mut u32,
) {
    let rules = if ingress {
        policy.pointer("/spec/ingress")
    } else {
        policy.pointer("/spec/egress")
    };
    let Some(rules) = rules.and_then(|v| v.as_array()) else {
        return;
    };
    for rule in rules {
        let ports = parse_ports(rule.get("ports"));
        let peers = if ingress {
            rule.get("from")
        } else {
            rule.get("to")
        };
        let rid = assign_rule_id(program, &ports, owner, ingress, pods, rule_id);
        match peers.and_then(|v| v.as_array()) {
            None => allow_cidr6(program, ingress, owner6, Cidr6 { addr: 0, prefix: 0 }, rid),
            Some(list) if list.is_empty() => {
                allow_cidr6(program, ingress, owner6, Cidr6 { addr: 0, prefix: 0 }, rid)
            }
            Some(list) => {
                for peer in list {
                    compile_peer6(
                        program, ingress, owner, owner6, peer, pods, ns_labels, services, &ports,
                        rid,
                    );
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn compile_peer6(
    program: &mut PolicyProgram,
    ingress: bool,
    owner: &PodInfo,
    owner6: Ipv6Addr,
    peer: &Value,
    pods: &[PodInfo],
    ns_labels: &HashMap<String, HashMap<String, String>>,
    services: &[Value],
    ports: &[PortSpec],
    rid: u32,
) {
    if let Some(block) = peer.get("ipBlock") {
        if let Some(raw) = block.get("cidr").and_then(|v| v.as_str()) {
            compile_ipblock6(program, ingress, owner, raw, block, rid);
        }
        return;
    }
    let empty_peer = peer.get("podSelector").is_none()
        && peer.get("namespaceSelector").is_none()
        && peer.get("ipBlock").is_none();
    for other in pods {
        let Some(ip6) = other.ip6 else {
            continue;
        };
        let ns_ok = if let Some(sel) = peer.get("namespaceSelector") {
            selector_matches(sel, ns_labels.get(&other.namespace))
        } else if empty_peer {
            true
        } else {
            other.namespace == owner.namespace
        };
        if !ns_ok {
            continue;
        }
        if let Some(sel) = peer.get("podSelector") {
            if !selector_matches(sel, Some(&other.labels)) {
                continue;
            }
        }
        allow_peer_ip6(
            program,
            ingress,
            owner6,
            ip6,
            ports,
            rid,
            Some(other),
            owner,
        );
        if !ingress {
            allow_service_vips6(program, owner6, other, services, ports, rid);
        }
    }
}

fn compile_ipblock6(
    program: &mut PolicyProgram,
    ingress: bool,
    owner: &PodInfo,
    raw: &str,
    block: &Value,
    rid: u32,
) {
    let Some(owner6) = owner.ip6 else {
        return;
    };
    let Some(cidr) = parse_cidr6(raw) else {
        return;
    };
    let excepts: Vec<Cidr6> = block
        .get("except")
        .and_then(|v| v.as_array())
        .map(|items| {
            items
                .iter()
                .filter_map(|v| v.as_str().and_then(parse_cidr6))
                .collect()
        })
        .unwrap_or_default();
    for allowed in cidrs_minus6(cidr, &excepts) {
        if allowed.prefix == 128 {
            allow_peer_ip6(
                program,
                ingress,
                owner6,
                Ipv6Addr::from(allowed.addr),
                &[],
                rid,
                None,
                owner,
            );
        } else {
            allow_cidr6(program, ingress, owner6, allowed, rid);
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Cidr6 {
    addr: u128,
    prefix: u8,
}

fn parse_cidr6(raw: &str) -> Option<Cidr6> {
    if !raw.contains(':') {
        return None;
    }
    let (addr, prefix) = raw.split_once('/')?;
    let ip: Ipv6Addr = addr.parse().ok()?;
    let prefix: u8 = prefix.parse().ok()?;
    if prefix > 128 {
        return None;
    }
    let mask = if prefix == 0 {
        0
    } else {
        u128::MAX << (128 - prefix)
    };
    Some(Cidr6 {
        addr: u128::from(ip) & mask,
        prefix,
    })
}

fn cidrs_minus6(base: Cidr6, excepts: &[Cidr6]) -> Vec<Cidr6> {
    let mut current = vec![base];
    for except in excepts {
        let mut next = Vec::new();
        for cidr in current {
            next.extend(subtract_cidr6(cidr, *except));
        }
        current = next;
    }
    current
}

fn subtract_cidr6(base: Cidr6, except: Cidr6) -> Vec<Cidr6> {
    if !cidrs_overlap6(base, except) {
        return vec![base];
    }
    if except.prefix <= base.prefix && cidr_contains6(except, base) {
        return Vec::new();
    }
    if base.prefix >= 128 {
        return Vec::new();
    }
    let bit = 1u128 << (127 - base.prefix);
    let left = Cidr6 {
        addr: base.addr,
        prefix: base.prefix + 1,
    };
    let right = Cidr6 {
        addr: base.addr | bit,
        prefix: base.prefix + 1,
    };
    let mut out = subtract_cidr6(left, except);
    out.extend(subtract_cidr6(right, except));
    out
}

fn cidrs_overlap6(a: Cidr6, b: Cidr6) -> bool {
    cidr_contains6(a, b) || cidr_contains6(b, a)
}

fn cidr_contains6(outer: Cidr6, inner: Cidr6) -> bool {
    if inner.prefix < outer.prefix {
        return false;
    }
    let mask = if outer.prefix == 0 {
        0
    } else {
        u128::MAX << (128 - outer.prefix)
    };
    (inner.addr & mask) == (outer.addr & mask)
}

fn allow_cidr6(
    program: &mut PolicyProgram,
    ingress: bool,
    owner6: Ipv6Addr,
    cidr: Cidr6,
    rule_id: u32,
) {
    let key = (
        PolicyLpmData6 {
            owner: owner6.octets(),
            addr: Ipv6Addr::from(cidr.addr).octets(),
        },
        128 + u32::from(cidr.prefix),
    );
    let val = PolicyCidrVal {
        rule_id,
        action: POLICY_CIDR_ALLOW,
        pad: [0; 3],
    };
    if ingress {
        program.ingress_cidrs6.insert(key, val);
    } else {
        program.egress_cidrs6.insert(key, val);
    }
}

#[allow(clippy::too_many_arguments)]
fn allow_peer_ip6(
    program: &mut PolicyProgram,
    ingress: bool,
    owner6: Ipv6Addr,
    peer6: Ipv6Addr,
    ports: &[PortSpec],
    rid: u32,
    dest_pod: Option<&PodInfo>,
    owner: &PodInfo,
) {
    if ports.is_empty() {
        insert_allow6(program, ingress, owner6, peer6, 0, 0, 0);
        return;
    }
    let dest = if ingress { Some(owner) } else { dest_pod };
    for spec in ports {
        for (proto, port) in resolve_ports(spec, dest) {
            insert_allow6(program, ingress, owner6, peer6, port, proto, rid);
        }
    }
}

fn insert_allow6(
    program: &mut PolicyProgram,
    ingress: bool,
    owner: Ipv6Addr,
    peer: Ipv6Addr,
    port: u16,
    proto: u8,
    rule_id: u32,
) {
    let key = PolicyAllowKey6 {
        owner: owner.octets(),
        peer: peer.octets(),
        port,
        proto,
        pad: 0,
    };
    let val = PolicyAllowVal { rule_id };
    if ingress {
        program.ingress_allows6.insert(key, val);
    } else {
        program.egress_allows6.insert(key, val);
    }
}

fn allow_service_vips6(
    program: &mut PolicyProgram,
    owner6: Ipv6Addr,
    backend: &PodInfo,
    services: &[Value],
    ports: &[PortSpec],
    rid: u32,
) {
    for svc in services {
        let ns = svc
            .pointer("/metadata/namespace")
            .and_then(|v| v.as_str())
            .unwrap_or_default();
        if ns != backend.namespace {
            continue;
        }
        let Some(selector) = svc.pointer("/spec/selector").and_then(|v| v.as_object()) else {
            continue;
        };
        if !selector.iter().all(|(k, v)| {
            v.as_str()
                .map(|want| {
                    backend
                        .labels
                        .get(k)
                        .map(|got| got == want)
                        .unwrap_or(false)
                })
                .unwrap_or(false)
        }) {
            continue;
        }
        let mut vips = Vec::new();
        if let Some(ips) = svc.pointer("/spec/clusterIPs").and_then(|v| v.as_array()) {
            for ip in ips {
                if let Some(v6) = ip.as_str().and_then(|s| s.parse::<Ipv6Addr>().ok()) {
                    vips.push(v6);
                }
            }
        }
        if vips.is_empty() {
            if let Some(v6) = svc
                .pointer("/spec/clusterIP")
                .and_then(|v| v.as_str())
                .and_then(|s| s.parse::<Ipv6Addr>().ok())
            {
                vips.push(v6);
            }
        }
        for vip in vips {
            if ports.is_empty() {
                insert_allow6(program, false, owner6, vip, 0, 0, 0);
                continue;
            }
            let Some(svc_ports) = svc.pointer("/spec/ports").and_then(|v| v.as_array()) else {
                continue;
            };
            for spec in ports {
                for svc_port in svc_ports {
                    let proto = match svc_port
                        .get("protocol")
                        .and_then(|v| v.as_str())
                        .unwrap_or("TCP")
                    {
                        "UDP" => PROTO_UDP,
                        _ => PROTO_TCP,
                    };
                    if spec.proto != 0 && spec.proto != proto {
                        continue;
                    }
                    let port = svc_port.get("port").and_then(|v| v.as_u64()).unwrap_or(0) as u16;
                    let target = svc_port
                        .get("targetPort")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(port as u64) as u16;
                    let target_name = svc_port.get("targetPort").and_then(|v| v.as_str());
                    if port_matches_backend(spec, backend, proto, target, target_name) {
                        insert_allow6(program, false, owner6, vip, port, proto, rid);
                    }
                }
            }
        }
    }
}

fn parse_cidr(raw: &str) -> Option<Cidr> {
    if raw.contains(':') {
        return None;
    }
    let (addr, prefix) = raw.split_once('/')?;
    let ip: Ipv4Addr = addr.parse().ok()?;
    let prefix: u8 = prefix.parse().ok()?;
    if prefix > 32 {
        return None;
    }
    let mask = if prefix == 0 {
        0
    } else {
        u32::MAX << (32 - prefix)
    };
    Some(Cidr {
        addr: u32::from(ip) & mask,
        prefix,
    })
}

fn cidrs_minus(base: Cidr, excepts: &[Cidr]) -> Vec<Cidr> {
    let mut current = vec![base];
    for except in excepts {
        let mut next = Vec::new();
        for cidr in current {
            next.extend(subtract_cidr(cidr, *except));
        }
        current = next;
    }
    current
}

fn subtract_cidr(base: Cidr, except: Cidr) -> Vec<Cidr> {
    if !cidrs_overlap(base, except) {
        return vec![base];
    }
    if except.prefix <= base.prefix && cidr_contains(except, base) {
        return Vec::new();
    }
    if base.prefix >= 32 {
        return Vec::new();
    }
    let bit = 1u32 << (31 - base.prefix);
    let left = Cidr {
        addr: base.addr,
        prefix: base.prefix + 1,
    };
    let right = Cidr {
        addr: base.addr | bit,
        prefix: base.prefix + 1,
    };
    let mut out = subtract_cidr(left, except);
    out.extend(subtract_cidr(right, except));
    out
}

fn cidrs_overlap(a: Cidr, b: Cidr) -> bool {
    cidr_contains(a, b) || cidr_contains(b, a)
}

fn cidr_contains(outer: Cidr, inner: Cidr) -> bool {
    if inner.prefix < outer.prefix {
        return false;
    }
    let mask = if outer.prefix == 0 {
        0
    } else {
        u32::MAX << (32 - outer.prefix)
    };
    (inner.addr & mask) == (outer.addr & mask)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn local(ips: &[&str]) -> HashSet<Ipv4Addr> {
        ips.iter().map(|ip| ip.parse().unwrap()).collect()
    }

    #[test]
    fn unselected_pods_are_not_enforced() {
        let pods = json!({"items":[
            {"metadata":{"name":"a","namespace":"default","labels":{"app":"a"}},"status":{"podIP":"10.244.0.2"}},
            {"metadata":{"name":"b","namespace":"default","labels":{"app":"b"}},"status":{"podIP":"10.244.0.3"}}
        ]});
        let policies = json!({"items":[{
            "metadata":{"name":"deny-a","namespace":"default"},
            "spec":{"podSelector":{"matchLabels":{"app":"a"}},"policyTypes":["Ingress"]}
        }]});
        let program = compile(
            &pods,
            &json!({"items":[{"metadata":{"name":"default"}}]}),
            &policies,
            &json!({"items":[]}),
            &local(&["10.244.0.2", "10.244.0.3"]),
        );
        assert!(program
            .endpoints
            .contains_key(&u32::from(Ipv4Addr::new(10, 244, 0, 2))));
        assert!(!program
            .endpoints
            .contains_key(&u32::from(Ipv4Addr::new(10, 244, 0, 3))));
        assert!(program.ingress_allows.is_empty());
    }

    #[test]
    fn empty_pod_selector_selects_namespace() {
        let pods = json!({"items":[
            {"metadata":{"name":"a","namespace":"shop","labels":{"app":"a"}},"status":{"podIP":"10.244.0.2"}},
            {"metadata":{"name":"b","namespace":"other","labels":{"app":"b"}},"status":{"podIP":"10.244.0.3"}}
        ]});
        let policies = json!({"items":[{
            "metadata":{"name":"default-deny","namespace":"shop"},
            "spec":{"podSelector":{},"policyTypes":["Ingress"]}
        }]});
        let program = compile(
            &pods,
            &json!({"items":[{"metadata":{"name":"shop"}},{"metadata":{"name":"other"}}]}),
            &policies,
            &json!({"items":[]}),
            &local(&["10.244.0.2", "10.244.0.3"]),
        );
        assert!(program
            .endpoints
            .contains_key(&u32::from(Ipv4Addr::new(10, 244, 0, 2))));
        assert!(!program
            .endpoints
            .contains_key(&u32::from(Ipv4Addr::new(10, 244, 0, 3))));
    }

    #[test]
    fn labeled_peer_and_named_port_are_allowed() {
        let pods = json!({"items":[
            {"metadata":{"name":"web","namespace":"default","labels":{"app":"web"}},
             "spec":{"containers":[{"ports":[{"name":"http","containerPort":8080}]}]},
             "status":{"podIP":"10.244.0.2"}},
            {"metadata":{"name":"client","namespace":"default","labels":{"role":"client"}},
             "status":{"podIP":"10.244.0.3"}}
        ]});
        let policies = json!({"items":[{
            "metadata":{"name":"web","namespace":"default"},
            "spec":{
                "podSelector":{"matchLabels":{"app":"web"}},
                "policyTypes":["Ingress"],
                "ingress":[{
                    "from":[{"podSelector":{"matchLabels":{"role":"client"}}}],
                    "ports":[{"port":"http"}]
                }]
            }
        }]});
        let program = compile(
            &pods,
            &json!({"items":[{"metadata":{"name":"default"}}]}),
            &policies,
            &json!({"items":[]}),
            &local(&["10.244.0.2"]),
        );
        let key = PolicyAllowKey {
            owner: u32::from(Ipv4Addr::new(10, 244, 0, 2)),
            peer: u32::from(Ipv4Addr::new(10, 244, 0, 3)),
            port: 8080,
            proto: PROTO_TCP,
            pad: 0,
        };
        assert!(program.ingress_allows.contains_key(&key));
    }

    #[test]
    fn ipblock_except_splits_cidr() {
        let pods = json!({"items":[
            {"metadata":{"name":"web","namespace":"default","labels":{"app":"web"}},"status":{"podIP":"10.244.0.2"}}
        ]});
        let policies = json!({"items":[{
            "metadata":{"name":"web","namespace":"default"},
            "spec":{
                "podSelector":{"matchLabels":{"app":"web"}},
                "policyTypes":["Ingress"],
                "ingress":[{"from":[{"ipBlock":{"cidr":"10.244.1.0/30","except":["10.244.1.1/32"]}}]}]
            }
        }]});
        let program = compile(
            &pods,
            &json!({"items":[{"metadata":{"name":"default"}}]}),
            &policies,
            &json!({"items":[]}),
            &local(&["10.244.0.2"]),
        );
        let owner = u32::from(Ipv4Addr::new(10, 244, 0, 2));
        let denied = PolicyAllowKey {
            owner,
            peer: u32::from(Ipv4Addr::new(10, 244, 1, 1)),
            port: 0,
            proto: 0,
            pad: 0,
        };
        assert!(!program.ingress_allows.contains_key(&denied));
        assert!(!ip_allowed(&program, owner, Ipv4Addr::new(10, 244, 1, 1)));
        assert!(ip_allowed(&program, owner, Ipv4Addr::new(10, 244, 1, 0)));
        assert!(ip_allowed(&program, owner, Ipv4Addr::new(10, 244, 1, 2)));
        assert!(ip_allowed(&program, owner, Ipv4Addr::new(10, 244, 1, 3)));
    }

    fn ip_allowed(program: &PolicyProgram, owner: u32, peer: Ipv4Addr) -> bool {
        let exact = PolicyAllowKey {
            owner,
            peer: u32::from(peer),
            port: 0,
            proto: 0,
            pad: 0,
        };
        if program.ingress_allows.contains_key(&exact) {
            return true;
        }
        program.ingress_cidrs.keys().any(|(data, prefix)| {
            if data.owner != ipv4_lpm_data(owner) || *prefix < 32 {
                return false;
            }
            let cidr_prefix = prefix - 32;
            pertisk_common::ipv4_in_prefix(u32::from(peer), u32::from_be(data.addr), cidr_prefix)
        })
    }

    #[test]
    fn namespaced_crd_default_deny_and_allow() {
        let pods = json!({"items":[
            {"metadata":{"name":"web","namespace":"shop","labels":{"app":"web"}},"status":{"podIP":"10.244.0.2"}},
            {"metadata":{"name":"frontend","namespace":"shop","labels":{"role":"frontend"}},"status":{"podIP":"10.244.0.3"}},
            {"metadata":{"name":"other","namespace":"shop","labels":{"role":"other"}},"status":{"podIP":"10.244.0.4"}}
        ]});
        let knp = json!({"items":[{
            "metadata":{"name":"web","namespace":"shop"},
            "spec":{
                "endpointSelector":{"matchLabels":{"app":"web"}},
                "ingress":[{"fromEndpoints":[{"matchLabels":{"role":"frontend"}}]}]
            }
        }]});
        let policies = merge_policies(&json!({"items":[]}), &knp, &json!({"items":[]}));
        let program = compile(
            &pods,
            &json!({"items":[{"metadata":{"name":"shop"}}]}),
            &policies,
            &json!({"items":[]}),
            &local(&["10.244.0.2"]),
        );
        let owner = u32::from(Ipv4Addr::new(10, 244, 0, 2));
        assert!(program.endpoints.contains_key(&owner));
        let allow = PolicyAllowKey {
            owner,
            peer: u32::from(Ipv4Addr::new(10, 244, 0, 3)),
            port: 0,
            proto: 0,
            pad: 0,
        };
        let deny = PolicyAllowKey {
            owner,
            peer: u32::from(Ipv4Addr::new(10, 244, 0, 4)),
            port: 0,
            proto: 0,
            pad: 0,
        };
        assert!(program.ingress_allows.contains_key(&allow));
        assert!(!program.ingress_allows.contains_key(&deny));
    }

    #[test]
    fn clusterwide_crd_selects_across_namespaces() {
        let pods = json!({"items":[
            {"metadata":{"name":"web","namespace":"shop","labels":{"app":"web"}},"status":{"podIP":"10.244.0.2"}},
            {"metadata":{"name":"client","namespace":"team","labels":{"role":"ok"}},"status":{"podIP":"10.244.1.2"}}
        ]});
        let kcnp = json!({"items":[{
            "metadata":{"name":"web-deny"},
            "spec":{
                "endpointSelector":{"matchLabels":{"app":"web"}},
                "ingress":[]
            }
        }]});
        let policies = merge_policies(&json!({"items":[]}), &json!({"items":[]}), &kcnp);
        let program = compile(
            &pods,
            &json!({"items":[{"metadata":{"name":"shop"}},{"metadata":{"name":"team"}}]}),
            &policies,
            &json!({"items":[]}),
            &local(&["10.244.0.2"]),
        );
        assert!(program
            .endpoints
            .contains_key(&u32::from(Ipv4Addr::new(10, 244, 0, 2))));
        assert!(program.ingress_allows.is_empty());
    }

    #[test]
    fn networkpolicy_and_crd_allows_union() {
        let pods = json!({"items":[
            {"metadata":{"name":"web","namespace":"shop","labels":{"app":"web"}},"status":{"podIP":"10.244.0.2"}},
            {"metadata":{"name":"frontend","namespace":"shop","labels":{"role":"frontend"}},"status":{"podIP":"10.244.0.3"}},
            {"metadata":{"name":"ops","namespace":"shop","labels":{"role":"ops"}},"status":{"podIP":"10.244.0.4"}}
        ]});
        let network = json!({"items":[{
            "metadata":{"name":"web","namespace":"shop"},
            "spec":{
                "podSelector":{"matchLabels":{"app":"web"}},
                "policyTypes":["Ingress"],
                "ingress":[{"from":[{"podSelector":{"matchLabels":{"role":"frontend"}}}]}]
            }
        }]});
        let knp = json!({"items":[{
            "metadata":{"name":"ops","namespace":"shop"},
            "spec":{
                "endpointSelector":{"matchLabels":{"app":"web"}},
                "ingress":[{"fromEndpoints":[{"matchLabels":{"role":"ops"}}]}]
            }
        }]});
        let policies = merge_policies(&network, &knp, &json!({"items":[]}));
        let program = compile(
            &pods,
            &json!({"items":[{"metadata":{"name":"shop"}}]}),
            &policies,
            &json!({"items":[]}),
            &local(&["10.244.0.2"]),
        );
        let owner = u32::from(Ipv4Addr::new(10, 244, 0, 2));
        for peer in ["10.244.0.3", "10.244.0.4"] {
            let key = PolicyAllowKey {
                owner,
                peer: u32::from(peer.parse::<Ipv4Addr>().unwrap()),
                port: 0,
                proto: 0,
                pad: 0,
            };
            assert!(
                program.ingress_allows.contains_key(&key),
                "missing allow for {peer}"
            );
        }
    }

    #[test]
    fn namespace_selector_matches_peer_namespace() {
        let pods = json!({"items":[
            {"metadata":{"name":"web","namespace":"shop","labels":{"app":"web"}},"status":{"podIP":"10.244.0.2"}},
            {"metadata":{"name":"client","namespace":"team","labels":{"app":"client"}},"status":{"podIP":"10.244.1.2"}}
        ]});
        let namespaces = json!({"items":[
            {"metadata":{"name":"shop","labels":{"name":"shop"}}},
            {"metadata":{"name":"team","labels":{"team":"a"}}}
        ]});
        let policies = json!({"items":[{
            "metadata":{"name":"web","namespace":"shop"},
            "spec":{
                "podSelector":{"matchLabels":{"app":"web"}},
                "policyTypes":["Ingress"],
                "ingress":[{"from":[{"namespaceSelector":{"matchLabels":{"team":"a"}}}]}]
            }
        }]});
        let program = compile(
            &pods,
            &namespaces,
            &policies,
            &json!({"items":[]}),
            &local(&["10.244.0.2"]),
        );
        let key = PolicyAllowKey {
            owner: u32::from(Ipv4Addr::new(10, 244, 0, 2)),
            peer: u32::from(Ipv4Addr::new(10, 244, 1, 2)),
            port: 0,
            proto: 0,
            pad: 0,
        };
        assert!(program.ingress_allows.contains_key(&key));
    }
}
