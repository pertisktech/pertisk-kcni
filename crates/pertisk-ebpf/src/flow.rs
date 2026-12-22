//! Flow tracking. Every entry point checks `enabled()` first, so with flows off
//! the datapath pays one array lookup per packet and nothing else.

use aya_ebpf::{
    bindings::__sk_buff,
    helpers::bpf_ktime_get_ns,
    macros::map,
    maps::{Array, LruHashMap, PerCpuArray, RingBuf},
    programs::TcContext,
    EbpfContext,
};
use pertisk_common::{
    FlowEvent, FlowKey, FlowStat, FLOW_CFG_ENABLED, FLOW_FLAG_CLOSED, FLOW_FLAG_REPLY_ONLY,
    FLOW_FLAG_XLATE, FLOW_KIND_CLOSE, FLOW_KIND_DROP, FLOW_KIND_NEW, FLOW_RING_BYTES,
    FLOW_TRACK_MAX,
};

use crate::load;

const ETH_HDR_LEN: usize = 14;
const ETH_P_IP: u16 = 0x0800;
const ETH_P_IPV6: u16 = 0x86dd;
const TCP_FIN: u8 = 0x01;
const TCP_SYN: u8 = 0x02;
const TCP_RST: u8 = 0x04;
const TCP_ACK: u8 = 0x10;
const HINT_GUESS: u8 = 0;
const HINT_FORWARD: u8 = 1;
const HINT_REPLY: u8 = 2;

#[map]
static FLOW_CFG: Array<u32> = Array::pinned(1, 0);

#[map]
static FLOW_TRACK: LruHashMap<FlowKey, FlowStat> = LruHashMap::pinned(FLOW_TRACK_MAX, 0);

#[map]
static FLOWS: RingBuf = RingBuf::pinned(FLOW_RING_BYTES, 0);

#[repr(C)]
#[derive(Clone, Copy)]
struct FlowScratch {
    /// Tuple before this program's NAT.
    raw: FlowKey,
    /// Tuple after NAT.
    post: FlowKey,
    /// Reverse of `raw`, the key a reply would match.
    rev: FlowKey,
    stat: FlowStat,
    event: FlowEvent,
    tcp_flags: u8,
    hint: u8,
    valid: u8,
    pad: u8,
}

#[map]
static FLOW_SCRATCH: PerCpuArray<FlowScratch> = PerCpuArray::with_max_entries(1, 0);

#[inline(always)]
pub(crate) fn enabled() -> bool {
    match FLOW_CFG.get(0) {
        Some(cfg) => *cfg & FLOW_CFG_ENABLED != 0,
        None => false,
    }
}

/// Record the pre-NAT tuple. Call before any translation in the program.
#[inline(never)]
pub(crate) fn capture(ctx: &TcContext) {
    let Some(s) = FLOW_SCRATCH.get_ptr_mut(0) else {
        return;
    };
    let ok = unsafe { read_tuple(ctx, &mut (*s).raw, s) };
    unsafe {
        (*s).valid = ok as u8;
    }
}

/// Create entries for every packet (Pod egress).
pub(crate) const ACCOUNT_ALL: u8 = 0;
/// Create entries only for translated packets; otherwise just update existing
/// ones (uplink, so node-to-node control traffic is not tracked).
pub(crate) const ACCOUNT_XLATE: u8 = 1;
/// Only update existing entries (replies arriving over the overlay).
pub(crate) const ACCOUNT_EXISTING: u8 = 2;

