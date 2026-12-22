#![no_std]
#![no_main]

mod flow;
mod ipv6;

use aya_ebpf::{
    bindings::{__sk_buff, bpf_tunnel_key, TC_ACT_OK, TC_ACT_REDIRECT, TC_ACT_SHOT},
    helpers::{bpf_redirect, bpf_redirect_peer, bpf_skb_change_type, bpf_skb_set_tunnel_key},
    macros::{classifier, map},
    maps::{
        lpm_trie::{Key, LpmTrie},
        Array, HashMap, LruHashMap, PerCpuArray, RingBuf,
    },
    programs::TcContext,
    EbpfContext,
};
use pertisk_common::{
    ipv4_bits, ipv4_in_prefix, ipv4_lpm_data, BackendKey, BackendVal, CtKey, CtVal, DropEvent,
    EndpointV4, NodeCfg, PolicyAllowKey, PolicyCidrVal, PolicyCtVal, PolicyEp, PolicyLpmData,
    PolicyPortKey, RemoteNode, ServiceKey, ServiceVal, CT_FLAG_HAIRPIN, CT_FLAG_UPLINK, DROP_MASQ,
    DROP_PARSE, DROP_POLICY, DROP_REDIRECT, DROP_SERVICE, DROP_TUNNEL, DROP_UNKNOWN_LOCAL,
    EVENT_RING_BYTES, FLOW_HOOK_FROM_CONTAINER, FLOW_HOOK_FROM_OVERLAY, FLOW_HOOK_FROM_UPLINK,
    FLOW_HOOK_TO_CONTAINER, FLOW_HOOK_TO_UPLINK, MAP_ABI_VERSION, MASQ_CT_MAX, MAX_BACKENDS,
    POLICY_CIDR_ALLOW, POLICY_FLAG_EGRESS, POLICY_FLAG_INGRESS,
};

const ETH_HDR_LEN: usize = 14;
const IPV4_HDR_LEN: usize = 20;
const IPV4_DST_OFF: usize = ETH_HDR_LEN + 16;
const IPV4_SRC_OFF: usize = ETH_HDR_LEN + 12;
const IPV4_CSUM_OFF: usize = ETH_HDR_LEN + 10;
const ETH_P_IP: u16 = 0x0800;
const ETH_P_IPV6: u16 = 0x86dd;
const ETH_P_ARP: u16 = 0x0806;
const IPPROTO_ICMP: u8 = 1;
const IPPROTO_TCP: u8 = 6;
const IPPROTO_UDP: u8 = 17;
const ICMP_ECHO: u8 = 8;
const ICMP_ECHOREPLY: u8 = 0;
const BPF_F_PSEUDO_HDR: u64 = 1 << 4;
const PACKET_HOST: u32 = 0;

#[map]
static ABI: Array<u32> = Array::pinned(1, 0);

#[map]
static PASS_COUNT: Array<u64> = Array::pinned(1, 0);

#[map]
static DROP_COUNT: Array<u64> = Array::pinned(8, 0);

#[map]
static ENDPOINTS: HashMap<u32, EndpointV4> = HashMap::pinned(16384, 0);

#[map]
static NODECFG: Array<NodeCfg> = Array::pinned(1, 0);

#[map]
static ROUTES: LpmTrie<u32, RemoteNode> = LpmTrie::pinned(1024, 0);

#[map]
static SERVICES: HashMap<ServiceKey, ServiceVal> = HashMap::pinned(1024, 0);

#[map]
static BACKENDS: HashMap<BackendKey, BackendVal> = HashMap::pinned(4096, 0);

#[map]
static CT_FWD: LruHashMap<CtKey, CtVal> = LruHashMap::pinned(65536, 0);

#[map]
static CT_REV: LruHashMap<CtKey, CtVal> = LruHashMap::pinned(65536, 0);

#[map]
static POLICY_EP: HashMap<u32, PolicyEp> = HashMap::pinned(16384, 0);

#[map]
static POLICY_IN: HashMap<PolicyAllowKey, u32> = HashMap::pinned(65536, 0);

#[map]
static POLICY_EG: HashMap<PolicyAllowKey, u32> = HashMap::pinned(65536, 0);

#[map]
static POLICY_CIDR_IN: LpmTrie<PolicyLpmData, PolicyCidrVal> = LpmTrie::pinned(4096, 0);

#[map]
static POLICY_CIDR_EG: LpmTrie<PolicyLpmData, PolicyCidrVal> = LpmTrie::pinned(4096, 0);

#[map]
static POLICY_PORT: HashMap<PolicyPortKey, u8> = HashMap::pinned(8192, 0);

#[map]
static POLICY_CT: LruHashMap<CtKey, PolicyCtVal> = LruHashMap::pinned(65536, 0);

#[map]
static POLICY_ALLOW: Array<u64> = Array::pinned(1, 0);

#[map]
static EVENTS: RingBuf = RingBuf::pinned(EVENT_RING_BYTES, 0);

#[map]
static MASQ_FWD: LruHashMap<CtKey, CtVal> = LruHashMap::pinned(MASQ_CT_MAX, 0);

#[map]
static MASQ_REV: LruHashMap<CtKey, CtVal> = LruHashMap::pinned(MASQ_CT_MAX, 0);

#[map]
static IFACE_ADDR: HashMap<u32, u32> = HashMap::pinned(64, 0);

#[map]
static NODE_IP: HashMap<u32, u32> = HashMap::pinned(256, 0);

#[repr(C)]
#[derive(Clone, Copy)]
struct Scratch {
    ct_key: CtKey,
    ct_val: CtVal,
    svc_key: ServiceKey,
    be_key: BackendKey,
    src: u32,
    dst: u32,
    backend_ip: u32,
    nat_old_ip: u32,
    nat_new_ip: u32,
    sport: u16,
    dport: u16,
    backend_port: u16,
    flags: u16,
    nat_old_port: u16,
    nat_new_port: u16,
    proto: u8,
    pad: u8,
}

#[map]
static SCRATCH: PerCpuArray<Scratch> = PerCpuArray::with_max_entries(1, 0);

fn scratch() -> Result<*mut Scratch, u32> {
    SCRATCH.get_ptr_mut(0).ok_or(DROP_PARSE)
}

pub(crate) fn skb_ifindex(ctx: &TcContext) -> u32 {
    let skb = ctx.as_ptr() as *const __sk_buff;
    unsafe { (*skb).ifindex }
}

