//! Flow observability: reads the `FLOWS` ring and drains `FLOW_TRACK` into
//! per-edge counters, then serves them to the relay on `flows.addr`.

use std::collections::{HashMap, HashSet, VecDeque};
use std::net::IpAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use pertisk_common::config::FlowConfig;
use pertisk_common::flow::{
    proto_name, EdgeKey, EdgeRecord, EdgesPage, FlowRecord, FlowStats, FlowsPage, Identity,
    NodeStatus, TCP_RST,
};
use pertisk_common::rpc::drop_reason_name;
use pertisk_common::{FlowKey, FlowStat, ENDPOINT_MAP_MAX, FLOW_FLAG_CLOSED, FLOW_TRACK_MAX};
use serde_json::json;
use tokio::io::AsyncWriteExt;
use tokio::net::TcpListener;
use tracing::{error, info, warn};

use crate::observe::Hub;

const IDLE_EXPIRE_NS: u64 = 120 * 1_000_000_000;
const CLOSED_EXPIRE_NS: u64 = 10 * 1_000_000_000;
const EDGE_KEEP_MS: u64 = 15 * 60 * 1000;
const DRAIN_EVERY: Duration = Duration::from_secs(5);
const PAGE_DEFAULT: usize = 2000;
const PAGE_MAX: usize = 10000;
const AUTH_CACHE: Duration = Duration::from_secs(60);
const KEEPALIVE_IDLE: Duration = Duration::from_secs(90);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct EdgeAgg {
    flows: u64,
    active: u64,
    tx_packets: u64,
    tx_bytes: u64,
    rx_packets: u64,
    rx_bytes: u64,
    rsts: u64,
    last_seen_ms: u64,
}

pub struct FlowHub {
    pub node: String,
    pub enabled: bool,
    cap: usize,
    rate: u32,
    ring: Mutex<VecDeque<FlowRecord>>,
    seq: AtomicU64,
    pub events_total: AtomicU64,
    pub rate_limited: AtomicU64,
    pub new_total: AtomicU64,
    pub close_total: AtomicU64,
    pub drop_total: AtomicU64,
    edges: Mutex<HashMap<EdgeKey, EdgeAgg>>,
    pub track_entries: AtomicU64,
    local: Mutex<HashMap<IpAddr, Identity>>,
}

impl FlowHub {
    pub fn new(node: &str, cfg: &FlowConfig) -> Arc<Self> {
        Arc::new(Self {
            node: node.to_string(),
            enabled: cfg.enabled,
            cap: cfg.ring_size.max(64),
            rate: cfg.events_per_second,
            ring: Mutex::new(VecDeque::new()),
            seq: AtomicU64::new(0),
            events_total: AtomicU64::new(0),
            rate_limited: AtomicU64::new(0),
            new_total: AtomicU64::new(0),
            close_total: AtomicU64::new(0),
            drop_total: AtomicU64::new(0),
            edges: Mutex::new(HashMap::new()),
            track_entries: AtomicU64::new(0),
            local: Mutex::new(HashMap::new()),
        })
    }

    pub fn push(&self, mut rec: FlowRecord) {
        self.events_total.fetch_add(1, Ordering::Relaxed);
        match rec.kind.as_str() {
            "new" => &self.new_total,
            "close" => &self.close_total,
            _ => &self.drop_total,
        }
        .fetch_add(1, Ordering::Relaxed);
        {
            let local = self.local.lock().unwrap();
            rec.src_id = local.get(&rec.src).cloned();
            rec.dst_id = local.get(&rec.dst).cloned();
        }
        let mut ring = self.ring.lock().unwrap();
        rec.seq = self.seq.fetch_add(1, Ordering::Relaxed) + 1;
        if ring.len() >= self.cap {
            ring.pop_front();
        }
        ring.push_back(rec);
    }

