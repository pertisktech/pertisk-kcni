use aya_ebpf::{
    bindings::TC_ACT_OK,
    macros::map,
    maps::{
        lpm_trie::{Key, LpmTrie},
        Array, HashMap, LruHashMap, PerCpuArray,
    },
    programs::TcContext,
};
use pertisk_common::{
    ipv6_in_prefix, Addr6, BackendKey, BackendVal6, CtKey6, CtVal6, EndpointV6, NodeCfg6,
    PolicyAllowKey6, PolicyCidrVal, PolicyCtVal, PolicyEp, PolicyLpmData6, RemoteNode, ServiceKey6,
    ServiceVal, CT_FLAG_HAIRPIN, CT_FLAG_UPLINK, DROP_EXT, DROP_PARSE, DROP_POLICY, DROP_SERVICE,
    DROP_UNKNOWN_LOCAL, FLOW_HOOK_FROM_CONTAINER, FLOW_HOOK_FROM_OVERLAY, FLOW_HOOK_FROM_UPLINK,
    MAX_BACKENDS, POLICY_CIDR_ALLOW, POLICY_FLAG_EGRESS, POLICY_FLAG_INGRESS,
};

use crate::{bump_pass, encap_remote, load, policy_port_allows, redirect_local_mac};

const ETH_HDR_LEN: usize = 14;
const IPV6_HDR_LEN: usize = 40;
const IPV6_SRC_OFF: usize = ETH_HDR_LEN + 8;
const IPV6_DST_OFF: usize = ETH_HDR_LEN + 24;
const IPV6_NEXTHDR_OFF: usize = ETH_HDR_LEN + 6;
const IPPROTO_TCP: u8 = 6;
const IPPROTO_UDP: u8 = 17;
const IPPROTO_ICMPV6: u8 = 58;
const ICMPV6_ECHO: u8 = 128;
const ICMPV6_ECHOREPLY: u8 = 129;
const BPF_F_PSEUDO_HDR: u64 = 1 << 4;

#[map]
static ENDPOINTS6: HashMap<Addr6, EndpointV6> = HashMap::pinned(16384, 0);
#[map]
static NODECFG6: Array<NodeCfg6> = Array::pinned(1, 0);
#[map]
static ROUTES6: LpmTrie<[u8; 16], RemoteNode> = LpmTrie::pinned(1024, 0);
#[map]
static SERVICES6: HashMap<ServiceKey6, ServiceVal> = HashMap::pinned(1024, 0);
#[map]
static BACKENDS6: HashMap<BackendKey, BackendVal6> = HashMap::pinned(4096, 0);
#[map]
static CT_FWD6: LruHashMap<CtKey6, CtVal6> = LruHashMap::pinned(65536, 0);
#[map]
static CT_REV6: LruHashMap<CtKey6, CtVal6> = LruHashMap::pinned(65536, 0);
#[map]
static POLICY_EP6: HashMap<Addr6, PolicyEp> = HashMap::pinned(16384, 0);
#[map]
static POLICY_IN6: HashMap<PolicyAllowKey6, u32> = HashMap::pinned(65536, 0);
#[map]
static POLICY_EG6: HashMap<PolicyAllowKey6, u32> = HashMap::pinned(65536, 0);
#[map]
static POLICY_CIDR_IN6: LpmTrie<PolicyLpmData6, PolicyCidrVal> = LpmTrie::pinned(4096, 0);
#[map]
static POLICY_CIDR_EG6: LpmTrie<PolicyLpmData6, PolicyCidrVal> = LpmTrie::pinned(4096, 0);
#[map]
static POLICY_CT6: LruHashMap<CtKey6, PolicyCtVal> = LruHashMap::pinned(65536, 0);
#[map]
static IFACE_ADDR6: HashMap<u32, Addr6> = HashMap::pinned(64, 0);
#[map]
static NODE_IP6: HashMap<Addr6, u32> = HashMap::pinned(256, 0);

#[repr(C)]
#[derive(Clone, Copy)]
struct Scratch6 {
    ct_key: CtKey6,
    ct_val: CtVal6,
    svc_key: ServiceKey6,
    be_key: BackendKey,
    allow_key: PolicyAllowKey6,
    lpm: PolicyLpmData6,
    src: [u8; 16],
    dst: [u8; 16],
    backend_ip: [u8; 16],
    nat_old_ip: [u8; 16],
    nat_new_ip: [u8; 16],
    l4_off: u32,
    sport: u16,
    dport: u16,
    backend_port: u16,
    flags: u16,
    nat_old_port: u16,
    nat_new_port: u16,
    proto: u8,
    pad: u8,
    snat_ip: [u8; 16],
}