pub(crate) fn local_snat_ip() -> u32 {
    NODECFG.get(0).map(|c| c.snat_ip).unwrap_or(0)
}

#[classifier]
pub fn from_container(ctx: TcContext) -> i32 {
    match try_from_container(&ctx) {
        Ok(action) => action,
        Err(reason) => {
            bump_drop(reason);
            emit_drop(&ctx, reason);
            flow::emit_drop(&ctx, reason, FLOW_HOOK_FROM_CONTAINER);
            TC_ACT_SHOT
        }
    }
}

#[classifier]
pub fn to_container(ctx: TcContext) -> i32 {
    match try_to_container(&ctx) {
        Ok(action) => action,
        Err(reason) => {
            bump_drop(reason);
            emit_drop(&ctx, reason);
            flow::emit_drop(&ctx, reason, FLOW_HOOK_TO_CONTAINER);
            TC_ACT_SHOT
        }
    }
}

#[classifier]
pub fn from_overlay(ctx: TcContext) -> i32 {
    match try_from_overlay(&ctx) {
        Ok(action) => action,
        Err(reason) => {
            bump_drop(reason);
            emit_drop(&ctx, reason);
            flow::emit_drop(&ctx, reason, FLOW_HOOK_FROM_OVERLAY);
            TC_ACT_SHOT
        }
    }
}

#[classifier]
pub fn from_uplink(ctx: TcContext) -> i32 {
    match try_from_uplink(&ctx) {
        Ok(action) => action,
        Err(reason) => {
            bump_drop(reason);
            emit_drop(&ctx, reason);
            flow::emit_drop(&ctx, reason, FLOW_HOOK_FROM_UPLINK);
            TC_ACT_SHOT
        }
    }
}

fn try_from_container(ctx: &TcContext) -> Result<i32, u32> {
    let eth_proto = u16::from_be(load::<u16>(ctx, 12)?);
    match eth_proto {
        ETH_P_ARP => {
            bump_pass();
            Ok(TC_ACT_OK)
        }
        ETH_P_IP => {
            let track = flow::enabled();
            if track {
                flow::capture(ctx);
            }
            reverse_nat(ctx)?;
            policy_egress(ctx)?;
            service_nat(ctx)?;
            policy_ingress(ctx)?;
            if track {
                flow::account(ctx, FLOW_HOOK_FROM_CONTAINER, flow::ACCOUNT_ALL);
            }
            forward_ipv4(ctx, true)
        }
        ETH_P_IPV6 => ipv6::from_container(ctx),
        _ => {
            bump_pass();
            Ok(TC_ACT_OK)
        }
    }
}

fn try_to_container(ctx: &TcContext) -> Result<i32, u32> {
    let eth_proto = u16::from_be(load::<u16>(ctx, 12)?);
    if eth_proto == ETH_P_IP {
        let _ = load::<[u8; IPV4_HDR_LEN]>(ctx, ETH_HDR_LEN)?;
        reverse_nat(ctx)?;
        policy_ingress(ctx)?;
    } else if eth_proto == ETH_P_IPV6 {
        return ipv6::to_container(ctx);
    }
    bump_pass();
    Ok(TC_ACT_OK)
}

fn try_from_overlay(ctx: &TcContext) -> Result<i32, u32> {
    let eth_proto = u16::from_be(load::<u16>(ctx, 12)?);
    match eth_proto {
        ETH_P_IP => {
            let track = flow::enabled();
            if track {
                flow::capture(ctx);
            }
            reverse_nat(ctx)?;
            policy_ingress(ctx)?;
            if track {
                flow::account(ctx, FLOW_HOOK_FROM_OVERLAY, flow::ACCOUNT_EXISTING);
            }
            forward_ipv4(ctx, false)
        }
        ETH_P_IPV6 => ipv6::from_overlay(ctx),
        _ => {
            bump_pass();
            Ok(TC_ACT_OK)
        }
    }
}

fn forward_ipv4(ctx: &TcContext, allow_overlay: bool) -> Result<i32, u32> {
    let _ = load::<[u8; IPV4_HDR_LEN]>(ctx, ETH_HDR_LEN)?;
    let dest = ipv4_bits(load::<[u8; 4]>(ctx, IPV4_DST_OFF)?);
    if let Some(abi) = ABI.get_ptr_mut(0) {
        unsafe {
            *abi = MAP_ABI_VERSION;
        }
    }

    if let Some(ep) = unsafe { ENDPOINTS.get(&dest) } {
        return redirect_local(ctx, ep);
    }

    if allow_overlay {
        let key = Key::new(32, ipv4_lpm_data(dest));
        if let Some(remote) = ROUTES.get(&key) {
            return encap_remote(ctx, remote.underlay);
        }
        if let Some(underlay) = unsafe { NODE_IP.get(&dest) } {
            let local = NODECFG.get(0).map(|c| c.snat_ip).unwrap_or(0);
            if dest != local && *underlay != 0 && *underlay != local {
                return encap_remote(ctx, *underlay);
            }
        }
    }

    if let Some(cfg) = NODECFG.get(0) {
        if dest != cfg.gateway && ipv4_in_prefix(dest, cfg.network, cfg.prefix) {
            return Err(DROP_UNKNOWN_LOCAL);
        }
        // Overlay delivery is local-only for Pod CIDRs. Node IPs and clients
        // outside the cluster still pass so reverse NAT can return NodePort/LB
        // replies to the original client.
        if !allow_overlay && ipv4_in_prefix(dest, cfg.cluster_network, cfg.cluster_prefix) {
            return Err(DROP_UNKNOWN_LOCAL);
        }
    }

    pass_to_stack(ctx)
}

pub(crate) fn pass_to_stack(ctx: &TcContext) -> Result<i32, u32> {
    // Geneve/overlay frames can arrive as PACKET_OTHERHOST. The kernel drops
    // those after TC unless the type is rewritten, including reverse-NAT replies
    // that must be forwarded to the original client.
    let _ = unsafe { bpf_skb_change_type(ctx.as_ptr().cast(), PACKET_HOST) };
    bump_pass();
    Ok(TC_ACT_OK)
}

#[classifier]
pub fn to_uplink(ctx: TcContext) -> i32 {
    match try_to_uplink(&ctx) {
        Ok(action) => action,
        Err(reason) => {
            bump_drop(reason);
            emit_drop(&ctx, reason);
            flow::emit_drop(&ctx, reason, FLOW_HOOK_TO_UPLINK);
            TC_ACT_SHOT
        }
    }
}