    /// Records with `seq > since`, oldest first, at most `limit`.
    pub fn page(&self, since: u64, limit: Option<usize>) -> FlowsPage {
        let limit = limit.unwrap_or(PAGE_DEFAULT).min(PAGE_MAX);
        let ring = self.ring.lock().unwrap();
        let flows: Vec<FlowRecord> = ring
            .iter()
            .filter(|rec| rec.seq > since)
            .take(limit)
            .cloned()
            .collect();
        let oldest = ring.front().map(|r| r.seq).unwrap_or(0);
        FlowsPage {
            node: self.node.clone(),
            head: self.seq.load(Ordering::Relaxed),
            // Records the caller asked for that were already evicted.
            lost: oldest.saturating_sub(since.saturating_add(1)),
            flows,
        }
    }

    pub fn edges_page(&self) -> EdgesPage {
        let edges = self.edges.lock().unwrap();
        EdgesPage {
            node: self.node.clone(),
            now_ms: wall_ms(),
            edges: edges
                .iter()
                .map(|(key, agg)| EdgeRecord {
                    src: Some(key.src),
                    dst: Some(key.dst),
                    dport: key.dport,
                    proto: proto_name(key.proto),
                    orig_dst: key.orig_dst,
                    orig_dport: key.orig_dport,
                    flows: agg.flows,
                    active: agg.active,
                    tx_packets: agg.tx_packets,
                    tx_bytes: agg.tx_bytes,
                    rx_packets: agg.rx_packets,
                    rx_bytes: agg.rx_bytes,
                    rsts: agg.rsts,
                    last_seen_ms: agg.last_seen_ms,
                })
                .collect(),
        }
    }

    pub fn stats(&self) -> FlowStats {
        FlowStats {
            enabled: self.enabled,
            ring_len: self.ring.lock().unwrap().len(),
            ring_cap: self.cap,
            events_total: self.events_total.load(Ordering::Relaxed),
            rate_limited: self.rate_limited.load(Ordering::Relaxed),
            lost: self.rate_limited.load(Ordering::Relaxed),
            track_entries: self.track_entries.load(Ordering::Relaxed),
            track_capacity: u64::from(FLOW_TRACK_MAX),
            edges: self.edges.lock().unwrap().len() as u64,
        }
    }

    pub fn set_local(&self, local: HashMap<IpAddr, Identity>) {
        *self.local.lock().unwrap() = local;
    }
}

#[derive(Clone, Copy)]
struct Prev {
    tx_packets: u64,
    tx_bytes: u64,
    rx_packets: u64,
    rx_bytes: u64,
    rst: bool,
}

/// Turns cumulative per-flow counters into per-edge deltas across drains.
#[derive(Default)]
pub struct Drainer {
    last: HashMap<FlowKey, Prev>,
}