#[map]
static SCRATCH6: PerCpuArray<Scratch6> = PerCpuArray::with_max_entries(1, 0);

fn scratch6() -> Result<*mut Scratch6, u32> {
    SCRATCH6.get_ptr_mut(0).ok_or(DROP_PARSE)
}

fn ipv6_enabled() -> bool {
    NODECFG6.get(0).map(|c| c.enabled != 0).unwrap_or(false)
}

pub fn from_container(ctx: &TcContext) -> Result<i32, u32> {
    if !ipv6_enabled() {
        bump_pass();
        return Ok(TC_ACT_OK);
    }
    if is_ndp(ctx)? {
        bump_pass();
        return Ok(TC_ACT_OK);
    }
    let track = crate::flow::enabled();
    if track {
        crate::flow::capture(ctx);
    }
    reverse_nat6(ctx)?;
    enforce_policy6(ctx, false)?;
    service_nat6(ctx)?;
    enforce_policy6(ctx, true)?;
    if track {
        crate::flow::account(ctx, FLOW_HOOK_FROM_CONTAINER, crate::flow::ACCOUNT_ALL);
    }
    forward_ipv6(ctx, true)
}

pub fn to_container(ctx: &TcContext) -> Result<i32, u32> {
    if !ipv6_enabled() {
        bump_pass();
        return Ok(TC_ACT_OK);
    }
    if is_ndp(ctx)? {
        bump_pass();
        return Ok(TC_ACT_OK);
    }
    reverse_nat6(ctx)?;
    enforce_policy6(ctx, true)?;
    bump_pass();
    Ok(TC_ACT_OK)
}

pub fn from_overlay(ctx: &TcContext) -> Result<i32, u32> {
    if !ipv6_enabled() {
        bump_pass();
        return Ok(TC_ACT_OK);
    }
    let track = crate::flow::enabled();
    if track {
        crate::flow::capture(ctx);
    }
    reverse_nat6(ctx)?;
    enforce_policy6(ctx, true)?;
    if track {
        crate::flow::account(ctx, FLOW_HOOK_FROM_OVERLAY, crate::flow::ACCOUNT_EXISTING);
    }
    forward_ipv6(ctx, false)
}

pub fn to_uplink(ctx: &TcContext) -> Result<i32, u32> {
    if !ipv6_enabled() {
        bump_pass();
        return Ok(TC_ACT_OK);
    }
    if is_ndp(ctx)? {
        bump_pass();
        return Ok(TC_ACT_OK);
    }
    reverse_nat6(ctx)?;
    let dest = load::<[u8; 16]>(ctx, IPV6_DST_OFF)?;
    let key = Key::new(128, dest);
    if let Some(remote) = ROUTES6.get(&key) {
        if remote.underlay != 0 {
            return encap_remote(ctx, remote.underlay);
        }
    }
    bump_pass();
    Ok(TC_ACT_OK)
}

pub fn from_uplink(ctx: &TcContext) -> Result<i32, u32> {
    if !ipv6_enabled() {
        bump_pass();
        return Ok(TC_ACT_OK);
    }
    if is_ndp(ctx)? {
        bump_pass();
        return Ok(TC_ACT_OK);
    }
    reverse_nat6(ctx)?;
    let track = crate::flow::enabled();
    if track {
        crate::flow::capture(ctx);
    }
    service_nat_uplink6(ctx)?;
    if track {
        crate::flow::account(ctx, FLOW_HOOK_FROM_UPLINK, crate::flow::ACCOUNT_XLATE);
    }
    forward_ipv6(ctx, true)
}

fn is_ndp(ctx: &TcContext) -> Result<bool, u32> {
    let Ok((proto, l4_off)) = ipv6_l4(ctx) else {
        return Ok(false);
    };
    if proto != IPPROTO_ICMPV6 {
        return Ok(false);
    }
    let icmp_type = load::<u8>(ctx, l4_off)?;
    Ok(icmp_type >= 133 && icmp_type <= 137)
}