/// Account the packet after NAT according to `mode`.
#[inline(never)]
pub(crate) fn account(ctx: &TcContext, hook: u8, mode: u8) {
    let Some(s) = FLOW_SCRATCH.get_ptr_mut(0) else {
        return;
    };
    unsafe {
        if (*s).valid == 0 {
            return;
        }
        (*s).valid = 0;
        if !read_tuple(ctx, &mut (*s).post, s) {
            return;
        }
    }
    let translated = unsafe { !same_tuple(&(*s).raw, &(*s).post) };
    let create = mode == ACCOUNT_ALL || (mode == ACCOUNT_XLATE && translated);
    let now = unsafe { bpf_ktime_get_ns() };
    let len = skb_len(ctx);
    let tcp = unsafe { (*s).tcp_flags };
    unsafe { (*s).event.hook = hook };

    if let Some(st) = FLOW_TRACK.get_ptr_mut(unsafe { &(*s).post }) {
        unsafe { update(st, now, len, tcp, true) };
        maybe_close(ctx, s, unsafe { &(*s).post }, st, tcp);
        return;
    }
    unsafe { reverse(&(*s).raw, &mut (*s).rev) };
    if let Some(st) = FLOW_TRACK.get_ptr_mut(unsafe { &(*s).rev }) {
        unsafe { update(st, now, len, tcp, false) };
        maybe_close(ctx, s, unsafe { &(*s).rev }, st, tcp);
        return;
    }
    if !create {
        return;
    }

    let hint = unsafe { (*s).hint };
    let reply =
        hint == HINT_REPLY || (hint == HINT_GUESS && unsafe { (*s).raw.sport < (*s).raw.dport });
    unsafe {
        let st = &mut (*s).stat;
        st.first_ns = now;
        st.last_ns = now;
        st.tx_packets = 0;
        st.tx_bytes = 0;
        st.rx_packets = 0;
        st.rx_bytes = 0;
        st.orig_src = [0; 16];
        st.orig_dst = [0; 16];
        st.orig_sport = 0;
        st.orig_dport = 0;
        st.hook = hook;
        st.tcp_flags = tcp;
        st.flags = 0;
        st.pad = 0;
        if reply {
            st.rx_packets = 1;
            st.rx_bytes = len;
            st.flags = FLOW_FLAG_REPLY_ONLY;
        } else {
            st.tx_packets = 1;
            st.tx_bytes = len;
            if translated {
                st.orig_src = (*s).raw.src;
                st.orig_dst = (*s).raw.dst;
                st.orig_sport = (*s).raw.sport;
                st.orig_dport = (*s).raw.dport;
                st.flags = FLOW_FLAG_XLATE;
            }
        }
        if tcp & (TCP_FIN | TCP_RST) != 0 {
            st.flags |= FLOW_FLAG_CLOSED;
        }
    }
    let key: *const FlowKey = if reply {
        unsafe { &(*s).rev }
    } else {
        unsafe { &(*s).post }
    };
    unsafe {
        let _ = FLOW_TRACK.insert(&*key, &(*s).stat, 0);
        (*s).event.kind = FLOW_KIND_NEW;
        (*s).event.reason = 0;
        (*s).event.ts_ns = now;
        emit(ctx, s, key, &(*s).stat);
    }
}

/// Emit a drop event for the current packet. Non-L4 packets are skipped.
#[inline(never)]
pub(crate) fn emit_drop(ctx: &TcContext, reason: u32, hook: u8) {
    if !enabled() {
        return;
    }
    let Some(s) = FLOW_SCRATCH.get_ptr_mut(0) else {
        return;
    };
    unsafe {
        if !read_tuple(ctx, &mut (*s).post, s) {
            return;
        }
        let st = &mut (*s).stat;
        st.first_ns = 0;
        st.last_ns = 0;
        st.tx_packets = 1;
        st.tx_bytes = skb_len(ctx);
        st.rx_packets = 0;
        st.rx_bytes = 0;
        st.orig_src = [0; 16];
        st.orig_dst = [0; 16];
        st.orig_sport = 0;
        st.orig_dport = 0;
        st.hook = hook;
        st.tcp_flags = (*s).tcp_flags;
        st.flags = 0;
        st.pad = 0;
        (*s).event.kind = FLOW_KIND_DROP;
        (*s).event.hook = hook;
        (*s).event.reason = reason as u8;
        (*s).event.ts_ns = bpf_ktime_get_ns();
        emit(ctx, s, &(*s).post, &(*s).stat);
    }
}

#[inline(always)]
unsafe fn update(st: *mut FlowStat, now: u64, len: u64, tcp: u8, forward: bool) {
    (*st).last_ns = now;
    (*st).tcp_flags |= tcp;
    if forward {
        (*st).tx_packets += 1;
        (*st).tx_bytes += len;
    } else {
        (*st).rx_packets += 1;
        (*st).rx_bytes += len;
    }
}

// BPF calls pass at most five arguments in registers; keep every non-inlined
// helper at or below that and stage the rest in the scratch event.
#[inline(never)]
fn maybe_close(
    ctx: &TcContext,
    s: *mut FlowScratch,
    key: *const FlowKey,
    st: *mut FlowStat,
    tcp: u8,
) {
    if tcp & (TCP_FIN | TCP_RST) == 0 {
        return;
    }
    unsafe {
        if (*st).flags & FLOW_FLAG_CLOSED != 0 {
            return;
        }
        (*st).flags |= FLOW_FLAG_CLOSED;
        (*s).event.kind = FLOW_KIND_CLOSE;
        (*s).event.reason = 0;
        (*s).event.ts_ns = (*st).last_ns;
        emit(ctx, s, key, st);
    }
}

/// Publish `(*s).event`. The caller sets `ts_ns`, `kind`, `hook` and `reason`.
#[inline(never)]
unsafe fn emit(ctx: &TcContext, s: *mut FlowScratch, key: *const FlowKey, st: *const FlowStat) {
    let ev = &mut (*s).event;
    ev.key.src = (*key).src;
    ev.key.dst = (*key).dst;
    ev.key.sport = (*key).sport;
    ev.key.dport = (*key).dport;
    ev.key.proto = (*key).proto;
    ev.key.family = (*key).family;
    ev.key.pad = 0;
    ev.orig_src = (*st).orig_src;
    ev.orig_dst = (*st).orig_dst;
    ev.orig_sport = (*st).orig_sport;
    ev.orig_dport = (*st).orig_dport;
    ev.ifindex = skb_ifindex(ctx);
    ev.tx_packets = (*st).tx_packets;
    ev.tx_bytes = (*st).tx_bytes;
    ev.rx_packets = (*st).rx_packets;
    ev.rx_bytes = (*st).rx_bytes;
    ev.tcp_flags = (*st).tcp_flags;
    ev.flags = (*st).flags;
    ev.pad = [0; 3];
    let _ = FLOWS.output(&(*s).event, 0);
}