impl Drainer {
    /// Fold one snapshot of `FLOW_TRACK` into `hub`. Returns keys to delete from the map.
    pub fn apply(
        &mut self,
        entries: &[(FlowKey, FlowStat)],
        mono_now: u64,
        wall_now: u64,
        hub: &FlowHub,
    ) -> Vec<FlowKey> {
        let mut expired = Vec::new();
        let mut seen = HashSet::with_capacity(entries.len());
        let mut edges = hub.edges.lock().unwrap();
        for agg in edges.values_mut() {
            agg.active = 0;
        }
        for (key, stat) in entries {
            seen.insert(*key);
            let prev = self.last.get(key).copied();
            let rst = stat.tcp_flags & TCP_RST != 0;
            let (dtp, dtb, drp, drb) = match prev {
                Some(p) if stat.tx_packets >= p.tx_packets && stat.rx_packets >= p.rx_packets => (
                    stat.tx_packets - p.tx_packets,
                    stat.tx_bytes.saturating_sub(p.tx_bytes),
                    stat.rx_packets - p.rx_packets,
                    stat.rx_bytes.saturating_sub(p.rx_bytes),
                ),
                _ => (
                    stat.tx_packets,
                    stat.tx_bytes,
                    stat.rx_packets,
                    stat.rx_bytes,
                ),
            };
            let agg = edges.entry(EdgeKey::from_track(key, stat)).or_default();
            if prev.is_none() {
                agg.flows += 1;
            }
            if rst && !prev.map(|p| p.rst).unwrap_or(false) {
                agg.rsts += 1;
            }
            agg.active += 1;
            agg.tx_packets += dtp;
            agg.tx_bytes += dtb;
            agg.rx_packets += drp;
            agg.rx_bytes += drb;
            agg.last_seen_ms = agg
                .last_seen_ms
                .max(to_wall_ms(stat.last_ns, mono_now, wall_now));
            self.last.insert(
                *key,
                Prev {
                    tx_packets: stat.tx_packets,
                    tx_bytes: stat.tx_bytes,
                    rx_packets: stat.rx_packets,
                    rx_bytes: stat.rx_bytes,
                    rst,
                },
            );
            let idle = mono_now.saturating_sub(stat.last_ns);
            if idle > IDLE_EXPIRE_NS
                || (stat.flags & FLOW_FLAG_CLOSED != 0 && idle > CLOSED_EXPIRE_NS)
            {
                expired.push(*key);
            }
        }
        for key in &expired {
            self.last.remove(key);
        }
        self.last.retain(|key, _| seen.contains(key));
        edges.retain(|_, agg| {
            agg.active > 0 || wall_now.saturating_sub(agg.last_seen_ms) < EDGE_KEEP_MS
        });
        hub.track_entries
            .store(entries.len() as u64, Ordering::Relaxed);
        expired
    }
}

pub fn to_wall_ms(ts_ns: u64, mono_now_ns: u64, wall_now_ms: u64) -> u64 {
    wall_now_ms.saturating_sub(mono_now_ns.saturating_sub(ts_ns) / 1_000_000)
}

pub fn wall_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(target_os = "linux")]
pub fn mono_ns() -> u64 {
    nix::time::clock_gettime(nix::time::ClockId::CLOCK_MONOTONIC)
        .map(|t| t.tv_sec() as u64 * 1_000_000_000 + t.tv_nsec() as u64)
        .unwrap_or(0)
}