#[inline(never)]
fn ipv6_l4(ctx: &TcContext) -> Result<(u8, usize), u32> {
    let _ = load::<u8>(ctx, ETH_HDR_LEN)?;
    let mut next = load::<u8>(ctx, IPV6_NEXTHDR_OFF)?;
    let mut off = ETH_HDR_LEN + IPV6_HDR_LEN;
    let mut i = 0u8;
    while i < 4 {
        if next == IPPROTO_TCP || next == IPPROTO_UDP || next == IPPROTO_ICMPV6 || next == 59 {
            return Ok((next, off));
        }
        if next == 0 || next == 43 || next == 60 {
            next = load::<u8>(ctx, off)?;
            let hdrlen = load::<u8>(ctx, off + 1)? as usize;
            off = off.saturating_add((hdrlen + 1) * 8);
        } else if next == 44 {
            let frag = u16::from_be(load::<u16>(ctx, off + 2)?);
            if frag & 0xfff8 != 0 {
                return Err(DROP_EXT);
            }
            next = load::<u8>(ctx, off)?;
            off = off.saturating_add(8);
        } else {
            return Err(DROP_EXT);
        }
        i += 1;
    }
    Err(DROP_EXT)
}

fn addr_eq(a: *const u8, b: *const u8) -> bool {
    let mut i = 0usize;
    while i < 16 {
        let left = unsafe { *a.add(i) };
        let right = unsafe { *b.add(i) };
        if left != right {
            return false;
        }
        i += 1;
    }
    true
}

fn copy16(dst: *mut u8, src: *const u8) {
    let mut i = 0usize;
    while i < 16 {
        unsafe {
            *dst.add(i) = *src.add(i);
        }
        i += 1;
    }
}

fn hash32(p: *const u8) -> u32 {
    unsafe {
        u32::from_be_bytes([*p, *p.add(1), *p.add(2), *p.add(3)])
            ^ u32::from_be_bytes([*p.add(4), *p.add(5), *p.add(6), *p.add(7)])
            ^ u32::from_be_bytes([*p.add(8), *p.add(9), *p.add(10), *p.add(11)])
            ^ u32::from_be_bytes([*p.add(12), *p.add(13), *p.add(14), *p.add(15)])
    }
}

#[inline(never)]
fn parse_tuple6(ctx: &TcContext, scratch: *mut Scratch6) -> Result<(), u32> {
    let (proto, l4_off) = ipv6_l4(ctx)?;
    unsafe {
        (*scratch).pad = 0;
        (*scratch).proto = proto;
        (*scratch).flags = 0;
        (*scratch).l4_off = l4_off as u32;
        (*scratch).src = load::<[u8; 16]>(ctx, IPV6_SRC_OFF)?;
        (*scratch).dst = load::<[u8; 16]>(ctx, IPV6_DST_OFF)?;
        (*scratch).ct_key.pad = 0;
        (*scratch).ct_key.pad2 = 0;
    }
    if proto != IPPROTO_TCP && proto != IPPROTO_UDP && proto != IPPROTO_ICMPV6 {
        return Ok(());
    }
    if proto == IPPROTO_ICMPV6 {
        let icmp_type = load::<u8>(ctx, l4_off)?;
        if icmp_type != ICMPV6_ECHO && icmp_type != ICMPV6_ECHOREPLY {
            return Ok(());
        }
        let ident = u16::from_be(load::<u16>(ctx, l4_off + 4)?);
        unsafe {
            (*scratch).sport = ident;
            (*scratch).dport = ident;
            (*scratch).pad = 1;
        }
        return Ok(());
    }
    unsafe {
        (*scratch).sport = u16::from_be(load::<u16>(ctx, l4_off)?);
        (*scratch).dport = u16::from_be(load::<u16>(ctx, l4_off + 2)?);
        (*scratch).pad = 1;
    }
    Ok(())
}

fn fill_ct_key6(scratch: *mut Scratch6) {
    unsafe {
        copy16((*scratch).ct_key.src.as_mut_ptr(), (*scratch).src.as_ptr());
        copy16((*scratch).ct_key.dst.as_mut_ptr(), (*scratch).dst.as_ptr());
        (*scratch).ct_key.sport = (*scratch).sport;
        (*scratch).ct_key.dport = (*scratch).dport;
        (*scratch).ct_key.proto = (*scratch).proto;
        (*scratch).ct_key.pad = 0;
        (*scratch).ct_key.pad2 = 0;
    }
}

