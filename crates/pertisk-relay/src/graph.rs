//! Aggregations over the store window: service graph, traffic table, drops.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use pertisk_common::flow::{FlowRecord, Identity};
use serde::Serialize;

use crate::auth::Access;
use crate::inventory::Inventory;
use crate::store::{EdgeSample, Inner};

/// Graph node id for an identity; matches `identityNodeId` in the UI.
pub fn node_id(id: &Identity) -> String {
    match id.kind.as_str() {
        "pod" => match (&id.namespace, id.workload.as_ref().or(id.name.as_ref())) {
            (Some(ns), Some(name)) => format!("wl:{ns}/{name}"),
            _ => format!("host:{}", id.ip),
        },
        "service" => match (&id.namespace, &id.name) {
            (Some(ns), Some(name)) => format!("svc:{ns}/{name}"),
            _ => format!("host:{}", id.ip),
        },
        "node" => format!("node:{}", id.name.as_deref().unwrap_or(&id.ip)),
        "world" => "world".into(),
        _ => format!("host:{}", id.ip),
    }
}

/// Samples are named at ingest; an address that was unknown then (a Pod newer
/// than the inventory snapshot) is named again with the current inventory.
fn fresh(id: &Identity, inv: &Inventory, port: Option<u16>) -> Identity {
    match (id.kind.as_str(), id.ip.parse()) {
        ("world", Ok(ip)) => inv.identify(ip, port),
        _ => id.clone(),
    }
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct GraphNode {
    pub id: String,
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub namespace: Option<String>,
    pub name: String,
    pub label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workload_kind: Option<String>,
    pub health: String,
    pub flows_per_s: f64,
    pub bytes_per_s: f64,
    pub drops: u64,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct GraphEdge {
    pub id: String,
    pub source: String,
    pub target: String,
    pub flows: u64,
    pub flows_per_s: f64,
    pub bytes: u64,
    pub bytes_per_s: f64,
    pub packets: u64,
    pub drops: u64,
    pub policy_denies: u64,
    pub rsts: u64,
    pub drop_ratio: f64,
    pub verdict: String,
    pub protocols: Vec<String>,
    pub ports: Vec<u16>,
}

#[derive(Debug, Default, Serialize)]
pub struct Graph {
    pub nodes: Vec<GraphNode>,
    pub edges: Vec<GraphEdge>,
    pub window_s: u64,
    pub generated_ms: u64,
}

fn describe(id: &Identity) -> GraphNode {
    let (kind, name) = match id.kind.as_str() {
        "pod" => (
            "workload",
            id.workload
                .clone()
                .or_else(|| id.name.clone())
                .unwrap_or_else(|| id.ip.clone()),
        ),
        "service" => ("service", id.name.clone().unwrap_or_else(|| id.ip.clone())),
        "node" => ("node", id.name.clone().unwrap_or_else(|| id.ip.clone())),
        "world" => ("world", "world".to_string()),
        _ => ("host", id.ip.clone()),
    };
    let kind = if kind == "workload" && id.namespace.is_none() {
        "host"
    } else {
        kind
    };
    GraphNode {
        id: node_id(id),
        kind: kind.into(),
        namespace: id.namespace.clone(),
        label: name.clone(),
        name,
        workload_kind: id.workload_kind.clone(),
        health: "idle".into(),
        ..Default::default()
    }
}

#[derive(Default)]
struct EdgeAcc {
    flows: u64,
    bytes: u64,
    packets: u64,
    drops: u64,
    policy_denies: u64,
    rsts: u64,
    protocols: BTreeSet<String>,
    ports: BTreeSet<u16>,
}

pub struct Scope<'a> {
    pub access: &'a Access,
    pub namespace: Option<&'a str>,
    pub now_ms: u64,
    pub window_ms: u64,
}

impl Scope<'_> {
    fn cutoff(&self) -> u64 {
        self.now_ms.saturating_sub(self.window_ms)
    }

    fn window_s(&self) -> f64 {
        (self.window_ms as f64 / 1000.0).max(1.0)
    }

    fn admits(&self, ids: &[&Identity]) -> bool {
        self.access
            .sees_any(ids.iter().map(|id| id.namespace.as_deref()))
            && self
                .namespace
                .is_none_or(|ns| ids.iter().any(|id| id.namespace.as_deref() == Some(ns)))
    }
}