#[cfg(target_os = "linux")]
pub fn spawn_datapath(hub: Arc<FlowHub>, maps: crate::bpf::FlowMaps) {
    use pertisk_common::FlowEvent;

    let crate::bpf::FlowMaps {
        mut ring,
        mut track,
    } = maps;
    let reader = Arc::clone(&hub);
    tokio::spawn(async move {
        let mut window = Instant::now();
        let mut accepted = 0u32;
        loop {
            let (mono, wall) = (mono_ns(), wall_ms());
            while let Some(item) = ring.next() {
                let bytes: &[u8] = &item;
                if bytes.len() < std::mem::size_of::<FlowEvent>() {
                    continue;
                }
                if window.elapsed() >= Duration::from_secs(1) {
                    window = Instant::now();
                    accepted = 0;
                }
                if reader.rate > 0 && accepted >= reader.rate {
                    reader.rate_limited.fetch_add(1, Ordering::Relaxed);
                    continue;
                }
                accepted += 1;
                let event: FlowEvent =
                    unsafe { std::ptr::read_unaligned(bytes.as_ptr().cast::<FlowEvent>()) };
                let ts = to_wall_ms(event.ts_ns, mono, wall);
                reader.push(FlowRecord::from_event(&event, 0, &reader.node, ts));
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    });
    std::thread::Builder::new()
        .name("flow-drain".into())
        .spawn(move || {
            let mut drainer = Drainer::default();
            loop {
                std::thread::sleep(DRAIN_EVERY);
                let entries: Vec<(FlowKey, FlowStat)> = track
                    .iter()
                    .filter_map(|item| item.ok())
                    .map(|(k, v)| (k.0, v.0))
                    .collect();
                let expired = drainer.apply(&entries, mono_ns(), wall_ms(), &hub);
                for key in expired {
                    let _ = track.remove(&crate::bpf::FlowKeyVal(key));
                }
            }
        })
        .expect("spawn flow drain thread");
}

/// Keep local Pod names so `pertiskctl flows` is readable without the relay.
pub fn spawn_local_identity(hub: Arc<Hub>, flows: Arc<FlowHub>) {
    tokio::spawn(async move {
        loop {
            let state = hub.state.lock().await.clone();
            if let Some(state) = state {
                let guard = state.lock().await;
                let mut local = HashMap::new();
                for alloc in guard.ipam.allocations() {
                    if alloc.pod_name.is_empty() {
                        continue;
                    }
                    let mut ips = vec![IpAddr::V4(alloc.ip)];
                    if let Some(ip6) = alloc.ip6 {
                        ips.push(IpAddr::V6(ip6));
                    }
                    for ip in ips {
                        local.insert(
                            ip,
                            Identity {
                                kind: "pod".into(),
                                ip: ip.to_string(),
                                namespace: Some(alloc.pod_namespace.clone()),
                                name: Some(alloc.pod_name.clone()),
                                node: Some(guard.cfg.node_name.clone()),
                                ..Default::default()
                            },
                        );
                    }
                }
                drop(guard);
                flows.set_local(local);
            }
            tokio::time::sleep(DRAIN_EVERY).await;
        }
    });
}

pub async fn node_status(hub: &Hub, flows: &FlowHub) -> NodeStatus {
    let mut status = NodeStatus {
        name: flows.node.clone(),
        ready: hub.ready.load(Ordering::Relaxed),
        version: pertisk_common::VERSION.to_string(),
        kernel: std::fs::read_to_string("/proc/sys/kernel/osrelease")
            .map(|s| s.trim().to_string())
            .unwrap_or_default(),
        endpoint_capacity: u64::from(ENDPOINT_MAP_MAX),
        flows: flows.stats(),
        ..Default::default()
    };
    let state = hub.state.lock().await.clone();
    let Some(state) = state else {
        return status;
    };
    let guard = state.lock().await;
    status.pod_cidr = guard.ipam.cidr().to_string();
    status.pod_cidr_v6 = (!guard.cfg.pod_cidr_v6.is_empty()).then(|| guard.cfg.pod_cidr_v6.clone());
    status.ipam_allocated = guard.ipam.allocated() as u64;
    status.ipam_free = guard.ipam.capacity().saturating_sub(guard.ipam.allocated()) as u64;
    status.peers = guard.peers.len() as u64;
    if let Some(dp) = guard.dataplane.as_ref() {
        status.endpoints = dp.endpoints().map(|v| v.len() as u64).unwrap_or(0);
        for (idx, count) in dp.drop_counts().iter().enumerate() {
            *status
                .drops
                .entry(drop_reason_name(idx as u32).to_string())
                .or_default() += count;
        }
    }
    status
}

pub fn spawn_api(hub: Arc<Hub>, flows: Arc<FlowHub>, cfg: FlowConfig) {
    tokio::spawn(async move {
        if let Err(err) = serve_api(hub, flows, cfg).await {
            error!(error = %format!("{err:#}"), "flow API exited");
        }
    });
}

async fn serve_api(hub: Arc<Hub>, flows: Arc<FlowHub>, cfg: FlowConfig) -> Result<()> {
    let listener = TcpListener::bind(&cfg.addr)
        .await
        .with_context(|| format!("bind flow API {}", cfg.addr))?;
    info!(addr = %cfg.addr, auth = %cfg.auth, "flow API listening");
    let auth = Arc::new(Authorizer::new(cfg.auth.clone(), cfg.relay_user.clone()));
    loop {
        let (mut stream, peer) = listener.accept().await?;
        let (hub, flows, auth) = (Arc::clone(&hub), Arc::clone(&flows), Arc::clone(&auth));
        // Keep-alive: the relay polls every second, and a new connection per poll
        // would make the relay's own traffic dominate the flow log.
        tokio::spawn(async move {
            loop {
                let raw = match tokio::time::timeout(
                    KEEPALIVE_IDLE,
                    crate::health::read_headers(&mut stream),
                )
                .await
                {
                    Ok(raw) if !raw.is_empty() => raw,
                    _ => break,
                };
                let req = HttpRequest::parse(&raw);
                let (status, body) = if req.path == "/healthz" {
                    ("200 OK", "ok\n".to_string())
                } else {
                    match auth.check(&hub, req.bearer.as_deref()).await {
                        Err(status) => (status, json!({"error": status}).to_string()),
                        Ok(()) => route(&req, &hub, &flows).await,
                    }
                };
                if status != "200 OK" {
                    warn!(%peer, path = %req.path, status, "flow API request rejected");
                }
                let connection = if req.close { "close" } else { "keep-alive" };
                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: {connection}\r\n\r\n{body}",
                    body.len()
                );
                if stream.write_all(resp.as_bytes()).await.is_err() || req.close {
                    break;
                }
            }
            let _ = stream.shutdown().await;
        });
    }
}

async fn route(req: &HttpRequest, hub: &Hub, flows: &FlowHub) -> (&'static str, String) {
    let body = match req.path.as_str() {
        "/v1/flows" => {
            let since = req.query_u64("since").unwrap_or(0);
            let limit = req.query_u64("limit").map(|v| v as usize);
            serde_json::to_string(&flows.page(since, limit))
        }
        "/v1/edges" => serde_json::to_string(&flows.edges_page()),
        "/v1/status" => serde_json::to_string(&node_status(hub, flows).await),
        _ => return ("404 Not Found", json!({"error": "not found"}).to_string()),
    };
    match body {
        Ok(body) => ("200 OK", body),
        Err(err) => (
            "500 Internal Server Error",
            json!({"error": err.to_string()}).to_string(),
        ),
    }
}

struct HttpRequest {
    path: String,
    query: Vec<(String, String)>,
    bearer: Option<String>,
    /// The client asked to close, or speaks HTTP/1.0 (no default keep-alive).
    close: bool,
}

impl HttpRequest {
    fn parse(raw: &str) -> Self {
        let mut lines = raw.lines();
        let mut first = lines.next().unwrap_or_default().split_whitespace();
        let target = first.nth(1).unwrap_or("/");
        let mut close = first.next() != Some("HTTP/1.1");
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        let query = query
            .split('&')
            .filter_map(|kv| kv.split_once('='))
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        let mut bearer = None;
        for line in lines {
            let Some((name, value)) = line.split_once(':') else {
                continue;
            };
            let (name, value) = (name.trim(), value.trim());
            if name.eq_ignore_ascii_case("authorization") {
                bearer = value.strip_prefix("Bearer ").map(|t| t.trim().to_string());
            } else if name.eq_ignore_ascii_case("connection") {
                close = value.eq_ignore_ascii_case("close");
            }
        }
        Self {
            path: path.to_string(),
            query,
            bearer,
            close,
        }
    }

    fn query_u64(&self, name: &str) -> Option<u64> {
        self.query
            .iter()
            .find(|(k, _)| k == name)
            .and_then(|(_, v)| v.parse().ok())
    }
}

struct Authorizer {
    mode: String,
    user: String,
    cache: tokio::sync::Mutex<HashMap<String, (bool, Instant)>>,
}

impl Authorizer {
    fn new(mode: String, user: String) -> Self {
        Self {
            mode,
            user,
            cache: tokio::sync::Mutex::new(HashMap::new()),
        }
    }

    async fn check(&self, hub: &Hub, token: Option<&str>) -> Result<(), &'static str> {
        if self.mode == "none" {
            return Ok(());
        }
        let token = token.ok_or("401 Unauthorized")?;
        {
            let cache = self.cache.lock().await;
            if let Some((allowed, at)) = cache.get(token) {
                if at.elapsed() < AUTH_CACHE {
                    return if *allowed {
                        Ok(())
                    } else {
                        Err("403 Forbidden")
                    };
                }
            }
        }
        let state = hub.state.lock().await.clone();
        let client = match state {
            Some(state) => state.lock().await.k8s.clone(),
            None => None,
        };
        let client = client.ok_or("503 Service Unavailable")?;
        let review = json!({
            "apiVersion": "authentication.k8s.io/v1",
            "kind": "TokenReview",
            "spec": {"token": token},
        });
        let allowed = match client
            .post_json("/apis/authentication.k8s.io/v1/tokenreviews", &review)
            .await
        {
            Ok(resp) => {
                resp.pointer("/status/authenticated")
                    .and_then(|v| v.as_bool())
                    == Some(true)
                    && resp
                        .pointer("/status/user/username")
                        .and_then(|v| v.as_str())
                        == Some(self.user.as_str())
            }
            Err(err) => {
                warn!(error = %format!("{err:#}"), "TokenReview failed");
                return Err("503 Service Unavailable");
            }
        };
        let mut cache = self.cache.lock().await;
        if cache.len() > 256 {
            cache.clear();
        }
        cache.insert(token.to_string(), (allowed, Instant::now()));
        if allowed {
            Ok(())
        } else {
            Err("403 Forbidden")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pertisk_common::{FLOW_FLAG_XLATE, FLOW_KIND_NEW};

    fn cfg(ring: usize) -> FlowConfig {
        FlowConfig {
            ring_size: ring,
            ..FlowConfig::default()
        }
    }

    fn key(sport: u16) -> FlowKey {
        let mut key = FlowKey {
            src: [0; 16],
            dst: [0; 16],
            sport,
            dport: 80,
            proto: 6,
            family: 4,
            pad: 0,
        };
        key.src[..4].copy_from_slice(&[10, 244, 1, 2]);
        key.dst[..4].copy_from_slice(&[10, 244, 2, 3]);
        key
    }

    fn stat(tx: u64, last_ns: u64, flags: u8) -> FlowStat {
        FlowStat {
            first_ns: 0,
            last_ns,
            tx_packets: tx,
            tx_bytes: tx * 100,
            rx_packets: tx,
            rx_bytes: tx * 50,
            orig_src: [0; 16],
            orig_dst: [0; 16],
            orig_sport: 0,
            orig_dport: 0,
            hook: 1,
            tcp_flags: 0,
            flags,
            pad: 0,
        }
    }

    fn record(n: u64) -> FlowRecord {
        let ev = pertisk_common::FlowEvent {
            ts_ns: 0,
            key: key(n as u16),
            orig_src: [0; 16],
            orig_dst: [0; 16],
            orig_sport: 0,
            orig_dport: 0,
            ifindex: 0,
            tx_packets: 0,
            tx_bytes: 0,
            rx_packets: 0,
            rx_bytes: 0,
            kind: FLOW_KIND_NEW,
            hook: 1,
            reason: 0,
            tcp_flags: 0,
            flags: 0,
            pad: [0; 3],
        };
        FlowRecord::from_event(&ev, 0, "n", n)
    }

    #[test]
    fn ring_is_bounded_and_reports_lost() {
        let hub = FlowHub::new("n", &cfg(64));
        for i in 0..100 {
            hub.push(record(i));
        }
        let page = hub.page(0, None);
        assert_eq!(page.flows.len(), 64);
        assert_eq!(page.head, 100);
        assert_eq!(page.flows[0].seq, 37);
        assert_eq!(page.lost, 36);
        let tail = hub.page(98, None);
        assert_eq!(tail.flows.len(), 2);
        assert_eq!(tail.lost, 0);
    }

    #[test]
    fn local_identity_is_attached() {
        let hub = FlowHub::new("n", &cfg(64));
        let ip: IpAddr = "10.244.1.2".parse().unwrap();
        hub.set_local(HashMap::from([(
            ip,
            Identity {
                kind: "pod".into(),
                ip: ip.to_string(),
                name: Some("web-0".into()),
                ..Default::default()
            },
        )]));
        hub.push(record(1));
        let page = hub.page(0, None);
        assert_eq!(
            page.flows[0].src_id.as_ref().unwrap().name.as_deref(),
            Some("web-0")
        );
        assert!(page.flows[0].dst_id.is_none());
    }

    #[test]
    fn drainer_folds_source_ports_and_counts_deltas() {
        let hub = FlowHub::new("n", &cfg(64));
        let mut drainer = Drainer::default();
        let now = 1_000 * 1_000_000_000;
        let wall = 5_000_000;
        let removed = drainer.apply(
            &[(key(1000), stat(2, now, 0)), (key(1001), stat(1, now, 0))],
            now,
            wall,
            &hub,
        );
        assert!(removed.is_empty());
        let page = hub.edges_page();
        assert_eq!(page.edges.len(), 1);
        let edge = &page.edges[0];
        assert_eq!((edge.flows, edge.active, edge.tx_packets), (2, 2, 3));
        assert_eq!(edge.last_seen_ms, wall);

        drainer.apply(&[(key(1000), stat(5, now, 0))], now, wall, &hub);
        let edge = &hub.edges_page().edges[0];
        assert_eq!((edge.flows, edge.active, edge.tx_packets), (2, 1, 6));
    }

    #[test]
    fn drainer_expires_idle_and_closed_flows() {
        let hub = FlowHub::new("n", &cfg(64));
        let mut drainer = Drainer::default();
        let now = 1_000 * 1_000_000_000;
        let removed = drainer.apply(
            &[
                (key(1), stat(1, now - IDLE_EXPIRE_NS - 1, 0)),
                (
                    key(2),
                    stat(1, now - CLOSED_EXPIRE_NS - 1, FLOW_FLAG_CLOSED),
                ),
                (key(3), stat(1, now, FLOW_FLAG_CLOSED)),
            ],
            now,
            wall_ms(),
            &hub,
        );
        assert_eq!(removed, vec![key(1), key(2)]);
    }

    #[test]
    fn drainer_keeps_service_frontend_on_edge() {
        let hub = FlowHub::new("n", &cfg(64));
        let mut drainer = Drainer::default();
        let mut st = stat(1, 0, FLOW_FLAG_XLATE);
        st.orig_src[..4].copy_from_slice(&[10, 244, 1, 2]);
        st.orig_dst[..4].copy_from_slice(&[10, 96, 0, 10]);
        st.orig_dport = 53;
        drainer.apply(&[(key(1), st)], 0, 0, &hub);
        let edge = &hub.edges_page().edges[0];
        assert_eq!(edge.orig_dst, Some("10.96.0.10".parse().unwrap()));
        assert_eq!(edge.orig_dport, Some(53));
    }

    #[test]
    fn parses_bearer_and_query() {
        let req = HttpRequest::parse(
            "GET /v1/flows?since=42&limit=10 HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer abc.def\r\n\r\n",
        );
        assert_eq!(req.path, "/v1/flows");
        assert_eq!(req.query_u64("since"), Some(42));
        assert_eq!(req.query_u64("limit"), Some(10));
        assert_eq!(req.bearer.as_deref(), Some("abc.def"));
        assert!(!req.close);
        assert!(HttpRequest::parse("GET / HTTP/1.1\r\nConnection: close\r\n\r\n").close);
        assert!(HttpRequest::parse("GET / HTTP/1.0\r\n\r\n").close);
    }

    #[test]
    fn wall_clock_conversion() {
        assert_eq!(to_wall_ms(9_000_000_000, 10_000_000_000, 50_000), 49_000);
    }
}