#[inline(never)]
fn service_nat6(ctx: &TcContext) -> Result<(), u32> {
    let scratch = scratch6()?;
    parse_tuple6(ctx, scratch)?;
    if unsafe { (*scratch).pad } == 0 {
        return Ok(());
    }
    fill_ct_key6(scratch);
    if let Some(ct) = unsafe { CT_FWD6.get(&(*scratch).ct_key) } {
        unsafe {
            copy16(
                (*scratch).ct_val.xlate_ip.as_mut_ptr(),
                ct.xlate_ip.as_ptr(),
            );
            (*scratch).ct_val.xlate_port = ct.xlate_port;
            (*scratch).flags = ct.flags;
        }
        apply_new_dnat6(ctx, scratch)?;
        if unsafe { (*scratch).flags } & CT_FLAG_HAIRPIN != 0 {
            if let Some(cfg) = NODECFG6.get(0) {
                unsafe {
                    copy16((*scratch).backend_ip.as_mut_ptr(), cfg.gateway.as_ptr());
                }
                apply_hairpin_snat6(ctx, scratch)?;
            }
        }
        return Ok(());
    }
    unsafe {
        copy16((*scratch).svc_key.vip.as_mut_ptr(), (*scratch).dst.as_ptr());
        (*scratch).svc_key.port = (*scratch).dport;
        (*scratch).svc_key.proto = (*scratch).proto;
        (*scratch).svc_key.pad = 0;
    }
    let Some(svc) = (unsafe { SERVICES6.get(&(*scratch).svc_key) }) else {
        return Ok(());
    };
    if svc.count == 0 {
        return Err(DROP_SERVICE);
    }
    let mut hash = hash32(unsafe { (*scratch).src.as_ptr() })
        ^ hash32(unsafe { (*scratch).dst.as_ptr() })
        ^ ((unsafe { (*scratch).sport } as u32) << 16)
        ^ (unsafe { (*scratch).dport } as u32);
    hash ^= hash >> 16;
    let max = if svc.count > MAX_BACKENDS {
        1
    } else {
        svc.count
    };
    unsafe {
        (*scratch).be_key.id = svc.id;
        (*scratch).be_key.slot = hash % max;
    }
    let backend = unsafe { BACKENDS6.get(&(*scratch).be_key) }.ok_or(DROP_SERVICE)?;
    unsafe {
        copy16((*scratch).backend_ip.as_mut_ptr(), backend.ip.as_ptr());
        (*scratch).backend_port = if (*scratch).proto == IPPROTO_ICMPV6 {
            (*scratch).dport
        } else {
            backend.port
        };
        copy16(
            (*scratch).ct_val.xlate_ip.as_mut_ptr(),
            (*scratch).backend_ip.as_ptr(),
        );
        (*scratch).ct_val.xlate_port = (*scratch).backend_port;
        (*scratch).flags = 0;
    }
    apply_new_dnat6(ctx, scratch)?;
    if addr_eq(unsafe { (*scratch).backend_ip.as_ptr() }, unsafe {
        (*scratch).src.as_ptr()
    }) {
        let gw = NODECFG6.get(0).ok_or(DROP_SERVICE)?;
        unsafe {
            copy16((*scratch).backend_ip.as_mut_ptr(), gw.gateway.as_ptr());
            (*scratch).flags = CT_FLAG_HAIRPIN;
        }
        apply_hairpin_snat6(ctx, scratch)?;
        unsafe {
            copy16(
                (*scratch).backend_ip.as_mut_ptr(),
                (*scratch).ct_val.xlate_ip.as_ptr(),
            );
        }
    }
    insert_service_ct6(scratch);
    Ok(())
}

#[inline(never)]
fn apply_new_dnat6(ctx: &TcContext, scratch: *mut Scratch6) -> Result<(), u32> {
    unsafe {
        copy16((*scratch).nat_old_ip.as_mut_ptr(), (*scratch).dst.as_ptr());
        copy16(
            (*scratch).nat_new_ip.as_mut_ptr(),
            (*scratch).ct_val.xlate_ip.as_ptr(),
        );
        (*scratch).nat_old_port = (*scratch).dport;
        (*scratch).nat_new_port = (*scratch).ct_val.xlate_port;
    }
    apply_nat6(ctx, scratch, true)
}

#[inline(never)]
fn apply_hairpin_snat6(ctx: &TcContext, scratch: *mut Scratch6) -> Result<(), u32> {
    unsafe {
        copy16((*scratch).nat_old_ip.as_mut_ptr(), (*scratch).src.as_ptr());
        copy16(
            (*scratch).nat_new_ip.as_mut_ptr(),
            (*scratch).backend_ip.as_ptr(),
        );
        (*scratch).nat_old_port = (*scratch).sport;
        (*scratch).nat_new_port = (*scratch).sport;
    }
    apply_nat6(ctx, scratch, false)
}