pub fn build(inner: &Inner, inv: &Inventory, scope: &Scope) -> Graph {
    let cutoff = scope.cutoff();
    let mut nodes: HashMap<String, GraphNode> = HashMap::new();
    let mut edges: BTreeMap<(String, String), EdgeAcc> = BTreeMap::new();
    let mut hop = |a: &Identity, b: &Identity, f: &dyn Fn(&mut EdgeAcc)| {
        let (ida, idb) = (node_id(a), node_id(b));
        if ida == idb {
            return;
        }
        nodes.entry(ida.clone()).or_insert_with(|| describe(a));
        nodes.entry(idb.clone()).or_insert_with(|| describe(b));
        f(edges.entry((ida, idb)).or_default());
    };
    for s in inner.samples.iter().filter(|s| s.ts_ms >= cutoff) {
        let (src, dst) = (fresh(&s.src, inv, None), fresh(&s.dst, inv, Some(s.dport)));
        let mut ids = vec![&src, &dst];
        ids.extend(s.svc.as_ref());
        if !scope.admits(&ids) {
            continue;
        }
        let add = |e: &mut EdgeAcc| {
            e.flows += s.flows;
            e.bytes += s.tx_bytes + s.rx_bytes;
            e.packets += s.packets;
            e.rsts += s.rsts;
            e.protocols.insert(s.proto.clone());
            e.ports.insert(s.dport);
        };
        match &s.svc {
            Some(svc) if node_id(svc) != node_id(&dst) => {
                hop(&src, svc, &add);
                hop(svc, &dst, &add);
            }
            _ => hop(&src, &dst, &add),
        }
    }
    for f in inner
        .flows
        .iter()
        .filter(|f| f.ts_ms >= cutoff && f.kind == "drop")
    {
        let (Some(src), Some(dst)) = (&f.src_id, &f.dst_id) else {
            continue;
        };
        let target = f.service.as_ref().unwrap_or(dst);
        if !scope.admits(&[src, target]) {
            continue;
        }
        let denied = f.verdict == "policy_denied";
        hop(src, target, &|e: &mut EdgeAcc| {
            e.drops += 1;
            if denied {
                e.policy_denies += 1;
            }
            e.protocols.insert(f.proto.clone());
            e.ports.insert(f.orig_dport.unwrap_or(f.dport));
        });
    }
    if let Some(ns) = scope.namespace {
        for pod in inv
            .pods
            .iter()
            .filter(|p| p.namespace == ns && !p.host_network)
        {
            if let Some(ip) = pod.ips.first() {
                let id = crate::inventory::pod_identity(pod, *ip);
                nodes.entry(node_id(&id)).or_insert_with(|| describe(&id));
            }
        }
    }

    let window_s = scope.window_s();
    let mut inbound: HashMap<&str, (u64, u64, u64)> = HashMap::new();
    let mut out_edges = Vec::with_capacity(edges.len());
    for ((source, target), e) in &edges {
        let total = e.flows + e.drops;
        let edge = GraphEdge {
            id: format!("{source}->{target}"),
            source: source.clone(),
            target: target.clone(),
            flows: e.flows,
            flows_per_s: e.flows as f64 / window_s,
            bytes: e.bytes,
            bytes_per_s: e.bytes as f64 / window_s,
            packets: e.packets,
            drops: e.drops,
            policy_denies: e.policy_denies,
            rsts: e.rsts,
            drop_ratio: if total == 0 {
                0.0
            } else {
                e.drops as f64 / total as f64
            },
            verdict: if e.policy_denies > 0 && e.flows == 0 {
                "denied"
            } else if e.drops > 0 {
                "mixed"
            } else {
                "forwarded"
            }
            .into(),
            protocols: e.protocols.iter().cloned().collect(),
            ports: e.ports.iter().copied().collect(),
        };
        for (id, incoming) in [(source, false), (target, true)] {
            if let Some(node) = nodes.get_mut(id) {
                node.flows_per_s += edge.flows_per_s;
                node.bytes_per_s += edge.bytes_per_s;
                if incoming {
                    node.drops += e.drops;
                    let acc = inbound.entry(target.as_str()).or_default();
                    acc.0 += e.flows;
                    acc.1 += e.drops;
                    acc.2 += e.rsts;
                }
            }
        }
        out_edges.push(edge);
    }
    for node in nodes.values_mut() {
        let (flows, drops, rsts) = inbound.get(node.id.as_str()).copied().unwrap_or_default();
        let ratio = if flows + drops == 0 {
            0.0
        } else {
            drops as f64 / (flows + drops) as f64
        };
        node.health = if ratio >= 0.2 {
            "failing"
        } else if ratio >= 0.01 || (flows > 0 && rsts * 10 > flows) {
            "degraded"
        } else if node.flows_per_s == 0.0 && drops == 0 {
            "idle"
        } else {
            "healthy"
        }
        .into();
    }
    let mut nodes: Vec<GraphNode> = nodes.into_values().collect();
    nodes.sort_by(|a, b| a.id.cmp(&b.id));
    Graph {
        nodes,
        edges: out_edges,
        window_s: scope.window_ms / 1000,
        generated_ms: scope.now_ms,
    }
}

