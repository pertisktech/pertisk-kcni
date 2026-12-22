//! Cluster-wide window of enriched flows and per-edge traffic samples.

use std::collections::{HashMap, VecDeque};
use std::net::IpAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use pertisk_common::flow::{EdgeRecord, FlowRecord, Identity};
use serde::Deserialize;
use tokio::sync::broadcast;

use crate::auth::Access;
use crate::graph::node_id;
use crate::inventory::Inventory;

/// Flows reported by both ends of a connection within this window are merged.
const MERGE_MS: u64 = 30_000;

#[derive(Clone, Debug)]
pub struct EdgeSample {
    pub ts_ms: u64,
    pub src: Identity,
    pub dst: Identity,
    pub svc: Option<Identity>,
    pub proto: String,
    pub dport: u16,
    pub flows: u64,
    pub packets: u64,
    pub tx_bytes: u64,
    pub rx_bytes: u64,
    pub rsts: u64,
}

#[derive(Clone, Copy, Default)]
struct Counters {
    flows: u64,
    packets: u64,
    tx_bytes: u64,
    rx_bytes: u64,
    rsts: u64,
}

type MergeKey = (IpAddr, u16, IpAddr, u16, String, String);
type EdgeIdent = (
    String,
    IpAddr,
    IpAddr,
    u16,
    String,
    Option<IpAddr>,
    Option<u16>,
);

#[derive(Default)]
pub struct Inner {
    pub flows: VecDeque<FlowRecord>,
    pub samples: VecDeque<EdgeSample>,
    recent: HashMap<MergeKey, (String, u64)>,
    last_edges: HashMap<EdgeIdent, Counters>,
}

pub struct Store {
    pub window_ms: u64,
    max_flows: usize,
    inner: Mutex<Inner>,
    tx: broadcast::Sender<Arc<FlowRecord>>,
    next_id: AtomicU64,
    pub lost: AtomicU64,
}

