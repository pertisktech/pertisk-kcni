use std::collections::BTreeMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use serde::{Deserialize, Serialize};

use crate::constants::*;
use crate::rpc::drop_reason_name;
use crate::{FlowEvent, FlowKey, FlowStat};

/// Who owns an address. Agents fill local Pods; the relay fills the rest.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Identity {
    pub kind: String,
    pub ip: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub namespace: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workload: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workload_kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FlowRecord {
    #[serde(default)]
    pub seq: u64,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub id: String,
    pub ts_ms: u64,
    #[serde(default)]
    pub nodes: Vec<String>,
    pub kind: String,
    pub verdict: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    pub hook: String,
    pub family: u8,
    pub proto: String,
    pub src: IpAddr,
    pub sport: u16,
    pub dst: IpAddr,
    pub dport: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub orig_src: Option<IpAddr>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub orig_sport: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub orig_dst: Option<IpAddr>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub orig_dport: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tcp_flags: Option<String>,
    #[serde(default)]
    pub reply_only: bool,
    #[serde(default)]
    pub tx_packets: u64,
    #[serde(default)]
    pub tx_bytes: u64,
    #[serde(default)]
    pub rx_packets: u64,
    #[serde(default)]
    pub rx_bytes: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub src_id: Option<Identity>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dst_id: Option<Identity>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub service: Option<Identity>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub policies: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
}

impl FlowRecord {
    /// Translate a datapath event. `ts_ms` is wall-clock time in milliseconds.
    pub fn from_event(ev: &FlowEvent, seq: u64, node: &str, ts_ms: u64) -> Self {
        let family = ev.key.family;
        let xlate = ev.flags & FLOW_FLAG_XLATE != 0;
        let verdict = match ev.kind {
            FLOW_KIND_DROP if u32::from(ev.reason) == DROP_POLICY => "policy_denied",
            FLOW_KIND_DROP => "dropped",
            _ if xlate => "translated",
            _ => "forwarded",
        };
        Self {
            seq,
            id: String::new(),
            ts_ms,
            nodes: vec![node.to_string()],
            kind: kind_name(ev.kind).to_string(),
            verdict: verdict.to_string(),
            reason: (ev.kind == FLOW_KIND_DROP)
                .then(|| drop_reason_name(u32::from(ev.reason)).to_string()),
            hook: hook_name(ev.hook).to_string(),
            family: if family == 6 { 6 } else { 4 },
            proto: proto_name(ev.key.proto),
            src: addr(&ev.key.src, family),
            sport: ev.key.sport,
            dst: addr(&ev.key.dst, family),
            dport: ev.key.dport,
            orig_src: xlate.then(|| addr(&ev.orig_src, family)),
            orig_sport: xlate.then_some(ev.orig_sport),
            orig_dst: xlate.then(|| addr(&ev.orig_dst, family)),
            orig_dport: xlate.then_some(ev.orig_dport),
            tcp_flags: (ev.key.proto == 6 && ev.tcp_flags != 0)
                .then(|| tcp_flags_name(ev.tcp_flags)),
            reply_only: ev.flags & FLOW_FLAG_REPLY_ONLY != 0,
            tx_packets: ev.tx_packets,
            tx_bytes: ev.tx_bytes,
            rx_packets: ev.rx_packets,
            rx_bytes: ev.rx_bytes,
            src_id: None,
            dst_id: None,
            service: None,
            policies: Vec::new(),
            request_id: None,
        }
    }

    pub fn five_tuple(&self) -> (IpAddr, u16, IpAddr, u16, &str) {
        (
            self.src,
            self.sport,
            self.dst,
            self.dport,
            self.proto.as_str(),
        )
    }
}

/// Cumulative per-edge counters since the agent started. Source ports are folded.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct EdgeRecord {
    pub src: Option<IpAddr>,
    pub dst: Option<IpAddr>,
    pub dport: u16,
    pub proto: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub orig_dst: Option<IpAddr>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub orig_dport: Option<u16>,
    pub flows: u64,
    pub active: u64,
    pub tx_packets: u64,
    pub tx_bytes: u64,
    pub rx_packets: u64,
    pub rx_bytes: u64,
    pub rsts: u64,
    pub last_seen_ms: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct EdgeKey {
    pub src: IpAddr,
    pub dst: IpAddr,
    pub dport: u16,
    pub proto: u8,
    pub orig_dst: Option<IpAddr>,
    pub orig_dport: Option<u16>,
}

