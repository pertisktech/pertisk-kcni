use std::collections::HashSet;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::time::Duration;

use anyhow::Result;
use serde_json::{json, Value};
use tokio::sync::mpsc;
use tracing::{info, warn};

use crate::k8s::Client;
use crate::selector::{object_labels, selector_matches};
use crate::server::SharedState;

/// Runs when a Service or pool changes (`dirty`), and every 60s to catch an
/// IPAM leader change, which is not watched.
pub fn spawn(client: Client, state: SharedState, mut dirty: mpsc::Receiver<()>) {
    tokio::spawn(async move {
        loop {
            let wait = match reconcile(&client, &state).await {
                Ok(()) => Duration::from_secs(60),
                Err(err) => {
                    warn!(error = %err, "LoadBalancer IPAM reconcile failed");
                    Duration::from_secs(2)
                }
            };
            tokio::select! {
                _ = dirty.recv() => {}
                _ = tokio::time::sleep(wait) => {}
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
            while dirty.try_recv().is_ok() {}
        }
    });
}

async fn reconcile(client: &Client, state: &SharedState) -> Result<()> {
    let local = {
        let guard = state.lock().await;
        guard.cfg.node_name.clone()
    };
    if !is_ipam_leader(client, &local).await? {
        return Ok(());
    }
    let pools = client
        .get_optional(&pertisk_api::load_balancer_pools_path())
        .await?
        .unwrap_or(json!({"items": []}));
    let services = client.get("/api/v1/services").await?;
    let assignments = plan_assignments(&pools, &services);
    for (ns, name, ips) in assignments {
        let path = format!("/api/v1/namespaces/{ns}/services/{name}/status");
        let ingress: Vec<Value> = ips.iter().map(|ip| json!({"ip": ip.to_string()})).collect();
        client
            .patch_json(
                &path,
                &json!({
                    "status": {
                        "loadBalancer": { "ingress": ingress }
                    }
                }),
            )
            .await?;
        info!(namespace = %ns, service = %name, ?ips, "assigned LoadBalancer VIP");
    }
    Ok(())
}

async fn is_ipam_leader(client: &Client, local: &str) -> Result<bool> {
    let nodes = client.list_nodes().await?;
    let mut names: Vec<String> = nodes
        .get("items")
        .and_then(|v| v.as_array())
        .map(|items| {
            items
                .iter()
                .filter_map(|n| n.pointer("/metadata/name")?.as_str().map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    Ok(names.first().map(|n| n.as_str()) == Some(local))
}

pub fn plan_assignments(pools: &Value, services: &Value) -> Vec<(String, String, Vec<IpAddr>)> {
    let parsed = parse_pools(pools);
    let overlapping = overlapping_pool_names(&parsed);
    let mut used = assigned_ips(services);
    let mut out = Vec::new();
    let Some(items) = services.get("items").and_then(|v| v.as_array()) else {
        return out;
    };
    for svc in items {
        if svc.pointer("/spec/type").and_then(|v| v.as_str()) != Some("LoadBalancer") {
            continue;
        }
        if !lb_class_ok(svc) {
            continue;
        }
        let ns = svc
            .pointer("/metadata/namespace")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();
        let name = svc
            .pointer("/metadata/name")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();
        if ns.is_empty() || name.is_empty() {
            continue;
        }
        let existing = ingress_ips(svc);
        if !existing.is_empty() {
            continue;
        }
        if let Some(requested) = requested_ip(svc) {
            if used.contains(&requested) {
                warn!(namespace = %ns, service = %name, ip = %requested, "requested LoadBalancer IP is already used");
                continue;
            }
            used.insert(requested);
            out.push((ns, name, vec![requested]));
            continue;
        }
        let labels = object_labels(svc);
        let (want4, want6) = wanted_families(svc);
        let mut assigned = Vec::new();
        if want4 {
            if let Some(ip) = allocate_family(&parsed, &overlapping, &labels, &used, true) {
                used.insert(ip);
                assigned.push(ip);
            }
        }
        if want6 {
            if let Some(ip) = allocate_family(&parsed, &overlapping, &labels, &used, false) {
                used.insert(ip);
                assigned.push(ip);
            }
        }
        if !assigned.is_empty() {
            out.push((ns, name, assigned));
        }
    }
    out
}

struct Pool {
    name: String,
    cidrs: Vec<String>,
    selector: Value,
    auto_assign: bool,
}

fn parse_pools(pools: &Value) -> Vec<Pool> {
    let mut out = Vec::new();
    let Some(items) = pools.get("items").and_then(|v| v.as_array()) else {
        return out;
    };
    for item in items {
        let name = item
            .pointer("/metadata/name")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string();
        let cidrs: Vec<String> = item
            .pointer("/spec/cidrs")
            .and_then(|v| v.as_array())
            .map(|cidrs| {
                cidrs
                    .iter()
                    .filter_map(|c| c.as_str().map(|s| s.to_string()))
                    .collect()
            })
            .unwrap_or_default();
        let selector = item
            .pointer("/spec/serviceSelector")
            .cloned()
            .unwrap_or(json!({}));
        let auto_assign = item
            .pointer("/spec/autoAssign")
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        if !name.is_empty() && !cidrs.is_empty() {
            out.push(Pool {
                name,
                cidrs,
                selector,
                auto_assign,
            });
        }
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

fn overlapping_pool_names(pools: &[Pool]) -> HashSet<String> {
    let mut bad = HashSet::new();
    for (i, left) in pools.iter().enumerate() {
        for right in pools.iter().skip(i + 1) {
            if pools_overlap(left, right) {
                warn!(left = %left.name, right = %right.name, "rejecting overlapping LoadBalancer pools");
                bad.insert(left.name.clone());
                bad.insert(right.name.clone());
            }
        }
    }
    bad
}

fn pools_overlap(left: &Pool, right: &Pool) -> bool {
    for a in &left.cidrs {
        for b in &right.cidrs {
            if cidr_overlap(a, b) {
                return true;
            }
        }
    }
    false
}

fn cidr_overlap(a: &str, b: &str) -> bool {
    match (parse_cidr(a), parse_cidr(b)) {
        (Some((IpAddr::V4(na), pa)), Some((IpAddr::V4(nb), pb))) => ipv4_overlap(na, pa, nb, pb),
        (Some((IpAddr::V6(na), pa)), Some((IpAddr::V6(nb), pb))) => ipv6_overlap(na, pa, nb, pb),
        _ => false,
    }
}

fn ipv4_overlap(a: Ipv4Addr, pa: u8, b: Ipv4Addr, pb: u8) -> bool {
    let prefix = pa.min(pb);
    let mask = if prefix == 0 {
        0
    } else {
        u32::MAX << (32 - prefix)
    };
    (u32::from(a) & mask) == (u32::from(b) & mask)
}

fn ipv6_overlap(a: Ipv6Addr, pa: u8, b: Ipv6Addr, pb: u8) -> bool {
    let prefix = pa.min(pb);
    let mask = if prefix == 0 {
        0
    } else {
        u128::MAX << (128 - prefix)
    };
    (u128::from(a) & mask) == (u128::from(b) & mask)
}

fn allocate_family(
    pools: &[Pool],
    overlapping: &HashSet<String>,
    labels: &std::collections::BTreeMap<String, String>,
    used: &HashSet<IpAddr>,
    ipv4: bool,
) -> Option<IpAddr> {
    for pool in pools {
        if !pool.auto_assign || overlapping.contains(&pool.name) {
            continue;
        }
        if !selector_matches(&pool.selector, labels) {
            continue;
        }
        for cidr in &pool.cidrs {
            for ip in cidr_hosts(cidr) {
                if ip.is_ipv4() == ipv4 && !used.contains(&ip) {
                    return Some(ip);
                }
            }
        }
    }
    None
}

pub fn cidr_hosts(cidr: &str) -> Vec<IpAddr> {
    let Some((network, prefix)) = parse_cidr(cidr) else {
        return Vec::new();
    };
    match network {
        IpAddr::V4(net) => ipv4_hosts(net, prefix),
        IpAddr::V6(net) => ipv6_hosts(net, prefix),
    }
}

fn ipv4_hosts(network: Ipv4Addr, prefix: u8) -> Vec<IpAddr> {
    if prefix > 32 {
        return Vec::new();
    }
    let host_bits = 32 - prefix;
    let count = if host_bits >= 16 {
        1u32 << 16
    } else {
        1u32 << host_bits
    };
    let start = u32::from(network);
    let mut out = Vec::new();
    for i in 0..count {
        let addr = start.saturating_add(i);
        if prefix <= 30 && (i == 0 || i == count - 1) {
            continue;
        }
        out.push(IpAddr::V4(Ipv4Addr::from(addr)));
        if out.len() >= 4096 {
            break;
        }
    }
    out
}

fn ipv6_hosts(network: Ipv6Addr, prefix: u8) -> Vec<IpAddr> {
    if prefix > 128 {
        return Vec::new();
    }
    let host_bits = 128 - prefix;
    let count = if host_bits >= 12 {
        1u128 << 12
    } else {
        1u128 << host_bits
    };
    let start = u128::from(network);
    let mut out = Vec::new();
    for i in 0..count {
        out.push(IpAddr::V6(Ipv6Addr::from(start.saturating_add(i))));
        if out.len() >= 4096 {
            break;
        }
    }
    out
}

fn parse_cidr(cidr: &str) -> Option<(IpAddr, u8)> {
    let (addr, prefix) = cidr.split_once('/')?;
    Some((addr.parse().ok()?, prefix.parse().ok()?))
}

fn assigned_ips(services: &Value) -> HashSet<IpAddr> {
    let mut used = HashSet::new();
    let Some(items) = services.get("items").and_then(|v| v.as_array()) else {
        return used;
    };
    for svc in items {
        for ip in ingress_ips(svc) {
            used.insert(ip);
        }
        if let Some(ip) = requested_ip(svc) {
            used.insert(ip);
        }
    }
    used
}

fn ingress_ips(svc: &Value) -> Vec<IpAddr> {
    svc.pointer("/status/loadBalancer/ingress")
        .and_then(|v| v.as_array())
        .map(|items| {
            items
                .iter()
                .filter_map(|item| item.get("ip").and_then(|v| v.as_str())?.parse().ok())
                .collect()
        })
        .unwrap_or_default()
}

fn requested_ip(svc: &Value) -> Option<IpAddr> {
    svc.pointer("/spec/loadBalancerIP")
        .and_then(|v| v.as_str())
        .and_then(|s| s.parse().ok())
}

fn lb_class_ok(svc: &Value) -> bool {
    match svc
        .pointer("/spec/loadBalancerClass")
        .and_then(|v| v.as_str())
    {
        None | Some("") => true,
        Some(class) => class == pertisk_api::L2_LOAD_BALANCER_CLASS,
    }
}

fn wanted_families(svc: &Value) -> (bool, bool) {
    if let Some(families) = svc.pointer("/spec/ipFamilies").and_then(|v| v.as_array()) {
        let mut v4 = false;
        let mut v6 = false;
        for family in families {
            match family.as_str() {
                Some("IPv4") => v4 = true,
                Some("IPv6") => v6 = true,
                _ => {}
            }
        }
        if v4 || v6 {
            return (v4, v6);
        }
    }
    let ips = crate_cluster_ips(svc);
    if ips.is_empty() {
        return (true, false);
    }
    (
        ips.iter().any(|ip| ip.is_ipv4()),
        ips.iter().any(|ip| ip.is_ipv6()),
    )
}

fn crate_cluster_ips(svc: &Value) -> Vec<IpAddr> {
    let mut out = Vec::new();
    if let Some(ips) = svc.pointer("/spec/clusterIPs").and_then(|v| v.as_array()) {
        for ip in ips {
            if let Some(parsed) = ip.as_str().and_then(|s| s.parse().ok()) {
                out.push(parsed);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn assigns_lowest_free_ipv4() {
        let pools = json!({
            "items": [{
                "metadata": {"name": "lan"},
                "spec": {"cidrs": ["172.18.0.240/29"], "autoAssign": true}
            }]
        });
        let services = json!({
            "items": [{
                "metadata": {"name": "web", "namespace": "default", "labels": {}},
                "spec": {"type": "LoadBalancer", "clusterIPs": ["10.96.0.10"], "ipFamilies": ["IPv4"]},
                "status": {}
            }]
        });
        let planned = plan_assignments(&pools, &services);
        assert_eq!(planned.len(), 1);
        assert_eq!(
            planned[0].2,
            vec!["172.18.0.241".parse::<IpAddr>().unwrap()]
        );
    }

    #[test]
    fn overlapping_pools_are_rejected() {
        let pools = json!({
            "items": [
                {"metadata": {"name": "a"}, "spec": {"cidrs": ["10.0.0.0/29"]}},
                {"metadata": {"name": "b"}, "spec": {"cidrs": ["10.0.0.4/30"]}}
            ]
        });
        let services = json!({
            "items": [{
                "metadata": {"name": "web", "namespace": "default"},
                "spec": {"type": "LoadBalancer", "ipFamilies": ["IPv4"]}
            }]
        });
        assert!(plan_assignments(&pools, &services).is_empty());
    }

    #[test]
    fn honors_existing_ingress() {
        let pools = json!({
            "items": [{
                "metadata": {"name": "lan"},
                "spec": {"cidrs": ["172.18.0.240/29"]}
            }]
        });
        let services = json!({
            "items": [{
                "metadata": {"name": "web", "namespace": "default"},
                "spec": {"type": "LoadBalancer", "ipFamilies": ["IPv4"]},
                "status": {"loadBalancer": {"ingress": [{"ip": "10.1.1.120"}]}}
            }]
        });
        assert!(plan_assignments(&pools, &services).is_empty());
    }

    #[test]
    fn slash32_pool_is_one_host() {
        assert_eq!(
            cidr_hosts("10.1.1.120/32"),
            vec!["10.1.1.120".parse::<IpAddr>().unwrap()]
        );
    }
}