fn try_to_uplink(ctx: &TcContext) -> Result<i32, u32> {
    let eth_proto = u16::from_be(load::<u16>(ctx, 12)?);
    if eth_proto == ETH_P_IP {
        // Replies from a local hostNetwork LoadBalancer/NodePort backend.
        reverse_nat(ctx)?;
        maybe_masquerade(ctx)?;
        // Host replies to remote Pods follow the kernel peer route out the NIC.
        // Encapsulate them so the receiving node sees Geneve instead of a
        // dest=Pod underlay packet that some bridges drop as untracked.
        if let Some(action) = encap_if_remote_pod(ctx)? {
            return Ok(action);
        }
    } else if eth_proto == ETH_P_IPV6 {
        return ipv6::to_uplink(ctx);
    }
    bump_pass();
    Ok(TC_ACT_OK)
}

fn encap_if_remote_pod(ctx: &TcContext) -> Result<Option<i32>, u32> {
    let dest = ipv4_bits(load::<[u8; 4]>(ctx, IPV4_DST_OFF)?);
    let key = Key::new(32, ipv4_lpm_data(dest));
    if let Some(remote) = ROUTES.get(&key) {
        if remote.underlay != 0 {
            return Ok(Some(encap_remote(ctx, remote.underlay)?));
        }
    }
    Ok(None)
}

fn try_from_uplink(ctx: &TcContext) -> Result<i32, u32> {
    let eth_proto = u16::from_be(load::<u16>(ctx, 12)?);
    match eth_proto {
        ETH_P_ARP => {
            bump_pass();
            Ok(TC_ACT_OK)
        }
        ETH_P_IP => {
            reverse_masquerade(ctx)?;
            reverse_nat(ctx)?;
            let track = flow::enabled();
            if track {
                flow::capture(ctx);
            }
            service_nat_uplink(ctx)?;
            if track {
                flow::account(ctx, FLOW_HOOK_FROM_UPLINK, flow::ACCOUNT_XLATE);
            }
            forward_ipv4(ctx, true)
        }
        ETH_P_IPV6 => ipv6::from_uplink(ctx),
        _ => {
            bump_pass();
            Ok(TC_ACT_OK)
        }
    }
}

#[inline(never)]
fn parse_tuple(ctx: &TcContext, scratch: *mut Scratch) -> Result<(), u32> {
    let proto = load::<u8>(ctx, ETH_HDR_LEN + 9)?;
    unsafe {
        (*scratch).pad = 0;
        (*scratch).proto = proto;
        (*scratch).flags = 0;
    }
    if proto != IPPROTO_TCP && proto != IPPROTO_UDP && proto != IPPROTO_ICMP {
        return Ok(());
    }
    unsafe {
        (*scratch).src = ipv4_bits(load::<[u8; 4]>(ctx, IPV4_SRC_OFF)?);
        (*scratch).dst = ipv4_bits(load::<[u8; 4]>(ctx, IPV4_DST_OFF)?);
        (*scratch).pad = 1;
    }
    read_l4_ports(ctx, proto, scratch)
}

#[inline(never)]
fn fill_ct_key(scratch: *mut Scratch) {
    unsafe {
        (*scratch).ct_key.src = (*scratch).src;
        (*scratch).ct_key.dst = (*scratch).dst;
        (*scratch).ct_key.sport = (*scratch).sport;
        (*scratch).ct_key.dport = (*scratch).dport;
        (*scratch).ct_key.proto = (*scratch).proto;
        (*scratch).ct_key.pad = 0;
    }
}

#[inline(never)]
fn service_nat(ctx: &TcContext) -> Result<(), u32> {
    let scratch = scratch()?;
    parse_tuple(ctx, scratch)?;
    if unsafe { (*scratch).pad } == 0 {
        return Ok(());
    }
    fill_ct_key(scratch);
    if let Some(ct) = unsafe { CT_FWD.get(&(*scratch).ct_key) } {
        unsafe {
            (*scratch).ct_val.xlate_ip = ct.xlate_ip;
            (*scratch).ct_val.xlate_port = ct.xlate_port;
            (*scratch).flags = ct.flags;
        }
        return apply_fwd_hit(ctx, scratch);
    }

    unsafe {
        (*scratch).svc_key.vip = (*scratch).dst;
        (*scratch).svc_key.port = (*scratch).dport;
        (*scratch).svc_key.proto = (*scratch).proto;
        (*scratch).svc_key.pad = 0;
    }
    let Some(svc) = (unsafe { SERVICES.get(&(*scratch).svc_key) }) else {
        return Ok(());
    };
    let count = svc.count;
    let id = svc.id;
    if count == 0 {
        return Err(DROP_SERVICE);
    }
    let src = unsafe { (*scratch).src };
    let sport = unsafe { (*scratch).sport };
    let dst = unsafe { (*scratch).dst };
    let dport = unsafe { (*scratch).dport };
    let proto = unsafe { (*scratch).proto };
    let slot = select_backend(src, sport, dst, dport, count);
    unsafe {
        (*scratch).be_key.id = id;
        (*scratch).be_key.slot = slot;
    }
    let backend = unsafe { BACKENDS.get(&(*scratch).be_key) }.ok_or(DROP_SERVICE)?;
    unsafe {
        (*scratch).backend_ip = backend.ip;
        (*scratch).backend_port = if proto == IPPROTO_ICMP {
            dport
        } else {
            backend.port
        };
        (*scratch).ct_val.xlate_ip = (*scratch).backend_ip;
        (*scratch).ct_val.xlate_port = (*scratch).backend_port;
    }
    apply_new_dnat(ctx, scratch)?;
    maybe_hairpin(ctx, scratch)?;
    insert_service_ct(scratch);
    Ok(())
}

