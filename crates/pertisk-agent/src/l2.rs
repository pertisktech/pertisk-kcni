use std::collections::{BTreeSet, HashMap, HashSet};
use std::net::IpAddr;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::Result;
use regex::Regex;
use serde_json::{json, Value};
use tokio::sync::mpsc;
use tracing::{info, warn};

use crate::k8s::Client;
use crate::net;
use crate::selector::{object_labels, selector_matches};
use crate::server::SharedState;

const LEASE_NS: &str = "kube-system";
const LEASE_SECS: i32 = 10;

const RENEW_EVERY: Duration = Duration::from_secs(2);
/// Targets come from Service/policy watches (`dirty`); this catches node
/// label and interface changes, which are not watched.
const RECOMPUTE_EVERY: Duration = Duration::from_secs(60);

/// Lease renewal runs every 2s; the targets (which LIST every Service and
/// policy) are only recomputed when `dirty` fires or every 60s.
pub fn spawn(client: Client, state: SharedState, mut dirty: mpsc::Receiver<()>) {
    tokio::spawn(async move {
        let mut loop_state = LoopState::default();
        // While disabled, one successful pass drops this node's VIPs and leases;
        // after that there is nothing to renew.
        let mut released_while_disabled = false;
        let mut last_enabled = None;
        let mut recompute_at = Instant::now();
        loop {
            let enabled = state.lock().await.cfg.l2_announcements;
            let mut recompute = Instant::now() >= recompute_at || last_enabled != Some(enabled);
            while dirty.try_recv().is_ok() {
                recompute = true;
            }
            last_enabled = Some(enabled);
            if enabled || !released_while_disabled {
                match reconcile(&client, &state, &mut loop_state, enabled, recompute).await {
                    Ok(()) => {
                        released_while_disabled = !enabled;
                        if recompute {
                            recompute_at = Instant::now() + RECOMPUTE_EVERY;
                        }
                    }
                    Err(err) => {
                        warn!(error = %err, "L2 announcement reconcile failed");
                        recompute_at = Instant::now();
                    }
                }
            }
            tokio::time::sleep(RENEW_EVERY).await;
        }
    });
}

#[derive(Default)]
struct LoopState {
    targets: Vec<Target>,
    /// Last Lease object written per held lease; renewing PUTs it with the
    /// cached resourceVersion (a conflict means another node took it).
    leases: HashMap<String, Value>,
}

pub async fn shutdown(client: &Client, node_name: &str) -> Result<()> {
    let leases = client
        .get(&format!(
            "/apis/coordination.k8s.io/v1/namespaces/{LEASE_NS}/leases"
        ))
        .await
        .unwrap_or(json!({"items": []}));
    if let Some(items) = leases.get("items").and_then(|v| v.as_array()) {
        for lease in items {
            let name = lease
                .pointer("/metadata/name")
                .and_then(|v| v.as_str())
                .unwrap_or_default();
            if !name.starts_with("kcni-l2-") {
                continue;
            }
            if lease
                .pointer("/spec/holderIdentity")
                .and_then(|v| v.as_str())
                == Some(node_name)
            {
                let _ = client
                    .patch_json(
                        &format!(
                            "/apis/coordination.k8s.io/v1/namespaces/{LEASE_NS}/leases/{name}"
                        ),
                        &json!({"spec": {"holderIdentity": ""}}),
                    )
                    .await;
            }
        }
    }
    Ok(())
}