impl Store {
    pub fn new(window_ms: u64, max_flows: usize) -> Arc<Self> {
        let (tx, _) = broadcast::channel(4096);
        Arc::new(Self {
            window_ms,
            max_flows: max_flows.max(1000),
            inner: Mutex::new(Inner::default()),
            tx,
            next_id: AtomicU64::new(1),
            lost: AtomicU64::new(0),
        })
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Arc<FlowRecord>> {
        self.tx.subscribe()
    }

    pub fn with<R>(&self, f: impl FnOnce(&Inner) -> R) -> R {
        f(&self.inner.lock().unwrap())
    }

    pub fn ingest_flows(&self, records: Vec<FlowRecord>, inv: &Inventory, now_ms: u64) {
        let mut out = Vec::with_capacity(records.len());
        {
            let mut inner = self.inner.lock().unwrap();
            for mut rec in records {
                enrich(&mut rec, inv);
                let key: MergeKey = (
                    rec.src,
                    rec.sport,
                    rec.dst,
                    rec.dport,
                    rec.proto.clone(),
                    rec.kind.clone(),
                );
                if rec.kind != "drop" {
                    if let Some((id, seen)) = inner.recent.get(&key).cloned() {
                        if rec.ts_ms.abs_diff(seen) <= MERGE_MS {
                            if let Some(existing) =
                                inner.flows.iter_mut().rev().find(|f| f.id == id)
                            {
                                merge(existing, &rec);
                                enrich(existing, inv);
                                out.push(Arc::new(existing.clone()));
                                continue;
                            }
                        }
                    }
                }
                rec.id = format!("f{}", self.next_id.fetch_add(1, Ordering::Relaxed));
                if rec.kind != "drop" {
                    inner.recent.insert(key, (rec.id.clone(), rec.ts_ms));
                }
                out.push(Arc::new(rec.clone()));
                inner.flows.push_back(rec);
            }
            self.prune(&mut inner, now_ms);
        }
        for rec in out {
            let _ = self.tx.send(rec);
        }
    }

    pub fn ingest_edges(&self, node: &str, edges: &[EdgeRecord], inv: &Inventory, now_ms: u64) {
        let mut inner = self.inner.lock().unwrap();
        for edge in edges {
            let (Some(src), Some(dst)) = (edge.src, edge.dst) else {
                continue;
            };
            let ident: EdgeIdent = (
                node.to_string(),
                src,
                dst,
                edge.dport,
                edge.proto.clone(),
                edge.orig_dst,
                edge.orig_dport,
            );
            let cur = Counters {
                flows: edge.flows,
                packets: edge.tx_packets + edge.rx_packets,
                tx_bytes: edge.tx_bytes,
                rx_bytes: edge.rx_bytes,
                rsts: edge.rsts,
            };
            let prev = inner.last_edges.insert(ident, cur);
            let delta = match prev {
                Some(p) if cur.flows >= p.flows && cur.packets >= p.packets => Counters {
                    flows: cur.flows - p.flows,
                    packets: cur.packets - p.packets,
                    tx_bytes: cur.tx_bytes.saturating_sub(p.tx_bytes),
                    rx_bytes: cur.rx_bytes.saturating_sub(p.rx_bytes),
                    rsts: cur.rsts.saturating_sub(p.rsts),
                },
                Some(_) => cur,
                // First sight after relay start: only count it if it is recent.
                None if now_ms.saturating_sub(edge.last_seen_ms) < self.window_ms => cur,
                None => Counters::default(),
            };
            if delta.flows == 0 && delta.packets == 0 {
                continue;
            }
            let svc = edge
                .orig_dst
                .and_then(|ip| inv.service_for(ip))
                .or_else(|| inv.service_for(dst));
            inner.samples.push_back(EdgeSample {
                ts_ms: now_ms,
                src: inv.identify(src, None),
                dst: inv.identify(dst, Some(edge.dport)),
                svc,
                proto: edge.proto.clone(),
                dport: edge.orig_dport.unwrap_or(edge.dport),
                flows: delta.flows,
                packets: delta.packets,
                tx_bytes: delta.tx_bytes,
                rx_bytes: delta.rx_bytes,
                rsts: delta.rsts,
            });
        }
        let cutoff = now_ms.saturating_sub(self.window_ms);
        while inner.samples.front().is_some_and(|s| s.ts_ms < cutoff) {
            inner.samples.pop_front();
        }
    }

    /// Forget cumulative counters for a node so a restarted agent starts clean.
    pub fn forget_node(&self, node: &str) {
        self.inner
            .lock()
            .unwrap()
            .last_edges
            .retain(|k, _| k.0 != node);
    }

    fn prune(&self, inner: &mut Inner, now_ms: u64) {
        let cutoff = now_ms.saturating_sub(self.window_ms);
        while let Some(front) = inner.flows.front() {
            if front.ts_ms >= cutoff && inner.flows.len() <= self.max_flows {
                break;
            }
            if front.ts_ms >= cutoff {
                self.lost.fetch_add(1, Ordering::Relaxed);
            }
            inner.flows.pop_front();
        }
        let merge_cutoff = now_ms.saturating_sub(MERGE_MS);
        if inner.recent.len() > 4096 {
            inner.recent.retain(|_, (_, ts)| *ts >= merge_cutoff);
        }
    }
}

fn merge(existing: &mut FlowRecord, other: &FlowRecord) {
    for node in &other.nodes {
        if !existing.nodes.contains(node) {
            existing.nodes.push(node.clone());
        }
    }
    if existing.orig_dst.is_none() && other.orig_dst.is_some() {
        existing.orig_src = other.orig_src;
        existing.orig_sport = other.orig_sport;
        existing.orig_dst = other.orig_dst;
        existing.orig_dport = other.orig_dport;
        existing.verdict = other.verdict.clone();
    }
    existing.reply_only = existing.reply_only && other.reply_only;
    existing.ts_ms = existing.ts_ms.min(other.ts_ms);
    existing.tx_packets = existing.tx_packets.max(other.tx_packets);
    existing.tx_bytes = existing.tx_bytes.max(other.tx_bytes);
    existing.rx_packets = existing.rx_packets.max(other.rx_packets);
    existing.rx_bytes = existing.rx_bytes.max(other.rx_bytes);
    if existing.tcp_flags.is_none() {
        existing.tcp_flags = other.tcp_flags.clone();
    }
}

/// Name both ends. The source uses the pre-SNAT client address when the
/// observing node translated the flow (LoadBalancer/NodePort from outside).
pub fn enrich(rec: &mut FlowRecord, inv: &Inventory) {
    let src = inv.identify(rec.orig_src.unwrap_or(rec.src), None);
    let dst = inv.identify(rec.dst, Some(rec.dport));
    rec.service = rec
        .orig_dst
        .and_then(|ip| inv.service_for(ip))
        .or_else(|| (dst.kind == "service").then(|| dst.clone()));
    if rec.verdict == "policy_denied" {
        rec.policies = inv.candidate_policies(&src, &dst);
    }
    rec.src_id = Some(src);
    rec.dst_id = Some(dst);
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct FlowFilter {
    pub namespace: Option<String>,
    pub workload: Option<String>,
    pub pod: Option<String>,
    pub verdict: Option<String>,
    pub kind: Option<String>,
    pub proto: Option<String>,
    pub port: Option<u16>,
    pub ip: Option<String>,
    pub q: Option<String>,
    pub src: Option<String>,
    pub dst: Option<String>,
    pub since_ms: Option<u64>,
    pub limit: Option<usize>,
}

fn blank(v: &Option<String>) -> Option<&str> {
    v.as_deref().filter(|s| !s.is_empty() && *s != "all")
}

impl FlowFilter {
    pub fn matches(&self, f: &FlowRecord, access: &Access) -> bool {
        let ids = [f.src_id.as_ref(), f.dst_id.as_ref(), f.service.as_ref()];
        if !access.sees_any(ids.iter().flatten().map(|id| id.namespace.as_deref())) {
            return false;
        }
        if let Some(ns) = blank(&self.namespace) {
            if !ids
                .iter()
                .flatten()
                .any(|id| id.namespace.as_deref() == Some(ns))
            {
                return false;
            }
        }
        if let Some(wl) = blank(&self.workload) {
            if !ids
                .iter()
                .flatten()
                .any(|id| id.workload.as_deref() == Some(wl) || id.name.as_deref() == Some(wl))
            {
                return false;
            }
        }
        if let Some(pod) = blank(&self.pod) {
            if !ids
                .iter()
                .flatten()
                .any(|id| id.name.as_deref() == Some(pod))
            {
                return false;
            }
        }
        if blank(&self.verdict).is_some_and(|v| v != f.verdict)
            || blank(&self.kind).is_some_and(|k| k != f.kind)
            || blank(&self.proto).is_some_and(|p| p != f.proto)
        {
            return false;
        }
        if let Some(port) = self.port.filter(|p| *p != 0) {
            if f.dport != port && f.sport != port && f.orig_dport != Some(port) {
                return false;
            }
        }
        if let Some(ip) = blank(&self.ip) {
            if ![Some(f.src), Some(f.dst), f.orig_src, f.orig_dst]
                .iter()
                .flatten()
                .any(|a| a.to_string() == ip)
            {
                return false;
            }
        }
        if self.since_ms.is_some_and(|t| f.ts_ms < t) {
            return false;
        }
        let svc_id = f.service.as_ref().map(node_id);
        if let Some(src) = blank(&self.src) {
            let hit = f.src_id.as_ref().map(node_id).as_deref() == Some(src)
                || svc_id.as_deref() == Some(src);
            if !hit {
                return false;
            }
        }
        if let Some(dst) = blank(&self.dst) {
            let hit = f.dst_id.as_ref().map(node_id).as_deref() == Some(dst)
                || svc_id.as_deref() == Some(dst);
            if !hit {
                return false;
            }
        }
        if let Some(q) = blank(&self.q) {
            let q = q.to_lowercase();
            if !search_text(f).contains(&q) {
                return false;
            }
        }
        true
    }
}

fn search_text(f: &FlowRecord) -> String {
    let mut parts = vec![
        f.src.to_string(),
        f.dst.to_string(),
        f.verdict.clone(),
        f.proto.clone(),
        f.nodes.join(" "),
        f.dport.to_string(),
    ];
    for id in [f.src_id.as_ref(), f.dst_id.as_ref(), f.service.as_ref()]
        .into_iter()
        .flatten()
    {
        parts.extend(
            [&id.namespace, &id.name, &id.workload, &id.node]
                .into_iter()
                .flatten()
                .cloned(),
        );
    }
    parts.extend(f.reason.clone());
    parts.extend(f.policies.iter().cloned());
    parts.extend(f.request_id.clone());
    parts.join(" ").to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inventory::tests::fixture;

    fn rec(node: &str, kind: &str, ts: u64) -> FlowRecord {
        FlowRecord {
            seq: 1,
            id: String::new(),
            ts_ms: ts,
            nodes: vec![node.into()],
            kind: kind.into(),
            verdict: "forwarded".into(),
            reason: None,
            hook: "from_container".into(),
            family: 4,
            proto: "tcp".into(),
            src: "10.244.1.5".parse().unwrap(),
            sport: 40000,
            dst: "10.244.2.9".parse().unwrap(),
            dport: 5432,
            orig_src: None,
            orig_sport: None,
            orig_dst: None,
            orig_dport: None,
            tcp_flags: None,
            reply_only: false,
            tx_packets: 1,
            tx_bytes: 60,
            rx_packets: 0,
            rx_bytes: 0,
            src_id: None,
            dst_id: None,
            service: None,
            policies: Vec::new(),
            request_id: None,
        }
    }

    #[test]
    fn both_ends_merge_into_one_flow() {
        let store = Store::new(900_000, 1000);
        let inv = fixture();
        let mut rx = store.subscribe();
        store.ingest_flows(vec![rec("wk-1", "new", 1000)], &inv, 1000);
        let mut reply = rec("wk-2", "new", 1200);
        reply.reply_only = true;
        store.ingest_flows(vec![reply], &inv, 1200);
        store.with(|inner| {
            assert_eq!(inner.flows.len(), 1);
            let f = &inner.flows[0];
            assert_eq!(f.nodes, vec!["wk-1".to_string(), "wk-2".to_string()]);
            assert!(!f.reply_only);
            assert_eq!(f.src_id.as_ref().unwrap().workload.as_deref(), Some("web"));
            assert_eq!(f.dst_id.as_ref().unwrap().workload.as_deref(), Some("db"));
        });
        assert_eq!(rx.try_recv().unwrap().id, rx.try_recv().unwrap().id);
    }

    #[test]
    fn drops_are_not_merged_and_window_prunes() {
        let store = Store::new(10_000, 1000);
        let inv = fixture();
        let mut drop = rec("wk-1", "drop", 1000);
        drop.verdict = "policy_denied".into();
        store.ingest_flows(vec![drop.clone(), drop], &inv, 1000);
        store.with(|inner| {
            assert_eq!(inner.flows.len(), 2);
            assert_eq!(
                inner.flows[0].policies,
                vec!["shop/db-only-web (ingress)".to_string()]
            );
        });
        store.ingest_flows(vec![rec("wk-1", "new", 20_000)], &inv, 20_000);
        store.with(|inner| assert_eq!(inner.flows.len(), 1));
    }

    #[test]
    fn edge_deltas_and_service_frontend() {
        let store = Store::new(900_000, 1000);
        let inv = fixture();
        let mut edge = EdgeRecord {
            src: Some("10.244.2.9".parse().unwrap()),
            dst: Some("10.244.1.5".parse().unwrap()),
            dport: 8080,
            proto: "tcp".into(),
            orig_dst: Some("10.96.0.20".parse().unwrap()),
            orig_dport: Some(80),
            flows: 3,
            active: 1,
            tx_packets: 10,
            tx_bytes: 1000,
            rx_packets: 10,
            rx_bytes: 5000,
            rsts: 0,
            last_seen_ms: 1000,
        };
        store.ingest_edges("wk-1", std::slice::from_ref(&edge), &inv, 1000);
        edge.flows = 4;
        edge.tx_bytes = 1500;
        edge.tx_packets = 12;
        store.ingest_edges("wk-1", std::slice::from_ref(&edge), &inv, 6000);
        store.ingest_edges("wk-1", std::slice::from_ref(&edge), &inv, 11000);
        store.with(|inner| {
            assert_eq!(inner.samples.len(), 2);
            let s = &inner.samples[1];
            assert_eq!((s.flows, s.tx_bytes, s.packets), (1, 500, 2));
            assert_eq!(s.svc.as_ref().unwrap().name.as_deref(), Some("web"));
            assert_eq!(s.dport, 80);
        });
    }

    #[test]
    fn filters_by_namespace_edge_and_access() {
        let inv = fixture();
        let mut f = rec("wk-1", "new", 0);
        enrich(&mut f, &inv);
        let all = Access::all();
        let filter = FlowFilter {
            namespace: Some("shop".into()),
            src: Some("wl:shop/web".into()),
            dst: Some("wl:shop/db".into()),
            ..Default::default()
        };
        assert!(filter.matches(&f, &all));
        let other = FlowFilter {
            namespace: Some("other".into()),
            ..Default::default()
        };
        assert!(!other.matches(&f, &all));
        let limited = Access::namespaces(["ingress".to_string()]);
        assert!(!FlowFilter::default().matches(&f, &limited));
        let q = FlowFilter {
            q: Some("DB".into()),
            ..Default::default()
        };
        assert!(q.matches(&f, &all));
    }
}