#[inline(never)]
fn insert_service_ct6(scratch: *mut Scratch6) {
    fill_ct_key6(scratch);
    unsafe {
        copy16(
            (*scratch).ct_val.xlate_ip.as_mut_ptr(),
            (*scratch).backend_ip.as_ptr(),
        );
        copy16(
            (*scratch).ct_val.client_ip.as_mut_ptr(),
            (*scratch).src.as_ptr(),
        );
        (*scratch).ct_val.xlate_port = (*scratch).backend_port;
        (*scratch).ct_val.client_port = (*scratch).sport;
        (*scratch).ct_val.flags = (*scratch).flags;
        (*scratch).ct_val.pad = 0;
    }
    let _ = CT_FWD6.insert(
        unsafe { &(*scratch).ct_key },
        unsafe { &(*scratch).ct_val },
        0,
    );
    unsafe {
        copy16(
            (*scratch).ct_key.src.as_mut_ptr(),
            (*scratch).backend_ip.as_ptr(),
        );
        if (*scratch).flags & CT_FLAG_UPLINK != 0 {
            copy16(
                (*scratch).ct_key.dst.as_mut_ptr(),
                (*scratch).snat_ip.as_ptr(),
            );
        } else if (*scratch).flags & CT_FLAG_HAIRPIN != 0 {
            if let Some(cfg) = NODECFG6.get(0) {
                copy16((*scratch).ct_key.dst.as_mut_ptr(), cfg.gateway.as_ptr());
            }
        } else {
            copy16((*scratch).ct_key.dst.as_mut_ptr(), (*scratch).src.as_ptr());
        }
        (*scratch).ct_key.sport = (*scratch).backend_port;
        (*scratch).ct_key.dport = (*scratch).sport;
        copy16(
            (*scratch).ct_val.xlate_ip.as_mut_ptr(),
            (*scratch).dst.as_ptr(),
        );
        (*scratch).ct_val.xlate_port = (*scratch).dport;
    }
    let _ = CT_REV6.insert(
        unsafe { &(*scratch).ct_key },
        unsafe { &(*scratch).ct_val },
        0,
    );
}

#[inline(never)]
fn reverse_nat6(ctx: &TcContext) -> Result<(), u32> {
    let scratch = scratch6()?;
    parse_tuple6(ctx, scratch)?;
    if unsafe { (*scratch).pad } == 0 {
        return Ok(());
    }
    fill_ct_key6(scratch);
    let Some(ct) = (unsafe { CT_REV6.get(&(*scratch).ct_key) }) else {
        return Ok(());
    };
    unsafe {
        copy16(
            (*scratch).ct_val.xlate_ip.as_mut_ptr(),
            ct.xlate_ip.as_ptr(),
        );
        copy16(
            (*scratch).ct_val.client_ip.as_mut_ptr(),
            ct.client_ip.as_ptr(),
        );
        (*scratch).ct_val.xlate_port = ct.xlate_port;
        (*scratch).ct_val.client_port = ct.client_port;
        (*scratch).flags = ct.flags;
        copy16((*scratch).nat_old_ip.as_mut_ptr(), (*scratch).src.as_ptr());
        copy16(
            (*scratch).nat_new_ip.as_mut_ptr(),
            (*scratch).ct_val.xlate_ip.as_ptr(),
        );
        (*scratch).nat_old_port = (*scratch).sport;
        (*scratch).nat_new_port = (*scratch).ct_val.xlate_port;
    }
    apply_nat6(ctx, scratch, false)?;
    if unsafe { (*scratch).flags } & (CT_FLAG_HAIRPIN | CT_FLAG_UPLINK) != 0 {
        unsafe {
            copy16((*scratch).nat_old_ip.as_mut_ptr(), (*scratch).dst.as_ptr());
            copy16(
                (*scratch).nat_new_ip.as_mut_ptr(),
                (*scratch).ct_val.client_ip.as_ptr(),
            );
            (*scratch).nat_old_port = (*scratch).dport;
            (*scratch).nat_new_port = (*scratch).ct_val.client_port;
        }
        apply_nat6(ctx, scratch, true)?;
    }
    Ok(())
}