async fn reconcile(
    client: &Client,
    state: &SharedState,
    loop_state: &mut LoopState,
    enabled: bool,
    recompute: bool,
) -> Result<()> {
    let (local, state_dir) = {
        let guard = state.lock().await;
        (guard.cfg.node_name.clone(), guard.cfg.state_dir.clone())
    };
    if recompute {
        loop_state.targets = if enabled {
            let policies = client
                .get_optional(&pertisk_api::l2_announcement_policies_path())
                .await?
                .unwrap_or(json!({"items": []}));
            let services = client.get("/api/v1/services").await?;
            let node = client.get_node(&local).await?;
            announce_targets(&policies, &services, &object_labels(&node))
        } else {
            Vec::new()
        };
    }
    let previous = load_announced(&state_dir);
    let mut held = BTreeSet::new();
    let mut wanted_leases = HashSet::new();
    for target in &loop_state.targets {
        let lease = pertisk_api::l2_lease_name(&target.namespace, &target.service, target.family);
        wanted_leases.insert(lease.clone());
        if try_hold(client, &lease, &local, &mut loop_state.leases).await? {
            let key = (target.iface.clone(), target.ip);
            if !previous.contains(&key) {
                announce(target)?;
            } else if recompute {
                net::add_vip(&target.iface, target.ip)?;
            }
            held.insert(key);
        }
    }
    loop_state
        .leases
        .retain(|name, _| wanted_leases.contains(name));
    for (iface, ip) in previous.difference(&held) {
        let _ = net::del_vip(iface, *ip);
        info!(iface = %iface, ip = %ip, "withdrew L2 VIP");
    }
    if held != previous {
        save_announced(&state_dir, &held)?;
    }
    if recompute {
        release_stale_leases(client, &wanted_leases, &local).await?;
    }
    Ok(())
}

struct Target {
    namespace: String,
    service: String,
    family: &'static str,
    ip: IpAddr,
    iface: String,
}

fn announce_targets(
    policies: &Value,
    services: &Value,
    node_labels: &std::collections::BTreeMap<String, String>,
) -> Vec<Target> {
    let mut out = Vec::new();
    let Some(policy_items) = policies.get("items").and_then(|v| v.as_array()) else {
        return out;
    };
    let Some(svc_items) = services.get("items").and_then(|v| v.as_array()) else {
        return out;
    };
    let mut seen = HashSet::new();
    for policy in policy_items {
        let node_selector = policy
            .pointer("/spec/nodeSelector")
            .cloned()
            .unwrap_or(json!({}));
        if !selector_matches(&node_selector, node_labels) {
            continue;
        }
        let svc_selector = policy
            .pointer("/spec/serviceSelector")
            .cloned()
            .unwrap_or(json!({}));
        let announce_lb = policy
            .pointer("/spec/loadBalancerIPs")
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        let announce_ext = policy
            .pointer("/spec/externalIPs")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let ifaces = matching_ifaces(policy);
        let Some(iface) = ifaces.first().cloned() else {
            continue;
        };
        for svc in svc_items {
            if !lb_class_ok(svc) {
                continue;
            }
            if !selector_matches(&svc_selector, &object_labels(svc)) {
                continue;
            }
            let ns = svc
                .pointer("/metadata/namespace")
                .and_then(|v| v.as_str())
                .unwrap_or_default();
            let name = svc
                .pointer("/metadata/name")
                .and_then(|v| v.as_str())
                .unwrap_or_default();
            if ns.is_empty() || name.is_empty() {
                continue;
            }
            if announce_lb {
                for ip in ingress_ips(svc) {
                    if seen.insert(ip) {
                        out.push(Target {
                            namespace: ns.to_string(),
                            service: name.to_string(),
                            family: family_of(ip),
                            ip,
                            iface: iface.clone(),
                        });
                    }
                }
            }
            if announce_ext {
                for ip in external_ips(svc) {
                    if seen.insert(ip) {
                        out.push(Target {
                            namespace: ns.to_string(),
                            service: name.to_string(),
                            family: family_of(ip),
                            ip,
                            iface: iface.clone(),
                        });
                    }
                }
            }
        }
    }
    out
}

fn matching_ifaces(policy: &Value) -> Vec<String> {
    let patterns: Vec<String> = policy
        .pointer("/spec/interfaces")
        .and_then(|v| v.as_array())
        .map(|items| {
            items
                .iter()
                .filter_map(|v| v.as_str().map(|s| s.to_string()))
                .collect()
        })
        .unwrap_or_default();
    let compiled: Vec<Regex> = patterns.iter().filter_map(|p| Regex::new(p).ok()).collect();
    let mut out = Vec::new();
    if let Ok(ifaces) = net::masq_ifaces() {
        for (name, _) in ifaces {
            if (compiled.is_empty() || compiled.iter().any(|re| re.is_match(&name)))
                && (net::iface_ipv4(&name).is_ok() || net::iface_ipv6(&name).is_ok())
            {
                out.push(name);
            }
        }
    }
    out.sort();
    out
}