/// Bucket boundaries for a time series over the window (about 60 points).
pub fn buckets(scope: &Scope) -> (u64, u64, usize) {
    let step = (scope.window_ms / 60).max(5_000);
    let n = scope.window_ms.div_ceil(step) as usize;
    let start = scope.now_ms.saturating_sub(step * n as u64);
    (start, step, n)
}

fn slot(start: u64, step: u64, n: usize, ts: u64) -> Option<usize> {
    (ts >= start).then(|| (((ts - start) / step) as usize).min(n - 1))
}

#[derive(Debug, Default, Serialize, Clone, Copy)]
pub struct SeriesPoint {
    pub ts_ms: u64,
    pub flows: u64,
    pub drops: u64,
    pub bytes: u64,
}

pub fn series(inner: &Inner, scope: &Scope) -> Vec<SeriesPoint> {
    let (start, step, n) = buckets(scope);
    let mut out: Vec<SeriesPoint> = (0..n)
        .map(|i| SeriesPoint {
            ts_ms: start + step * i as u64,
            ..Default::default()
        })
        .collect();
    for s in &inner.samples {
        if !scope.admits(&sample_ids(s)) {
            continue;
        }
        if let Some(i) = slot(start, step, n, s.ts_ms) {
            out[i].flows += s.flows;
            out[i].bytes += s.tx_bytes + s.rx_bytes;
        }
    }
    for f in inner.flows.iter().filter(|f| f.kind == "drop") {
        if !admits_flow(scope, f) {
            continue;
        }
        if let Some(i) = slot(start, step, n, f.ts_ms) {
            out[i].drops += 1;
        }
    }
    out
}

fn sample_ids(s: &EdgeSample) -> Vec<&Identity> {
    let mut ids = vec![&s.src, &s.dst];
    ids.extend(s.svc.as_ref());
    ids
}

pub fn admits_flow(scope: &Scope, f: &FlowRecord) -> bool {
    let ids: Vec<&Identity> = [f.src_id.as_ref(), f.dst_id.as_ref(), f.service.as_ref()]
        .into_iter()
        .flatten()
        .collect();
    scope.admits(&ids)
}

#[derive(Debug, Default, Serialize)]
pub struct TrafficRow {
    pub key: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub namespace: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub workload: Option<String>,
    pub tx_bytes: u64,
    pub rx_bytes: u64,
    pub flows: u64,
    pub drops: u64,
    pub peers: usize,
}

#[derive(Debug, Default, Serialize)]
pub struct TrafficPoint {
    pub ts_ms: u64,
    pub bytes: u64,
    pub flows: u64,
}