#[inline(never)]
fn service_nat_uplink(ctx: &TcContext) -> Result<(), u32> {
    let scratch = scratch()?;
    parse_tuple(ctx, scratch)?;
    if unsafe { (*scratch).pad } == 0 {
        return Ok(());
    }
    fill_ct_key(scratch);
    if let Some(ct) = unsafe { CT_FWD.get(&(*scratch).ct_key) } {
        unsafe {
            (*scratch).ct_val.xlate_ip = ct.xlate_ip;
            (*scratch).ct_val.xlate_port = ct.xlate_port;
            (*scratch).flags = ct.flags;
        }
        apply_new_dnat(ctx, scratch)?;
        if unsafe { (*scratch).flags } & CT_FLAG_UPLINK != 0 {
            apply_uplink_snat(ctx, scratch)?;
        }
        return Ok(());
    }

    unsafe {
        (*scratch).svc_key.vip = (*scratch).dst;
        (*scratch).svc_key.port = (*scratch).dport;
        (*scratch).svc_key.proto = (*scratch).proto;
        (*scratch).svc_key.pad = 0;
    }
    let Some(svc) = (unsafe { SERVICES.get(&(*scratch).svc_key) }) else {
        return Ok(());
    };
    let count = svc.count;
    let id = svc.id;
    if count == 0 {
        return Err(DROP_SERVICE);
    }
    let src = unsafe { (*scratch).src };
    let sport = unsafe { (*scratch).sport };
    let dst = unsafe { (*scratch).dst };
    let dport = unsafe { (*scratch).dport };
    let proto = unsafe { (*scratch).proto };
    let slot = select_backend(src, sport, dst, dport, count);
    unsafe {
        (*scratch).be_key.id = id;
        (*scratch).be_key.slot = slot;
    }
    let backend = unsafe { BACKENDS.get(&(*scratch).be_key) }.ok_or(DROP_SERVICE)?;
    unsafe {
        (*scratch).backend_ip = backend.ip;
        (*scratch).backend_port = if proto == IPPROTO_ICMP {
            dport
        } else {
            backend.port
        };
        (*scratch).ct_val.xlate_ip = (*scratch).backend_ip;
        (*scratch).ct_val.xlate_port = (*scratch).backend_port;
    }
    // A hostNetwork backend on this node owns the SNAT address or the VIP itself
    // (when the node reports the VIP as an address). SNAT would make
    // src == dst == local IP, which the kernel drops as a martian on ingress,
    // so keep the client source and reverse NAT the reply in `to_uplink`.
    let local = backend.ip == dst || uplink_snat_ip(ctx) == Some(backend.ip);
    unsafe {
        (*scratch).flags = if local { 0 } else { CT_FLAG_UPLINK };
    }
    apply_new_dnat(ctx, scratch)?;
    if !local {
        apply_uplink_snat(ctx, scratch)?;
    }
    insert_service_ct(scratch);
    Ok(())
}

fn uplink_snat_ip(ctx: &TcContext) -> Option<u32> {
    let ifindex = skb_ifindex(ctx);
    let ip = if let Some(ptr) = unsafe { IFACE_ADDR.get(&ifindex) } {
        *ptr
    } else {
        NODECFG.get(0)?.snat_ip
    };
    (ip != 0).then_some(ip)
}

#[inline(never)]
fn apply_uplink_snat(ctx: &TcContext, scratch: *mut Scratch) -> Result<(), u32> {
    let snat_ip = uplink_snat_ip(ctx).ok_or(DROP_SERVICE)?;
    unsafe {
        (*scratch).flags |= CT_FLAG_UPLINK;
        (*scratch).nat_old_ip = (*scratch).src;
        (*scratch).nat_new_ip = snat_ip;
        (*scratch).nat_old_port = (*scratch).sport;
        (*scratch).nat_new_port = (*scratch).sport;
        (*scratch).backend_ip = (*scratch).ct_val.xlate_ip;
    }
    apply_nat(ctx, scratch, false)
}

#[inline(never)]
fn apply_fwd_hit(ctx: &TcContext, scratch: *mut Scratch) -> Result<(), u32> {
    apply_new_dnat(ctx, scratch)?;
    if unsafe { (*scratch).flags } & CT_FLAG_HAIRPIN != 0 {
        let gw = NODECFG.get(0).map(|c| c.gateway).unwrap_or(0);
        unsafe {
            (*scratch).backend_ip = gw;
        }
        apply_hairpin_snat(ctx, scratch)?;
    }
    Ok(())
}

#[inline(never)]
fn apply_new_dnat(ctx: &TcContext, scratch: *mut Scratch) -> Result<(), u32> {
    unsafe {
        (*scratch).nat_old_ip = (*scratch).dst;
        (*scratch).nat_new_ip = (*scratch).ct_val.xlate_ip;
        (*scratch).nat_old_port = (*scratch).dport;
        (*scratch).nat_new_port = (*scratch).ct_val.xlate_port;
    }
    apply_nat(ctx, scratch, true)
}

#[inline(never)]
fn apply_hairpin_snat(ctx: &TcContext, scratch: *mut Scratch) -> Result<(), u32> {
    unsafe {
        (*scratch).nat_old_ip = (*scratch).src;
        (*scratch).nat_new_ip = (*scratch).backend_ip;
        (*scratch).nat_old_port = (*scratch).sport;
        (*scratch).nat_new_port = (*scratch).sport;
    }
    apply_nat(ctx, scratch, false)
}

#[inline(never)]
fn maybe_hairpin(ctx: &TcContext, scratch: *mut Scratch) -> Result<(), u32> {
    let backend_ip = unsafe { (*scratch).backend_ip };
    let src = unsafe { (*scratch).src };
    unsafe {
        (*scratch).flags = 0;
    }
    if backend_ip == src {
        let gw = NODECFG.get(0).map(|c| c.gateway).ok_or(DROP_SERVICE)?;
        unsafe {
            (*scratch).backend_ip = gw;
            (*scratch).flags = CT_FLAG_HAIRPIN;
        }
        apply_hairpin_snat(ctx, scratch)?;
        unsafe {
            (*scratch).backend_ip = backend_ip;
        }
    }
    Ok(())
}