impl EdgeKey {
    pub fn from_track(key: &FlowKey, stat: &FlowStat) -> Self {
        let xlate = stat.flags & FLOW_FLAG_XLATE != 0;
        let family = key.family;
        let orig_dst = addr(&stat.orig_dst, family);
        let dst = addr(&key.dst, family);
        let translated = xlate && (orig_dst != dst || stat.orig_dport != key.dport);
        Self {
            src: if xlate {
                addr(&stat.orig_src, family)
            } else {
                addr(&key.src, family)
            },
            dst,
            dport: key.dport,
            proto: key.proto,
            orig_dst: translated.then_some(orig_dst),
            orig_dport: translated.then_some(stat.orig_dport),
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct FlowStats {
    pub enabled: bool,
    pub ring_len: usize,
    pub ring_cap: usize,
    pub events_total: u64,
    pub rate_limited: u64,
    pub lost: u64,
    pub track_entries: u64,
    pub track_capacity: u64,
    pub edges: u64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct NodeStatus {
    pub name: String,
    pub ready: bool,
    pub version: String,
    pub kernel: String,
    pub pod_cidr: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pod_cidr_v6: Option<String>,
    pub endpoints: u64,
    pub endpoint_capacity: u64,
    pub ipam_allocated: u64,
    pub ipam_free: u64,
    pub peers: u64,
    pub drops: BTreeMap<String, u64>,
    pub flows: FlowStats,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct FlowsPage {
    pub node: String,
    /// Highest sequence number assigned so far; pass it back as `since`.
    pub head: u64,
    pub lost: u64,
    pub flows: Vec<FlowRecord>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct EdgesPage {
    pub node: String,
    pub now_ms: u64,
    pub edges: Vec<EdgeRecord>,
}

pub fn addr(bytes: &[u8; 16], family: u8) -> IpAddr {
    if family == 6 {
        IpAddr::V6(Ipv6Addr::from(*bytes))
    } else {
        IpAddr::V4(Ipv4Addr::new(bytes[0], bytes[1], bytes[2], bytes[3]))
    }
}

pub fn kind_name(kind: u8) -> &'static str {
    match kind {
        FLOW_KIND_NEW => "new",
        FLOW_KIND_CLOSE => "close",
        FLOW_KIND_DROP => "drop",
        _ => "other",
    }
}

pub fn hook_name(hook: u8) -> &'static str {
    match hook {
        FLOW_HOOK_FROM_CONTAINER => "from_container",
        FLOW_HOOK_TO_CONTAINER => "to_container",
        FLOW_HOOK_FROM_OVERLAY => "from_overlay",
        FLOW_HOOK_FROM_UPLINK => "from_uplink",
        FLOW_HOOK_TO_UPLINK => "to_uplink",
        _ => "unknown",
    }
}

pub fn proto_name(proto: u8) -> String {
    match proto {
        1 => "icmp".into(),
        6 => "tcp".into(),
        17 => "udp".into(),
        58 => "icmpv6".into(),
        other => other.to_string(),
    }
}

pub fn proto_number(name: &str) -> Option<u8> {
    match name {
        "icmp" => Some(1),
        "tcp" => Some(6),
        "udp" => Some(17),
        "icmpv6" => Some(58),
        other => other.parse().ok(),
    }
}

pub fn tcp_flags_name(flags: u8) -> String {
    const NAMES: [(u8, &str); 6] = [
        (0x02, "SYN"),
        (0x10, "ACK"),
        (0x01, "FIN"),
        (0x04, "RST"),
        (0x08, "PSH"),
        (0x20, "URG"),
    ];
    NAMES
        .iter()
        .filter(|(bit, _)| flags & bit != 0)
        .map(|(_, name)| *name)
        .collect::<Vec<_>>()
        .join("|")
}

pub const TCP_FIN: u8 = 0x01;
pub const TCP_SYN: u8 = 0x02;
pub const TCP_RST: u8 = 0x04;
pub const TCP_ACK: u8 = 0x10;

#[cfg(test)]
mod tests {
    use super::*;

    fn key4(src: [u8; 4], dst: [u8; 4], sport: u16, dport: u16) -> FlowKey {
        let mut key = FlowKey {
            src: [0; 16],
            dst: [0; 16],
            sport,
            dport,
            proto: 6,
            family: 4,
            pad: 0,
        };
        key.src[..4].copy_from_slice(&src);
        key.dst[..4].copy_from_slice(&dst);
        key
    }

    fn event(kind: u8, reason: u8, flags: u8) -> FlowEvent {
        let key = key4([10, 244, 1, 5], [10, 244, 2, 7], 40000, 8080);
        let mut orig_dst = [0u8; 16];
        orig_dst[..4].copy_from_slice(&[10, 96, 0, 10]);
        FlowEvent {
            ts_ns: 1,
            key,
            orig_src: key.src,
            orig_dst,
            orig_sport: 40000,
            orig_dport: 80,
            ifindex: 7,
            tx_packets: 1,
            tx_bytes: 60,
            rx_packets: 0,
            rx_bytes: 0,
            kind,
            hook: FLOW_HOOK_FROM_CONTAINER,
            reason,
            tcp_flags: TCP_SYN,
            flags,
            pad: [0; 3],
        }
    }

    #[test]
    fn translated_flow_keeps_frontend_and_backend() {
        let rec =
            FlowRecord::from_event(&event(FLOW_KIND_NEW, 0, FLOW_FLAG_XLATE), 3, "node-a", 1000);
        assert_eq!(rec.verdict, "translated");
        assert_eq!(rec.kind, "new");
        assert_eq!(rec.dst, "10.244.2.7".parse::<IpAddr>().unwrap());
        assert_eq!(rec.orig_dst, Some("10.96.0.10".parse().unwrap()));
        assert_eq!(rec.orig_dport, Some(80));
        assert_eq!(rec.tcp_flags.as_deref(), Some("SYN"));
        assert_eq!(rec.hook, "from_container");
        assert_eq!(rec.nodes, vec!["node-a".to_string()]);
    }

    #[test]
    fn policy_drop_maps_to_policy_denied() {
        let rec = FlowRecord::from_event(&event(FLOW_KIND_DROP, DROP_POLICY as u8, 0), 1, "n", 0);
        assert_eq!(rec.verdict, "policy_denied");
        assert_eq!(rec.reason.as_deref(), Some("policy"));
        assert!(rec.orig_dst.is_none());
    }

    #[test]
    fn ipv6_addresses_decode() {
        let mut ev = event(FLOW_KIND_NEW, 0, 0);
        ev.key.family = 6;
        ev.key.src = "fd00:10:244::5".parse::<Ipv6Addr>().unwrap().octets();
        let rec = FlowRecord::from_event(&ev, 1, "n", 0);
        assert_eq!(rec.family, 6);
        assert_eq!(rec.src, "fd00:10:244::5".parse::<IpAddr>().unwrap());
    }

    #[test]
    fn edge_key_uses_pre_nat_source_and_frontend() {
        let key = key4([10, 1, 1, 9], [10, 244, 2, 7], 40000, 8080);
        let mut stat = FlowStat {
            first_ns: 0,
            last_ns: 0,
            tx_packets: 0,
            tx_bytes: 0,
            rx_packets: 0,
            rx_bytes: 0,
            orig_src: [0; 16],
            orig_dst: [0; 16],
            orig_sport: 40000,
            orig_dport: 443,
            hook: FLOW_HOOK_FROM_UPLINK,
            tcp_flags: 0,
            flags: FLOW_FLAG_XLATE,
            pad: 0,
        };
        stat.orig_src[..4].copy_from_slice(&[192, 168, 1, 20]);
        stat.orig_dst[..4].copy_from_slice(&[10, 1, 1, 119]);
        let edge = EdgeKey::from_track(&key, &stat);
        assert_eq!(edge.src, "192.168.1.20".parse::<IpAddr>().unwrap());
        assert_eq!(edge.orig_dst, Some("10.1.1.119".parse().unwrap()));
        assert_eq!(edge.orig_dport, Some(443));

        stat.flags = 0;
        let plain = EdgeKey::from_track(&key, &stat);
        assert_eq!(plain.src, "10.1.1.9".parse::<IpAddr>().unwrap());
        assert!(plain.orig_dst.is_none());
    }

    #[test]
    fn tcp_flag_names() {
        assert_eq!(tcp_flags_name(TCP_SYN | TCP_ACK), "SYN|ACK");
        assert_eq!(tcp_flags_name(TCP_RST), "RST");
        assert_eq!(proto_number("udp"), Some(17));
    }
}