async fn try_hold(
    client: &Client,
    name: &str,
    node: &str,
    cache: &mut HashMap<String, Value>,
) -> Result<bool> {
    let path = format!("/apis/coordination.k8s.io/v1/namespaces/{LEASE_NS}/leases/{name}");
    let now = micro_now();
    if let Some(mut lease) = cache.remove(name) {
        lease["spec"]["renewTime"] = json!(now);
        if let Ok(updated) = client.put_json(&path, &lease).await {
            cache.insert(name.to_string(), updated);
            return Ok(true);
        }
    }
    let held = try_take(client, &path, name, node, &now).await?;
    if let Some(lease) = held {
        cache.insert(name.to_string(), lease);
        return Ok(true);
    }
    Ok(false)
}

/// GET the lease and create, renew or take it over; returns the written
/// object when this node holds it.
async fn try_take(
    client: &Client,
    path: &str,
    name: &str,
    node: &str,
    now: &str,
) -> Result<Option<Value>> {
    match client.get_optional(path).await? {
        None => {
            let body = json!({
                "apiVersion": "coordination.k8s.io/v1",
                "kind": "Lease",
                "metadata": { "name": name, "namespace": LEASE_NS },
                "spec": {
                    "holderIdentity": node,
                    "leaseDurationSeconds": LEASE_SECS,
                    "acquireTime": now,
                    "renewTime": now
                }
            });
            match client
                .post_json(
                    &format!("/apis/coordination.k8s.io/v1/namespaces/{LEASE_NS}/leases"),
                    &body,
                )
                .await
            {
                Ok(created) => Ok(Some(created)),
                Err(_) => Ok(None),
            }
        }
        Some(current) => {
            let holder = current
                .pointer("/spec/holderIdentity")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let expired = lease_expired(&current);
            if holder == node || holder.is_empty() || expired {
                let rv = current
                    .pointer("/metadata/resourceVersion")
                    .cloned()
                    .unwrap_or(json!(""));
                let mut spec = current.get("spec").cloned().unwrap_or(json!({}));
                spec["holderIdentity"] = json!(node);
                spec["leaseDurationSeconds"] = json!(LEASE_SECS);
                spec["renewTime"] = json!(now);
                if holder != node {
                    spec["acquireTime"] = json!(now);
                }
                let body = json!({
                    "apiVersion": "coordination.k8s.io/v1",
                    "kind": "Lease",
                    "metadata": {
                        "name": name,
                        "namespace": LEASE_NS,
                        "resourceVersion": rv
                    },
                    "spec": spec
                });
                match client.put_json(path, &body).await {
                    Ok(updated) => Ok(Some(updated)),
                    Err(_) => Ok(None),
                }
            } else {
                Ok(None)
            }
        }
    }
}

fn lease_expired(lease: &Value) -> bool {
    let duration = lease
        .pointer("/spec/leaseDurationSeconds")
        .and_then(|v| v.as_i64())
        .unwrap_or(LEASE_SECS as i64);
    let renew = lease
        .pointer("/spec/renewTime")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let Some(renew_secs) = parse_rfc3339_secs(renew) else {
        return true;
    };
    now_secs() > renew_secs + duration
}

fn announce(target: &Target) -> Result<()> {
    net::add_vip(&target.iface, target.ip)?;
    let mac = net::iface_mac(&target.iface)?;
    match target.ip {
        IpAddr::V4(ip) => {
            let _ = net::send_garp(&target.iface, mac, ip);
        }
        IpAddr::V6(ip) => {
            let _ = net::send_unsolicited_na(&target.iface, mac, ip);
        }
    }
    info!(iface = %target.iface, ip = %target.ip, service = %target.service, "announcing L2 VIP");
    Ok(())
}

fn announced_path(state_dir: &std::path::Path) -> std::path::PathBuf {
    state_dir.join("l2-announced.json")
}