/// Parse the L3/L4 tuple into `key`; sets the TCP flags and direction hint in `s`.
#[inline(never)]
unsafe fn read_tuple(ctx: &TcContext, key: *mut FlowKey, s: *mut FlowScratch) -> bool {
    let Ok(eth) = load::<u16>(ctx, 12) else {
        return false;
    };
    let eth = u16::from_be(eth);
    (*key).src = [0; 16];
    (*key).dst = [0; 16];
    (*key).pad = 0;
    (*s).tcp_flags = 0;
    (*s).hint = HINT_GUESS;
    let proto;
    let l4;
    if eth == ETH_P_IP {
        let Ok(p) = load::<u8>(ctx, ETH_HDR_LEN + 9) else {
            return false;
        };
        let Ok(src) = load::<[u8; 4]>(ctx, ETH_HDR_LEN + 12) else {
            return false;
        };
        let Ok(dst) = load::<[u8; 4]>(ctx, ETH_HDR_LEN + 16) else {
            return false;
        };
        (*key).src[0] = src[0];
        (*key).src[1] = src[1];
        (*key).src[2] = src[2];
        (*key).src[3] = src[3];
        (*key).dst[0] = dst[0];
        (*key).dst[1] = dst[1];
        (*key).dst[2] = dst[2];
        (*key).dst[3] = dst[3];
        (*key).family = 4;
        proto = p;
        l4 = ETH_HDR_LEN + 20;
    } else if eth == ETH_P_IPV6 {
        let Ok(p) = load::<u8>(ctx, ETH_HDR_LEN + 6) else {
            return false;
        };
        let Ok(src) = load::<[u8; 16]>(ctx, ETH_HDR_LEN + 8) else {
            return false;
        };
        let Ok(dst) = load::<[u8; 16]>(ctx, ETH_HDR_LEN + 24) else {
            return false;
        };
        (*key).src = src;
        (*key).dst = dst;
        (*key).family = 6;
        proto = p;
        l4 = ETH_HDR_LEN + 40;
    } else {
        return false;
    }
    (*key).proto = proto;
    if proto == 6 || proto == 17 {
        let Ok(sport) = load::<u16>(ctx, l4) else {
            return false;
        };
        let Ok(dport) = load::<u16>(ctx, l4 + 2) else {
            return false;
        };
        (*key).sport = u16::from_be(sport);
        (*key).dport = u16::from_be(dport);
        if proto == 6 {
            let flags = load::<u8>(ctx, l4 + 13).unwrap_or(0);
            (*s).tcp_flags = flags;
            if flags & TCP_SYN != 0 {
                (*s).hint = if flags & TCP_ACK != 0 {
                    HINT_REPLY
                } else {
                    HINT_FORWARD
                };
            }
        }
        return true;
    }
    if proto == 1 || proto == 58 {
        let Ok(icmp_type) = load::<u8>(ctx, l4) else {
            return false;
        };
        let Ok(ident) = load::<u16>(ctx, l4 + 4) else {
            return false;
        };
        let ident = u16::from_be(ident);
        (*key).sport = ident;
        (*key).dport = ident;
        if icmp_type == 8 || icmp_type == 128 {
            (*s).hint = HINT_FORWARD;
            return true;
        }
        if icmp_type == 0 || icmp_type == 129 {
            (*s).hint = HINT_REPLY;
            return true;
        }
        return false;
    }
    false
}

#[inline(always)]
unsafe fn reverse(from: *const FlowKey, to: *mut FlowKey) {
    (*to).src = (*from).dst;
    (*to).dst = (*from).src;
    (*to).sport = (*from).dport;
    (*to).dport = (*from).sport;
    (*to).proto = (*from).proto;
    (*to).family = (*from).family;
    (*to).pad = 0;
}

#[inline(never)]
unsafe fn same_tuple(a: *const FlowKey, b: *const FlowKey) -> bool {
    if (*a).sport != (*b).sport || (*a).dport != (*b).dport {
        return false;
    }
    let mut i = 0usize;
    while i < 16 {
        if (*a).src[i] != (*b).src[i] || (*a).dst[i] != (*b).dst[i] {
            return false;
        }
        i += 1;
    }
    true
}

#[inline(always)]
fn skb_len(ctx: &TcContext) -> u64 {
    let skb = ctx.as_ptr() as *const __sk_buff;
    unsafe { (*skb).len as u64 }
}

#[inline(always)]
fn skb_ifindex(ctx: &TcContext) -> u32 {
    let skb = ctx.as_ptr() as *const __sk_buff;
    unsafe { (*skb).ifindex }
}