#[inline(never)]
fn service_nat_uplink6(ctx: &TcContext) -> Result<(), u32> {
    let scratch = scratch6()?;
    parse_tuple6(ctx, scratch)?;
    if unsafe { (*scratch).pad } == 0 {
        return Ok(());
    }
    fill_ct_key6(scratch);
    if let Some(ct) = unsafe { CT_FWD6.get(&(*scratch).ct_key) } {
        unsafe {
            copy16(
                (*scratch).ct_val.xlate_ip.as_mut_ptr(),
                ct.xlate_ip.as_ptr(),
            );
            (*scratch).ct_val.xlate_port = ct.xlate_port;
            (*scratch).flags = ct.flags;
        }
        apply_new_dnat6(ctx, scratch)?;
        if unsafe { (*scratch).flags } & CT_FLAG_UPLINK != 0 {
            apply_uplink_snat6(ctx, scratch)?;
        }
        return Ok(());
    }
    unsafe {
        copy16((*scratch).svc_key.vip.as_mut_ptr(), (*scratch).dst.as_ptr());
        (*scratch).svc_key.port = (*scratch).dport;
        (*scratch).svc_key.proto = (*scratch).proto;
        (*scratch).svc_key.pad = 0;
    }
    let Some(svc) = (unsafe { SERVICES6.get(&(*scratch).svc_key) }) else {
        return Ok(());
    };
    if svc.count == 0 {
        return Err(DROP_SERVICE);
    }
    let mut hash = hash32(unsafe { (*scratch).src.as_ptr() })
        ^ hash32(unsafe { (*scratch).dst.as_ptr() })
        ^ ((unsafe { (*scratch).sport } as u32) << 16)
        ^ (unsafe { (*scratch).dport } as u32);
    hash ^= hash >> 16;
    let max = if svc.count > MAX_BACKENDS {
        1
    } else {
        svc.count
    };
    unsafe {
        (*scratch).be_key.id = svc.id;
        (*scratch).be_key.slot = hash % max;
    }
    let backend = unsafe { BACKENDS6.get(&(*scratch).be_key) }.ok_or(DROP_SERVICE)?;
    unsafe {
        copy16((*scratch).backend_ip.as_mut_ptr(), backend.ip.as_ptr());
        (*scratch).backend_port = if (*scratch).proto == IPPROTO_ICMPV6 {
            (*scratch).dport
        } else {
            backend.port
        };
        copy16(
            (*scratch).ct_val.xlate_ip.as_mut_ptr(),
            (*scratch).backend_ip.as_ptr(),
        );
        (*scratch).ct_val.xlate_port = (*scratch).backend_port;
    }
    // Same martian-source rule as IPv4: a local hostNetwork backend keeps the
    // client source and `to_uplink` reverse NATs the reply.
    let ifindex = crate::skb_ifindex(ctx);
    let local = addr_eq(unsafe { (*scratch).backend_ip.as_ptr() }, unsafe {
        (*scratch).dst.as_ptr()
    }) || unsafe { IFACE_ADDR6.get(&ifindex) }
        .map(|snat| addr_eq(snat.0.as_ptr(), unsafe { (*scratch).backend_ip.as_ptr() }))
        .unwrap_or(false);
    unsafe {
        (*scratch).flags = if local { 0 } else { CT_FLAG_UPLINK };
    }
    apply_new_dnat6(ctx, scratch)?;
    if !local {
        apply_uplink_snat6(ctx, scratch)?;
    }
    insert_service_ct6(scratch);
    Ok(())
}

#[inline(never)]
fn apply_uplink_snat6(ctx: &TcContext, scratch: *mut Scratch6) -> Result<(), u32> {
    let ifindex = crate::skb_ifindex(ctx);
    let Some(snat) = (unsafe { IFACE_ADDR6.get(&ifindex) }) else {
        return Err(DROP_SERVICE);
    };
    unsafe {
        copy16((*scratch).snat_ip.as_mut_ptr(), snat.0.as_ptr());
        (*scratch).flags |= CT_FLAG_UPLINK;
        copy16((*scratch).nat_old_ip.as_mut_ptr(), (*scratch).src.as_ptr());
        copy16(
            (*scratch).nat_new_ip.as_mut_ptr(),
            (*scratch).snat_ip.as_ptr(),
        );
        (*scratch).nat_old_port = (*scratch).sport;
        (*scratch).nat_new_port = (*scratch).sport;
        copy16(
            (*scratch).backend_ip.as_mut_ptr(),
            (*scratch).ct_val.xlate_ip.as_ptr(),
        );
    }
    apply_nat6(ctx, scratch, false)
}

#[inline(never)]
fn apply_nat6(ctx: &TcContext, scratch: *mut Scratch6, dnat: bool) -> Result<(), u32> {
    let proto = unsafe { (*scratch).proto };
    let l4_off = unsafe { (*scratch).l4_off } as usize;
    if !addr_eq(unsafe { (*scratch).nat_old_ip.as_ptr() }, unsafe {
        (*scratch).nat_new_ip.as_ptr()
    }) {
        rewrite_ip6(ctx, scratch, dnat, proto, l4_off)?;
    }
    if proto != IPPROTO_ICMPV6
        && unsafe { (*scratch).nat_old_port } != unsafe { (*scratch).nat_new_port }
    {
        rewrite_port6(ctx, scratch, dnat, proto, l4_off)?;
    }
    Ok(())
}