#[derive(Debug, Default, Serialize)]
pub struct Traffic {
    pub rows: Vec<TrafficRow>,
    pub series: Vec<TrafficPoint>,
}

pub fn traffic(inner: &Inner, inv: &Inventory, scope: &Scope, by_workload: bool) -> Traffic {
    let cutoff = scope.cutoff();
    let key = |id: &Identity| -> Option<(String, String, Option<String>)> {
        let ns = id.namespace.clone()?;
        if !scope.access.sees(Some(&ns)) || scope.namespace.is_some_and(|f| f != ns) {
            return None;
        }
        if by_workload {
            let wl = id.workload.clone().or_else(|| id.name.clone())?;
            Some((format!("{ns}/{wl}"), ns, Some(wl)))
        } else {
            Some((ns.clone(), ns, None))
        }
    };
    let mut rows: BTreeMap<String, (TrafficRow, HashSet<String>)> = BTreeMap::new();
    let mut touch = |id: &Identity, peer: &Identity, f: &dyn Fn(&mut TrafficRow)| {
        if let Some((k, ns, wl)) = key(id) {
            let entry = rows.entry(k.clone()).or_insert_with(|| {
                (
                    TrafficRow {
                        key: k,
                        namespace: Some(ns),
                        workload: wl,
                        ..Default::default()
                    },
                    HashSet::new(),
                )
            });
            f(&mut entry.0);
            entry.1.insert(node_id(peer));
        }
    };
    for s in inner.samples.iter().filter(|s| s.ts_ms >= cutoff) {
        let (src, dst) = (fresh(&s.src, inv, None), fresh(&s.dst, inv, Some(s.dport)));
        touch(&src, &dst, &|r| {
            r.tx_bytes += s.tx_bytes;
            r.rx_bytes += s.rx_bytes;
            r.flows += s.flows;
        });
        touch(&dst, &src, &|r| {
            r.tx_bytes += s.rx_bytes;
            r.rx_bytes += s.tx_bytes;
            r.flows += s.flows;
        });
    }
    for f in inner
        .flows
        .iter()
        .filter(|f| f.ts_ms >= cutoff && f.kind == "drop")
    {
        if let (Some(src), Some(dst)) = (&f.src_id, &f.dst_id) {
            touch(src, dst, &|r| r.drops += 1);
            touch(dst, src, &|r| r.drops += 1);
        }
    }
    let mut rows: Vec<TrafficRow> = rows
        .into_values()
        .map(|(mut row, peers)| {
            row.peers = peers.len();
            row
        })
        .collect();
    rows.sort_by_key(|r| std::cmp::Reverse(r.tx_bytes + r.rx_bytes));
    let series = series(inner, scope)
        .into_iter()
        .map(|p| TrafficPoint {
            ts_ms: p.ts_ms,
            bytes: p.bytes,
            flows: p.flows,
        })
        .collect();
    Traffic { rows, series }
}

#[derive(Debug, Default, Serialize)]
pub struct Count {
    #[serde(flatten)]
    pub key: BTreeMap<&'static str, String>,
    pub count: u64,
}

#[derive(Debug, Default, Serialize)]
pub struct DropPoint {
    pub ts_ms: u64,
    pub drops: u64,
    pub policy_denies: u64,
}

#[derive(Debug, Default, Serialize)]
pub struct Drops {
    pub by_reason: Vec<Count>,
    pub by_node: Vec<Count>,
    pub by_policy: Vec<Count>,
    pub series: Vec<DropPoint>,
    pub recent: Vec<FlowRecord>,
}