#[inline(never)]
fn insert_service_ct(scratch: *mut Scratch) {
    unsafe {
        (*scratch).ct_key.src = (*scratch).src;
        (*scratch).ct_key.dst = (*scratch).dst;
        (*scratch).ct_key.sport = (*scratch).sport;
        (*scratch).ct_key.dport = (*scratch).dport;
        (*scratch).ct_key.proto = (*scratch).proto;
        (*scratch).ct_key.pad = 0;
        (*scratch).ct_val.xlate_ip = (*scratch).backend_ip;
        (*scratch).ct_val.client_ip = (*scratch).src;
        (*scratch).ct_val.xlate_port = (*scratch).backend_port;
        (*scratch).ct_val.client_port = (*scratch).sport;
        (*scratch).ct_val.flags = (*scratch).flags;
        (*scratch).ct_val.pad = 0;
    }
    let _ = CT_FWD.insert(
        unsafe { &(*scratch).ct_key },
        unsafe { &(*scratch).ct_val },
        0,
    );
    unsafe {
        let rev_dst = if (*scratch).flags & CT_FLAG_UPLINK != 0 {
            (*scratch).nat_new_ip
        } else if (*scratch).flags & CT_FLAG_HAIRPIN != 0 {
            NODECFG.get(0).map(|c| c.gateway).unwrap_or((*scratch).src)
        } else {
            (*scratch).src
        };
        (*scratch).ct_key.src = (*scratch).backend_ip;
        (*scratch).ct_key.dst = rev_dst;
        (*scratch).ct_key.sport = (*scratch).backend_port;
        (*scratch).ct_key.dport = (*scratch).sport;
        (*scratch).ct_key.proto = (*scratch).proto;
        (*scratch).ct_key.pad = 0;
        (*scratch).ct_val.xlate_ip = (*scratch).dst;
        (*scratch).ct_val.client_ip = (*scratch).src;
        (*scratch).ct_val.xlate_port = (*scratch).dport;
        (*scratch).ct_val.client_port = (*scratch).sport;
        (*scratch).ct_val.flags = (*scratch).flags;
        (*scratch).ct_val.pad = 0;
    }
    let _ = CT_REV.insert(
        unsafe { &(*scratch).ct_key },
        unsafe { &(*scratch).ct_val },
        0,
    );
}

#[inline(never)]
fn reverse_nat(ctx: &TcContext) -> Result<(), u32> {
    let proto = load::<u8>(ctx, ETH_HDR_LEN + 9)?;
    if proto == IPPROTO_ICMP {
        return reverse_icmp(ctx);
    }
    let scratch = scratch()?;
    parse_tuple(ctx, scratch)?;
    if unsafe { (*scratch).pad } == 0 {
        return Ok(());
    }
    fill_ct_key(scratch);
    let Some(ct) = (unsafe { CT_REV.get(&(*scratch).ct_key) }) else {
        return Ok(());
    };
    unsafe {
        (*scratch).ct_val.xlate_ip = ct.xlate_ip;
        (*scratch).ct_val.client_ip = ct.client_ip;
        (*scratch).ct_val.xlate_port = ct.xlate_port;
        (*scratch).ct_val.client_port = ct.client_port;
        (*scratch).flags = ct.flags;
    }
    apply_rev_hit(ctx, scratch)
}

#[inline(never)]
fn reverse_icmp(ctx: &TcContext) -> Result<(), u32> {
    let icmp_type = load::<u8>(ctx, ETH_HDR_LEN + IPV4_HDR_LEN)?;
    if icmp_type != ICMP_ECHO && icmp_type != ICMP_ECHOREPLY {
        return Ok(());
    }
    let scratch = scratch()?;
    unsafe {
        (*scratch).proto = IPPROTO_ICMP;
        (*scratch).src = ipv4_bits(load::<[u8; 4]>(ctx, IPV4_SRC_OFF)?);
        (*scratch).dst = ipv4_bits(load::<[u8; 4]>(ctx, IPV4_DST_OFF)?);
        let ident = u16::from_be(load::<u16>(ctx, ETH_HDR_LEN + IPV4_HDR_LEN + 4)?);
        (*scratch).sport = ident;
        (*scratch).dport = ident;
    }
    fill_ct_key(scratch);
    let Some(ct) = (unsafe { CT_REV.get(&(*scratch).ct_key) }) else {
        return Ok(());
    };
    unsafe {
        (*scratch).ct_val.xlate_ip = ct.xlate_ip;
        (*scratch).ct_val.client_ip = ct.client_ip;
        (*scratch).ct_val.xlate_port = (*scratch).sport;
        (*scratch).ct_val.client_port = (*scratch).sport;
        (*scratch).flags = ct.flags;
    }
    apply_rev_hit(ctx, scratch)
}

#[inline(never)]
fn apply_rev_hit(ctx: &TcContext, scratch: *mut Scratch) -> Result<(), u32> {
    unsafe {
        (*scratch).nat_old_ip = (*scratch).src;
        (*scratch).nat_new_ip = (*scratch).ct_val.xlate_ip;
        (*scratch).nat_old_port = (*scratch).sport;
        (*scratch).nat_new_port = (*scratch).ct_val.xlate_port;
    }
    apply_nat(ctx, scratch, false)?;
    if unsafe { (*scratch).flags } & (CT_FLAG_HAIRPIN | CT_FLAG_UPLINK) != 0 {
        unsafe {
            (*scratch).nat_old_ip = (*scratch).dst;
            (*scratch).nat_new_ip = (*scratch).ct_val.client_ip;
            (*scratch).nat_old_port = (*scratch).dport;
            (*scratch).nat_new_port = (*scratch).ct_val.client_port;
        }
        apply_nat(ctx, scratch, true)?;
    }
    Ok(())
}

#[inline(never)]
fn read_l4_ports(ctx: &TcContext, proto: u8, scratch: *mut Scratch) -> Result<(), u32> {
    if proto == IPPROTO_ICMP {
        let ident = u16::from_be(load::<u16>(ctx, ETH_HDR_LEN + IPV4_HDR_LEN + 4)?);
        unsafe {
            (*scratch).sport = ident;
            (*scratch).dport = ident;
        }
        return Ok(());
    }
    let sport = u16::from_be(load::<u16>(ctx, ETH_HDR_LEN + IPV4_HDR_LEN)?);
    let dport = u16::from_be(load::<u16>(ctx, ETH_HDR_LEN + IPV4_HDR_LEN + 2)?);
    unsafe {
        (*scratch).sport = sport;
        (*scratch).dport = dport;
    }
    Ok(())
}

fn select_backend(src: u32, sport: u16, vip: u32, vport: u16, count: u32) -> u32 {
    let mut hash = src ^ vip ^ ((sport as u32) << 16) ^ (vport as u32);
    hash ^= hash >> 16;
    let max = if count == 0 || count > MAX_BACKENDS {
        1
    } else {
        count
    };
    hash % max
}

#[inline(never)]
fn apply_nat(ctx: &TcContext, scratch: *mut Scratch, dnat: bool) -> Result<(), u32> {
    let proto = unsafe { (*scratch).proto };
    let old_ip = unsafe { (*scratch).nat_old_ip };
    let new_ip = unsafe { (*scratch).nat_new_ip };
    let old_port = unsafe { (*scratch).nat_old_port };
    let new_port = unsafe { (*scratch).nat_new_port };
    if old_ip != new_ip {
        let offset = if dnat { IPV4_DST_OFF } else { IPV4_SRC_OFF };
        rewrite_ip(ctx, offset, old_ip, new_ip, proto)?;
    }
    if proto != IPPROTO_ICMP && old_port != new_port {
        let offset = if dnat {
            ETH_HDR_LEN + IPV4_HDR_LEN + 2
        } else {
            ETH_HDR_LEN + IPV4_HDR_LEN
        };
        rewrite_port(ctx, offset, old_port, new_port, proto)?;
    }
    Ok(())
}