#[inline(never)]
fn rewrite_ip6(
    ctx: &TcContext,
    scratch: *mut Scratch6,
    dnat: bool,
    proto: u8,
    l4_off: usize,
) -> Result<(), u32> {
    let offset = if dnat { IPV6_DST_OFF } else { IPV6_SRC_OFF };
    let csum_off = match proto {
        IPPROTO_TCP => l4_off + 16,
        IPPROTO_UDP => l4_off + 6,
        IPPROTO_ICMPV6 => l4_off + 2,
        _ => 0,
    };
    if csum_off != 0 {
        let mut i = 0usize;
        while i < 4 {
            let old = unsafe {
                u32::from_ne_bytes([
                    *(*scratch).nat_old_ip.as_ptr().add(i * 4),
                    *(*scratch).nat_old_ip.as_ptr().add(i * 4 + 1),
                    *(*scratch).nat_old_ip.as_ptr().add(i * 4 + 2),
                    *(*scratch).nat_old_ip.as_ptr().add(i * 4 + 3),
                ])
            };
            let new = unsafe {
                u32::from_ne_bytes([
                    *(*scratch).nat_new_ip.as_ptr().add(i * 4),
                    *(*scratch).nat_new_ip.as_ptr().add(i * 4 + 1),
                    *(*scratch).nat_new_ip.as_ptr().add(i * 4 + 2),
                    *(*scratch).nat_new_ip.as_ptr().add(i * 4 + 3),
                ])
            };
            let _ = ctx.l4_csum_replace(csum_off, old as u64, new as u64, 4 | BPF_F_PSEUDO_HDR);
            i += 1;
        }
    }
    let new_ip = unsafe { (*scratch).nat_new_ip };
    ctx.store(offset, &new_ip, 0).map_err(|_| DROP_PARSE)?;
    Ok(())
}

#[inline(never)]
fn rewrite_port6(
    ctx: &TcContext,
    scratch: *mut Scratch6,
    dnat: bool,
    proto: u8,
    l4_off: usize,
) -> Result<(), u32> {
    let offset = if dnat { l4_off + 2 } else { l4_off };
    let csum_off = match proto {
        IPPROTO_TCP => l4_off + 16,
        IPPROTO_UDP => l4_off + 6,
        _ => 0,
    };
    let old_port = unsafe { (*scratch).nat_old_port };
    let new_port = unsafe { (*scratch).nat_new_port };
    if csum_off != 0 {
        let _ = ctx.l4_csum_replace(
            csum_off,
            u16::to_be(old_port) as u64,
            u16::to_be(new_port) as u64,
            2,
        );
    }
    ctx.store(offset, &new_port.to_be_bytes(), 0)
        .map_err(|_| DROP_PARSE)?;
    Ok(())
}

#[inline(never)]
fn forward_ipv6(ctx: &TcContext, allow_overlay: bool) -> Result<i32, u32> {
    let dest = load::<[u8; 16]>(ctx, IPV6_DST_OFF)?;
    if let Some(ep) = unsafe { ENDPOINTS6.get(&Addr6(dest)) } {
        return redirect_local_mac(ctx, ep.ifindex, ep.pod_mac);
    }
    if allow_overlay {
        let key = Key::new(128, dest);
        if let Some(remote) = ROUTES6.get(&key) {
            return encap_remote(ctx, remote.underlay);
        }
        if let Some(underlay) = unsafe { NODE_IP6.get(&Addr6(dest)) } {
            let local = crate::local_snat_ip();
            if *underlay != 0 && *underlay != local {
                return encap_remote(ctx, *underlay);
            }
        }
    }
    if let Some(cfg) = NODECFG6.get(0) {
        if dest != cfg.gateway && ipv6_in_prefix(dest, cfg.network, cfg.prefix) {
            return Err(DROP_UNKNOWN_LOCAL);
        }
        if !allow_overlay && ipv6_in_prefix(dest, cfg.cluster_network, cfg.cluster_prefix) {
            return Err(DROP_UNKNOWN_LOCAL);
        }
    }
    crate::pass_to_stack(ctx)
}