pub fn drops(inner: &Inner, scope: &Scope) -> Drops {
    let cutoff = scope.cutoff();
    let (start, step, n) = buckets(scope);
    let mut series: Vec<DropPoint> = (0..n)
        .map(|i| DropPoint {
            ts_ms: start + step * i as u64,
            ..Default::default()
        })
        .collect();
    let mut by_reason: BTreeMap<String, u64> = BTreeMap::new();
    let mut by_node: BTreeMap<String, u64> = BTreeMap::new();
    let mut by_policy: BTreeMap<String, u64> = BTreeMap::new();
    let mut recent = Vec::new();
    for f in inner
        .flows
        .iter()
        .filter(|f| f.ts_ms >= cutoff && f.kind == "drop" && admits_flow(scope, f))
    {
        *by_reason
            .entry(f.reason.clone().unwrap_or_else(|| "unknown".into()))
            .or_default() += 1;
        for node in &f.nodes {
            *by_node.entry(node.clone()).or_default() += 1;
        }
        for policy in &f.policies {
            *by_policy.entry(policy.clone()).or_default() += 1;
        }
        if let Some(i) = slot(start, step, n, f.ts_ms) {
            series[i].drops += 1;
            if f.verdict == "policy_denied" {
                series[i].policy_denies += 1;
            }
        }
        recent.push(f);
    }
    let counts = |map: BTreeMap<String, u64>, field: &'static str| {
        let mut out: Vec<Count> = map
            .into_iter()
            .map(|(k, count)| Count {
                key: BTreeMap::from([(field, k)]),
                count,
            })
            .collect();
        out.sort_by_key(|c| std::cmp::Reverse(c.count));
        out
    };
    Drops {
        by_reason: counts(by_reason, "reason"),
        by_node: counts(by_node, "node"),
        by_policy: counts(by_policy, "policy"),
        series,
        recent: recent.into_iter().rev().take(200).cloned().collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inventory::tests::fixture;
    use crate::store::Store;
    use pertisk_common::flow::EdgeRecord;

    fn store_with_traffic() -> std::sync::Arc<Store> {
        let store = Store::new(900_000, 1000);
        let inv = fixture();
        let edge = EdgeRecord {
            src: Some("10.244.2.9".parse().unwrap()),
            dst: Some("10.244.1.5".parse().unwrap()),
            dport: 8080,
            proto: "tcp".into(),
            orig_dst: Some("10.96.0.20".parse().unwrap()),
            orig_dport: Some(80),
            flows: 10,
            tx_packets: 20,
            tx_bytes: 2000,
            rx_packets: 20,
            rx_bytes: 8000,
            last_seen_ms: 100_000,
            ..Default::default()
        };
        store.ingest_edges("wk-2", &[edge], &inv, 100_000);
        store
    }

    #[test]
    fn graph_routes_through_service_frontend() {
        let store = store_with_traffic();
        let inv = fixture();
        let access = Access::all();
        let scope = Scope {
            access: &access,
            namespace: None,
            now_ms: 100_000,
            window_ms: 100_000,
        };
        let g = store.with(|inner| build(inner, &inv, &scope));
        let ids: Vec<&str> = g.edges.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(
            ids,
            vec!["svc:shop/web->wl:shop/web", "wl:shop/db->svc:shop/web"]
        );
        assert_eq!(g.edges[0].bytes, 10_000);
        assert_eq!(g.edges[0].ports, vec![80]);
        let web = g.nodes.iter().find(|n| n.id == "wl:shop/web").unwrap();
        assert_eq!(
            (web.kind.as_str(), web.health.as_str()),
            ("workload", "healthy")
        );
        assert_eq!(web.workload_kind.as_deref(), Some("Deployment"));

        let other = Access::namespaces(["ingress".to_string()]);
        let hidden = Scope {
            access: &other,
            ..scope
        };
        assert!(store
            .with(|inner| build(inner, &inv, &hidden))
            .edges
            .is_empty());
    }

    #[test]
    fn traffic_rows_by_workload() {
        let store = store_with_traffic();
        let access = Access::all();
        let scope = Scope {
            access: &access,
            namespace: Some("shop"),
            now_ms: 100_000,
            window_ms: 100_000,
        };
        let t = store.with(|inner| traffic(inner, &fixture(), &scope, true));
        let db = t.rows.iter().find(|r| r.key == "shop/db").unwrap();
        assert_eq!((db.tx_bytes, db.rx_bytes, db.peers), (2000, 8000, 1));
        assert_eq!(t.series.iter().map(|p| p.bytes).sum::<u64>(), 10_000);
    }
}