#[inline(never)]
fn rewrite_ip(
    ctx: &TcContext,
    offset: usize,
    old_ip: u32,
    new_ip: u32,
    proto: u8,
) -> Result<(), u32> {
    let old_be = old_ip.to_be();
    let new_be = new_ip.to_be();
    ctx.l3_csum_replace(IPV4_CSUM_OFF, old_be as u64, new_be as u64, 4)
        .map_err(|_| DROP_PARSE)?;
    if proto != IPPROTO_ICMP {
        let csum_off = l4_csum_offset(proto);
        if csum_off != 0 {
            let _ =
                ctx.l4_csum_replace(csum_off, old_be as u64, new_be as u64, 4 | BPF_F_PSEUDO_HDR);
        }
    }
    ctx.store(offset, &new_ip.to_be_bytes(), 0)
        .map_err(|_| DROP_PARSE)?;
    Ok(())
}

#[inline(never)]
fn rewrite_port(
    ctx: &TcContext,
    offset: usize,
    old_port: u16,
    new_port: u16,
    proto: u8,
) -> Result<(), u32> {
    let csum_off = l4_csum_offset(proto);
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

fn l4_csum_offset(proto: u8) -> usize {
    match proto {
        IPPROTO_TCP => ETH_HDR_LEN + IPV4_HDR_LEN + 16,
        IPPROTO_UDP => ETH_HDR_LEN + IPV4_HDR_LEN + 6,
        IPPROTO_ICMP => ETH_HDR_LEN + IPV4_HDR_LEN + 2,
        _ => 0,
    }
}

fn redirect_local(ctx: &TcContext, ep: &EndpointV4) -> Result<i32, u32> {
    redirect_local_mac(ctx, ep.ifindex, ep.pod_mac)
}

pub(crate) fn redirect_local_mac(
    ctx: &TcContext,
    ifindex: u32,
    pod_mac: [u8; 6],
) -> Result<i32, u32> {
    ctx.store(0, &pod_mac, 0).map_err(|_| DROP_REDIRECT)?;
    // Overlay frames arrive with PACKET_OTHERHOST because the inner dest MAC is
    // the source node veth, not pertisk0. ip_rcv drops OTHERHOST after
    // bpf_redirect_peer unless the type is rewritten to PACKET_HOST.
    let _ = unsafe { bpf_skb_change_type(ctx.as_ptr().cast(), PACKET_HOST) };
    let ret = unsafe { bpf_redirect_peer(ifindex, 0) };
    if ret == i64::from(TC_ACT_REDIRECT) {
        bump_pass();
        return Ok(TC_ACT_REDIRECT as i32);
    }
    Err(DROP_REDIRECT)
}

pub(crate) fn encap_remote(ctx: &TcContext, underlay: u32) -> Result<i32, u32> {
    let Some(cfg) = NODECFG.get(0) else {
        return Err(DROP_TUNNEL);
    };
    if cfg.overlay_ifindex == 0 {
        return Err(DROP_TUNNEL);
    }
    let mut key: bpf_tunnel_key = unsafe { core::mem::zeroed() };
    key.tunnel_id = cfg.tunnel_id;
    key.__bindgen_anon_1.remote_ipv4 = underlay;
    key.tunnel_ttl = 64;
    let ret = unsafe {
        bpf_skb_set_tunnel_key(
            ctx.as_ptr().cast(),
            &mut key,
            core::mem::size_of::<bpf_tunnel_key>() as u32,
            0,
        )
    };
    if ret < 0 {
        return Err(DROP_TUNNEL);
    }
    let redir = unsafe { bpf_redirect(cfg.overlay_ifindex, 0) };
    if redir == i64::from(TC_ACT_REDIRECT) {
        bump_pass();
        return Ok(TC_ACT_REDIRECT as i32);
    }
    Err(DROP_TUNNEL)
}

#[inline(always)]
pub(crate) fn load<T>(ctx: &TcContext, offset: usize) -> Result<T, u32> {
    ctx.load(offset).map_err(|_| DROP_PARSE)
}

#[inline(never)]
fn policy_egress(ctx: &TcContext) -> Result<(), u32> {
    enforce_policy(ctx, false)
}

#[inline(never)]
fn policy_ingress(ctx: &TcContext) -> Result<(), u32> {
    enforce_policy(ctx, true)
}

#[inline(never)]
fn enforce_policy(ctx: &TcContext, ingress: bool) -> Result<(), u32> {
    let scratch = scratch()?;
    parse_tuple(ctx, scratch)?;
    let src = ipv4_bits(load::<[u8; 4]>(ctx, IPV4_SRC_OFF)?);
    let dst = ipv4_bits(load::<[u8; 4]>(ctx, IPV4_DST_OFF)?);
    let owner = if ingress { dst } else { src };
    let peer = if ingress { src } else { dst };
    let flags = match unsafe { POLICY_EP.get(&owner) } {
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
    unsafe {
        (*scratch).src = src;
        (*scratch).dst = dst;
    }
    fill_ct_key(scratch);
    if unsafe { POLICY_CT.get(&(*scratch).ct_key) }.is_some() {
        return Ok(());
    }
    let proto = load::<u8>(ctx, ETH_HDR_LEN + 9)?;
    let port = if unsafe { (*scratch).pad } == 0 {
        0
    } else {
        unsafe { (*scratch).dport }
    };
    if policy_match(ingress, owner, peer, port, proto) {
        remember_policy(scratch);
        bump_policy_allow();
        return Ok(());
    }
    Err(DROP_POLICY)
}

#[inline(never)]
fn policy_match(ingress: bool, owner: u32, peer: u32, port: u16, proto: u8) -> bool {
    if allow_exact(ingress, owner, peer, 0, 0)
        || allow_exact(ingress, owner, peer, 0, proto)
        || allow_exact(ingress, owner, peer, port, proto)
        || allow_exact(ingress, owner, peer, port, 0)
    {
        return true;
    }
    let data = PolicyLpmData {
        owner: ipv4_lpm_data(owner),
        addr: ipv4_lpm_data(peer),
    };
    let key = Key::new(64, data);
    let found = if ingress {
        POLICY_CIDR_IN.get(&key)
    } else {
        POLICY_CIDR_EG.get(&key)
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
    port_rule_allows(val.rule_id, port, proto)
}

#[inline(never)]
fn allow_exact(ingress: bool, owner: u32, peer: u32, port: u16, proto: u8) -> bool {
    let key = PolicyAllowKey {
        owner,
        peer,
        port,
        proto,
        pad: 0,
    };
    if ingress {
        unsafe { POLICY_IN.get(&key) }.is_some()
    } else {
        unsafe { POLICY_EG.get(&key) }.is_some()
    }
}

#[inline(never)]
pub(crate) fn policy_port_allows(rule_id: u32, port: u16, proto: u8) -> bool {
    port_rule_allows(rule_id, port, proto)
}

fn port_rule_allows(rule_id: u32, port: u16, proto: u8) -> bool {
    port_rule_hit(rule_id, 0, proto)
        || port_rule_hit(rule_id, port, proto)
        || port_rule_hit(rule_id, port, 0)
}

#[inline(never)]
fn port_rule_hit(rule_id: u32, port: u16, proto: u8) -> bool {
    let key = PolicyPortKey {
        rule_id,
        port,
        proto,
        pad: 0,
    };
    unsafe { POLICY_PORT.get(&key) }.is_some()
}

#[inline(never)]
fn remember_policy(scratch: *mut Scratch) {
    unsafe {
        (*scratch).ct_val.xlate_ip = 0;
        (*scratch).ct_val.client_ip = 0;
        (*scratch).ct_val.xlate_port = 0;
        (*scratch).ct_val.client_port = 0;
        (*scratch).ct_val.flags = 0;
        (*scratch).ct_val.pad = 0;
    }
    let allowed = PolicyCtVal {
        allowed: 1,
        pad: [0; 7],
    };
    fill_ct_key(scratch);
    let _ = POLICY_CT.insert(unsafe { &(*scratch).ct_key }, &allowed, 0);
    unsafe {
        (*scratch).ct_key.src = (*scratch).dst;
        (*scratch).ct_key.dst = (*scratch).src;
        (*scratch).ct_key.sport = (*scratch).dport;
        (*scratch).ct_key.dport = (*scratch).sport;
        (*scratch).ct_key.proto = (*scratch).proto;
        (*scratch).ct_key.pad = 0;
    }
    let _ = POLICY_CT.insert(unsafe { &(*scratch).ct_key }, &allowed, 0);
}

#[inline(never)]
fn maybe_masquerade(ctx: &TcContext) -> Result<(), u32> {
    let Some(cfg) = NODECFG.get(0) else {
        return Ok(());
    };
    let masquerade = cfg.masquerade;
    let gateway = cfg.gateway;
    let cluster_network = cfg.cluster_network;
    let cluster_prefix = cfg.cluster_prefix;
    if masquerade == 0 || cluster_prefix == 0 {
        return Ok(());
    }
    let ifindex = skb_ifindex(ctx);
    let Some(snat_ptr) = (unsafe { IFACE_ADDR.get(&ifindex) }) else {
        return Ok(());
    };
    let snat_ip = *snat_ptr;
    if snat_ip == 0 {
        return Ok(());
    }
    let proto = load::<u8>(ctx, ETH_HDR_LEN + 9)?;
    if proto != IPPROTO_TCP && proto != IPPROTO_UDP && proto != IPPROTO_ICMP {
        return Ok(());
    }
    let src = ipv4_bits(load::<[u8; 4]>(ctx, IPV4_SRC_OFF)?);
    let dest = ipv4_bits(load::<[u8; 4]>(ctx, IPV4_DST_OFF)?);
    if !ipv4_in_prefix(src, cluster_network, cluster_prefix) {
        return Ok(());
    }
    if dest == snat_ip || dest == gateway {
        return Ok(());
    }
    if ipv4_in_prefix(dest, cluster_network, cluster_prefix) {
        return Ok(());
    }
    // NodePort/LB SNAT makes backends reply to the receiving node IP. Masquerading
    // that reply would hide the backend address and break reverse Service NAT.
    if unsafe { NODE_IP.get(&dest) }.is_some() {
        return Ok(());
    }
    if dest & 0xf000_0000 == 0xe000_0000 || dest == 0xffff_ffff || dest & 0xff00_0000 == 0x7f00_0000
    {
        return Ok(());
    }
    let scratch = scratch()?;
    parse_tuple(ctx, scratch)?;
    if unsafe { (*scratch).pad } == 0 {
        return Ok(());
    }
    fill_ct_key(scratch);
    let masq_port = if let Some(ct) = unsafe { MASQ_FWD.get(&(*scratch).ct_key) } {
        ct.xlate_port
    } else {
        alloc_masq_port(scratch, snat_ip)?
    };
    unsafe {
        (*scratch).nat_old_ip = (*scratch).src;
        (*scratch).nat_new_ip = snat_ip;
        (*scratch).nat_old_port = (*scratch).sport;
        (*scratch).nat_new_port = masq_port;
    }
    apply_nat(ctx, scratch, false)
}

#[inline(never)]
fn alloc_masq_port(scratch: *mut Scratch, snat_ip: u32) -> Result<u16, u32> {
    let src = unsafe { (*scratch).src };
    let dst = unsafe { (*scratch).dst };
    let sport = unsafe { (*scratch).sport };
    let dport = unsafe { (*scratch).dport };
    let proto = unsafe { (*scratch).proto };
    let chosen = if masq_port_free(scratch, snat_ip, sport) {
        sport
    } else if proto == IPPROTO_ICMP {
        return Err(DROP_MASQ);
    } else if masq_port_free(scratch, snat_ip, masq_candidate(src, sport, dst, dport, 1)) {
        masq_candidate(src, sport, dst, dport, 1)
    } else if masq_port_free(scratch, snat_ip, masq_candidate(src, sport, dst, dport, 2)) {
        masq_candidate(src, sport, dst, dport, 2)
    } else if masq_port_free(scratch, snat_ip, masq_candidate(src, sport, dst, dport, 3)) {
        masq_candidate(src, sport, dst, dport, 3)
    } else {
        return Err(DROP_MASQ);
    };
    insert_masq_ct(scratch, snat_ip, chosen);
    Ok(chosen)
}

#[inline(never)]
fn masq_candidate(src: u32, sport: u16, dst: u32, dport: u16, attempt: u32) -> u16 {
    let mut hash = src ^ dst ^ ((sport as u32) << 16) ^ (dport as u32) ^ attempt;
    hash ^= hash >> 16;
    32768 + (hash % 28232) as u16
}

#[inline(never)]
fn masq_port_free(scratch: *mut Scratch, snat_ip: u32, masq_port: u16) -> bool {
    let key = CtKey {
        src: unsafe { (*scratch).dst },
        dst: snat_ip,
        sport: unsafe { (*scratch).dport },
        dport: masq_port,
        proto: unsafe { (*scratch).proto },
        pad: 0,
    };
    match unsafe { MASQ_REV.get(&key) } {
        Some(ct) => unsafe { ct.client_ip == (*scratch).src && ct.client_port == (*scratch).sport },
        None => true,
    }
}

#[inline(never)]
fn insert_masq_ct(scratch: *mut Scratch, snat_ip: u32, masq_port: u16) {
    unsafe {
        (*scratch).ct_val.xlate_ip = snat_ip;
        (*scratch).ct_val.client_ip = (*scratch).src;
        (*scratch).ct_val.xlate_port = masq_port;
        (*scratch).ct_val.client_port = (*scratch).sport;
        (*scratch).ct_val.flags = 0;
        (*scratch).ct_val.pad = 0;
        fill_ct_key(scratch);
    }
    let _ = MASQ_FWD.insert(
        unsafe { &(*scratch).ct_key },
        unsafe { &(*scratch).ct_val },
        0,
    );
    unsafe {
        (*scratch).ct_key.src = (*scratch).dst;
        (*scratch).ct_key.dst = snat_ip;
        (*scratch).ct_key.sport = (*scratch).dport;
        (*scratch).ct_key.dport = masq_port;
        (*scratch).ct_key.proto = (*scratch).proto;
        (*scratch).ct_key.pad = 0;
        (*scratch).ct_val.xlate_ip = (*scratch).src;
        (*scratch).ct_val.client_ip = (*scratch).src;
        (*scratch).ct_val.xlate_port = (*scratch).sport;
        (*scratch).ct_val.client_port = (*scratch).sport;
        (*scratch).ct_val.flags = 0;
        (*scratch).ct_val.pad = 0;
    }
    let _ = MASQ_REV.insert(
        unsafe { &(*scratch).ct_key },
        unsafe { &(*scratch).ct_val },
        0,
    );
}

#[inline(never)]
fn reverse_masquerade(ctx: &TcContext) -> Result<(), u32> {
    let Some(cfg) = NODECFG.get(0) else {
        return Ok(());
    };
    let masquerade = cfg.masquerade;
    if masquerade == 0 {
        return Ok(());
    }
    let ifindex = skb_ifindex(ctx);
    let Some(snat_ptr) = (unsafe { IFACE_ADDR.get(&ifindex) }) else {
        return Ok(());
    };
    let snat_ip = *snat_ptr;
    if snat_ip == 0 {
        return Ok(());
    }
    let dest = ipv4_bits(load::<[u8; 4]>(ctx, IPV4_DST_OFF)?);
    if dest != snat_ip {
        return Ok(());
    }
    let proto = load::<u8>(ctx, ETH_HDR_LEN + 9)?;
    if proto != IPPROTO_TCP && proto != IPPROTO_UDP && proto != IPPROTO_ICMP {
        return Ok(());
    }
    let scratch = scratch()?;
    parse_tuple(ctx, scratch)?;
    if unsafe { (*scratch).pad } == 0 {
        return Ok(());
    }
    if proto == IPPROTO_ICMP {
        let icmp_type = load::<u8>(ctx, ETH_HDR_LEN + IPV4_HDR_LEN)?;
        if icmp_type != ICMP_ECHO && icmp_type != ICMP_ECHOREPLY {
            return Ok(());
        }
    }
    fill_ct_key(scratch);
    let Some(ct) = (unsafe { MASQ_REV.get(&(*scratch).ct_key) }) else {
        return Ok(());
    };
    unsafe {
        (*scratch).nat_old_ip = (*scratch).dst;
        (*scratch).nat_new_ip = ct.xlate_ip;
        (*scratch).nat_old_port = (*scratch).dport;
        (*scratch).nat_new_port = ct.xlate_port;
    }
    apply_nat(ctx, scratch, true)
}

pub(crate) fn bump_pass() {
    if let Some(count) = PASS_COUNT.get_ptr_mut(0) {
        unsafe {
            *count += 1;
        }
    }
}

fn bump_drop(reason: u32) {
    let slot = if reason < 8 { reason } else { DROP_PARSE };
    if let Some(count) = DROP_COUNT.get_ptr_mut(slot) {
        unsafe {
            *count += 1;
        }
    }
}

pub(crate) fn bump_policy_allow() {
    if let Some(count) = POLICY_ALLOW.get_ptr_mut(0) {
        unsafe {
            *count += 1;
        }
    }
}

#[inline(never)]
fn emit_drop(ctx: &TcContext, reason: u32) {
    let mut event = DropEvent {
        src: 0,
        dst: 0,
        sport: 0,
        dport: 0,
        proto: 0,
        reason: reason as u8,
        pad: 0,
    };
    if let Ok(eth_proto) = load::<u16>(ctx, 12) {
        if u16::from_be(eth_proto) == ETH_P_IP {
            if let Ok(src) = load::<[u8; 4]>(ctx, IPV4_SRC_OFF) {
                event.src = ipv4_bits(src);
            }
            if let Ok(dst) = load::<[u8; 4]>(ctx, IPV4_DST_OFF) {
                event.dst = ipv4_bits(dst);
            }
            if let Ok(proto) = load::<u8>(ctx, ETH_HDR_LEN + 9) {
                event.proto = proto;
                if proto == IPPROTO_TCP || proto == IPPROTO_UDP {
                    if let Ok(sport) = load::<u16>(ctx, ETH_HDR_LEN + IPV4_HDR_LEN) {
                        event.sport = u16::from_be(sport);
                    }
                    if let Ok(dport) = load::<u16>(ctx, ETH_HDR_LEN + IPV4_HDR_LEN + 2) {
                        event.dport = u16::from_be(dport);
                    }
                }
            }
        }
    }
    let _ = EVENTS.output(&event, 0);
}

#[panic_handler]
fn panic(_info: &core::panic::PanicInfo) -> ! {
    loop {}
}