fn load_announced(state_dir: &std::path::Path) -> BTreeSet<(String, IpAddr)> {
    let path = announced_path(state_dir);
    let Ok(data) = std::fs::read_to_string(&path) else {
        return BTreeSet::new();
    };
    if data.trim().is_empty() {
        return BTreeSet::new();
    }
    serde_json::from_str::<Vec<(String, IpAddr)>>(&data)
        .unwrap_or_default()
        .into_iter()
        .collect()
}

fn save_announced(state_dir: &std::path::Path, held: &BTreeSet<(String, IpAddr)>) -> Result<()> {
    std::fs::create_dir_all(state_dir)?;
    let path = announced_path(state_dir);
    let tmp = path.with_extension("json.tmp");
    let items: Vec<(String, IpAddr)> = held.iter().cloned().collect();
    std::fs::write(&tmp, serde_json::to_vec_pretty(&items)?)?;
    std::fs::rename(&tmp, &path)?;
    Ok(())
}

async fn release_stale_leases(
    client: &Client,
    wanted: &HashSet<String>,
    local: &str,
) -> Result<()> {
    let leases = client
        .get(&format!(
            "/apis/coordination.k8s.io/v1/namespaces/{LEASE_NS}/leases"
        ))
        .await
        .unwrap_or(json!({"items": []}));
    let Some(items) = leases.get("items").and_then(|v| v.as_array()) else {
        return Ok(());
    };
    for lease in items {
        let name = lease
            .pointer("/metadata/name")
            .and_then(|v| v.as_str())
            .unwrap_or_default();
        if !name.starts_with("kcni-l2-") || wanted.contains(name) {
            continue;
        }
        // A node that is excluded by nodeSelector must not delete another
        // node's VIP lease. Only the current holder releases a stale lease.
        let holder = lease
            .pointer("/spec/holderIdentity")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        if holder != local {
            continue;
        }
        let _ = client
            .delete(&format!(
                "/apis/coordination.k8s.io/v1/namespaces/{LEASE_NS}/leases/{name}"
            ))
            .await;
    }
    Ok(())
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

fn external_ips(svc: &Value) -> Vec<IpAddr> {
    svc.pointer("/spec/externalIPs")
        .and_then(|v| v.as_array())
        .map(|items| {
            items
                .iter()
                .filter_map(|v| v.as_str()?.parse().ok())
                .collect()
        })
        .unwrap_or_default()
}

fn family_of(ip: IpAddr) -> &'static str {
    match ip {
        IpAddr::V4(_) => "ipv4",
        IpAddr::V6(_) => "ipv6",
    }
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

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn micro_now() -> String {
    let dur = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let secs = dur.as_secs() as i64;
    let micros = dur.subsec_micros();
    format!("{}Z", format_utc(secs, micros))
}

fn format_utc(secs: i64, micros: u32) -> String {
    let days = secs.div_euclid(86400);
    let tod = secs.rem_euclid(86400);
    let (year, month, day) = civil_from_days(days);
    let hour = tod / 3600;
    let min = (tod % 3600) / 60;
    let sec = tod % 60;
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{min:02}:{sec:02}.{micros:06}")
}

fn civil_from_days(days: i64) -> (i32, u32, u32) {
    let z = days + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = (z - era * 146097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    (y as i32, m as u32, d as u32)
}

fn parse_rfc3339_secs(raw: &str) -> Option<i64> {
    if raw.len() < 19 {
        return None;
    }
    let year: i32 = raw.get(0..4)?.parse().ok()?;
    let month: u32 = raw.get(5..7)?.parse().ok()?;
    let day: u32 = raw.get(8..10)?.parse().ok()?;
    let hour: i64 = raw.get(11..13)?.parse().ok()?;
    let min: i64 = raw.get(14..16)?.parse().ok()?;
    let sec: i64 = raw.get(17..19)?.parse().ok()?;
    let days = days_from_civil(year, month, day);
    Some(days * 86400 + hour * 3600 + min * 60 + sec)
}

fn days_from_civil(year: i32, month: u32, day: u32) -> i64 {
    let mut y = year as i64;
    let m = month as i64;
    y -= if m <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u64;
    let mp = if m > 2 { m - 3 } else { m + 9 };
    let doy = (153 * mp as u64 + 2) / 5 + day as u64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe as i64 - 719468
}