#[inline(never)]
fn enforce_policy6(ctx: &TcContext, ingress: bool) -> Result<(), u32> {
    let scratch = scratch6()?;
    parse_tuple6(ctx, scratch)?;
    unsafe {
        (*scratch).src = load::<[u8; 16]>(ctx, IPV6_SRC_OFF)?;
        (*scratch).dst = load::<[u8; 16]>(ctx, IPV6_DST_OFF)?;
    }
    let owner = if ingress {
        unsafe { Addr6((*scratch).dst) }
    } else {
        unsafe { Addr6((*scratch).src) }
    };
    let flags = match unsafe { POLICY_EP6.get(&owner) } {
        Some(ep) => ep.flags,
        None => return Ok(()),
    };
    let needed = if ingress {
        POLICY_FLAG_INGRESS
    } else {
        POLICY_FLAG_EGRESS
    };
    if flags & needed == 0 {
        return Ok(());
    }
    fill_ct_key6(scratch);
    if unsafe { POLICY_CT6.get(&(*scratch).ct_key) }.is_some() {
        return Ok(());
    }
    if policy_match6(scratch, ingress) {
        remember_policy6(scratch);
        crate::bump_policy_allow();
        return Ok(());
    }
    Err(DROP_POLICY)
}

#[inline(never)]
fn policy_match6(scratch: *mut Scratch6, ingress: bool) -> bool {
    let proto = unsafe { (*scratch).proto };
    let port = if unsafe { (*scratch).pad } == 0 {
        0
    } else {
        unsafe { (*scratch).dport }
    };
    if allow_exact6(scratch, ingress, 0, 0)
        || allow_exact6(scratch, ingress, 0, proto)
        || allow_exact6(scratch, ingress, port, proto)
        || allow_exact6(scratch, ingress, port, 0)
    {
        return true;
    }
    unsafe {
        if ingress {
            copy16((*scratch).lpm.owner.as_mut_ptr(), (*scratch).dst.as_ptr());
            copy16((*scratch).lpm.addr.as_mut_ptr(), (*scratch).src.as_ptr());
        } else {
            copy16((*scratch).lpm.owner.as_mut_ptr(), (*scratch).src.as_ptr());
            copy16((*scratch).lpm.addr.as_mut_ptr(), (*scratch).dst.as_ptr());
        }
    }
    let key = Key::new(256, unsafe { (*scratch).lpm });
    let found = if ingress {
        POLICY_CIDR_IN6.get(&key)
    } else {
        POLICY_CIDR_EG6.get(&key)
    };
    let Some(val) = found else {
        return false;
    };
    if val.action != POLICY_CIDR_ALLOW {
        return false;
    }
    if val.rule_id == 0 {
        return true;
    }
    policy_port_allows(val.rule_id, port, proto)
}

#[inline(never)]
fn allow_exact6(scratch: *mut Scratch6, ingress: bool, port: u16, proto: u8) -> bool {
    unsafe {
        if ingress {
            copy16(
                (*scratch).allow_key.owner.as_mut_ptr(),
                (*scratch).dst.as_ptr(),
            );
            copy16(
                (*scratch).allow_key.peer.as_mut_ptr(),
                (*scratch).src.as_ptr(),
            );
        } else {
            copy16(
                (*scratch).allow_key.owner.as_mut_ptr(),
                (*scratch).src.as_ptr(),
            );
            copy16(
                (*scratch).allow_key.peer.as_mut_ptr(),
                (*scratch).dst.as_ptr(),
            );
        }
        (*scratch).allow_key.port = port;
        (*scratch).allow_key.proto = proto;
        (*scratch).allow_key.pad = 0;
    }
    if ingress {
        unsafe { POLICY_IN6.get(&(*scratch).allow_key) }.is_some()
    } else {
        unsafe { POLICY_EG6.get(&(*scratch).allow_key) }.is_some()
    }
}

#[inline(never)]
fn remember_policy6(scratch: *mut Scratch6) {
    let allowed = PolicyCtVal {
        allowed: 1,
        pad: [0; 7],
    };
    fill_ct_key6(scratch);
    let _ = POLICY_CT6.insert(unsafe { &(*scratch).ct_key }, &allowed, 0);
    unsafe {
        copy16((*scratch).ct_key.src.as_mut_ptr(), (*scratch).dst.as_ptr());
        copy16((*scratch).ct_key.dst.as_mut_ptr(), (*scratch).src.as_ptr());
        (*scratch).ct_key.sport = (*scratch).dport;
        (*scratch).ct_key.dport = (*scratch).sport;
    }
    let _ = POLICY_CT6.insert(unsafe { &(*scratch).ct_key }, &allowed, 0);
}
