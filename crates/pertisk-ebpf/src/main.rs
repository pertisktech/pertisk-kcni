#![no_std]
#![no_main]

use aya_ebpf::{
    bindings::{bpf_tunnel_key, TC_ACT_OK, TC_ACT_REDIRECT, TC_ACT_SHOT},
    helpers::{bpf_redirect, bpf_redirect_peer, bpf_skb_set_tunnel_key},
    macros::{classifier, map},
    maps::{
        lpm_trie::{Key, LpmTrie},
        Array, HashMap, LruHashMap, PerCpuArray,
    },
    programs::TcContext,
    EbpfContext,
};
use pertisk_common::{
    ipv4_bits, ipv4_in_prefix, ipv4_lpm_data, BackendKey, BackendVal, CtKey, CtVal, EndpointV4,
    NodeCfg, RemoteNode, ServiceKey, ServiceVal, CT_FLAG_HAIRPIN, DROP_PARSE, DROP_REDIRECT,
    DROP_SERVICE, DROP_TUNNEL, DROP_UNKNOWN_LOCAL, MAP_ABI_VERSION, MAX_BACKENDS,
};

const ETH_HDR_LEN: usize = 14;
const IPV4_HDR_LEN: usize = 20;
const IPV4_DST_OFF: usize = ETH_HDR_LEN + 16;
const IPV4_SRC_OFF: usize = ETH_HDR_LEN + 12;
const IPV4_CSUM_OFF: usize = ETH_HDR_LEN + 10;
const ETH_P_IP: u16 = 0x0800;
const ETH_P_ARP: u16 = 0x0806;
const IPPROTO_ICMP: u8 = 1;
const IPPROTO_TCP: u8 = 6;
const IPPROTO_UDP: u8 = 17;
const ICMP_ECHO: u8 = 8;
const ICMP_ECHOREPLY: u8 = 0;
const BPF_F_PSEUDO_HDR: u64 = 1 << 4;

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

#[repr(C)]
#[derive(Clone, Copy)]
struct Scratch {
    ct_key: CtKey,
    ct_val: CtVal,
    svc_key: ServiceKey,
    be_key: BackendKey,
}

#[map]
static SCRATCH: PerCpuArray<Scratch> = PerCpuArray::with_max_entries(1, 0);

fn scratch() -> Result<*mut Scratch, u32> {
    SCRATCH.get_ptr_mut(0).ok_or(DROP_PARSE)
}

#[classifier]
pub fn from_container(ctx: TcContext) -> i32 {
    match try_from_container(&ctx) {
        Ok(action) => action,
        Err(reason) => {
            bump_drop(reason);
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
            reverse_nat(ctx)?;
            service_nat(ctx)?;
            forward_ipv4(ctx, true)
        }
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
    }
    bump_pass();
    Ok(TC_ACT_OK)
}

fn try_from_overlay(ctx: &TcContext) -> Result<i32, u32> {
    let eth_proto = u16::from_be(load::<u16>(ctx, 12)?);
    match eth_proto {
        ETH_P_IP => {
            reverse_nat(ctx)?;
            forward_ipv4(ctx, false)
        }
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
    }

    if let Some(cfg) = NODECFG.get(0) {
        if dest != cfg.gateway && ipv4_in_prefix(dest, cfg.network, cfg.prefix) {
            return Err(DROP_UNKNOWN_LOCAL);
        }
        if !allow_overlay {
            return Err(DROP_UNKNOWN_LOCAL);
        }
    }

    bump_pass();
    Ok(TC_ACT_OK)
}

fn service_nat(ctx: &TcContext) -> Result<(), u32> {
    let proto = load::<u8>(ctx, ETH_HDR_LEN + 9)?;
    if proto != IPPROTO_TCP && proto != IPPROTO_UDP && proto != IPPROTO_ICMP {
        return Ok(());
    }
    let src = ipv4_bits(load::<[u8; 4]>(ctx, IPV4_SRC_OFF)?);
    let dst = ipv4_bits(load::<[u8; 4]>(ctx, IPV4_DST_OFF)?);
    let (sport, dport) = l4_ports(ctx, proto)?;
    let scratch = scratch()?;
    unsafe {
        (*scratch).ct_key = CtKey {
            src,
            dst,
            sport,
            dport,
            proto,
            pad: 0,
        };
    }
    if let Some(ct) = unsafe { CT_FWD.get(&(*scratch).ct_key) } {
        apply_dnat(ctx, proto, dst, dport, ct.xlate_ip, ct.xlate_port)?;
        if ct.flags & CT_FLAG_HAIRPIN != 0 {
            let gw = NODECFG.get(0).map(|c| c.gateway).unwrap_or(0);
            apply_snat(ctx, proto, src, sport, gw, sport)?;
        }
        return Ok(());
    }

    unsafe {
        (*scratch).svc_key = ServiceKey {
            vip: dst,
            port: dport,
            proto,
            pad: 0,
        };
    }
    let Some(svc) = (unsafe { SERVICES.get(&(*scratch).svc_key) }) else {
        return Ok(());
    };
    if svc.count == 0 {
        return Err(DROP_SERVICE);
    }
    let slot = select_backend(src, sport, dst, dport, svc.count);
    unsafe {
        (*scratch).be_key = BackendKey { id: svc.id, slot };
    }
    let backend = unsafe { BACKENDS.get(&(*scratch).be_key) }.ok_or(DROP_SERVICE)?;
    let backend_ip = backend.ip;
    let backend_port = if proto == IPPROTO_ICMP {
        dport
    } else {
        backend.port
    };
    apply_dnat(ctx, proto, dst, dport, backend_ip, backend_port)?;

    let mut flags = 0u16;
    let mut rev_dst = src;
    let mut fwd_sport = sport;
    if backend_ip == src {
        let gw = NODECFG.get(0).map(|c| c.gateway).ok_or(DROP_SERVICE)?;
        apply_snat(ctx, proto, src, sport, gw, sport)?;
        flags |= CT_FLAG_HAIRPIN;
        rev_dst = gw;
        fwd_sport = sport;
    }

    unsafe {
        (*scratch).ct_key = CtKey {
            src,
            dst,
            sport: fwd_sport,
            dport,
            proto,
            pad: 0,
        };
        (*scratch).ct_val = CtVal {
            xlate_ip: backend_ip,
            client_ip: src,
            xlate_port: backend_port,
            client_port: sport,
            flags,
            pad: 0,
        };
    }
    let _ = CT_FWD.insert(unsafe { &(*scratch).ct_key }, unsafe { &(*scratch).ct_val }, 0);
    unsafe {
        (*scratch).ct_key = CtKey {
            src: backend_ip,
            dst: rev_dst,
            sport: backend_port,
            dport: sport,
            proto,
            pad: 0,
        };
        (*scratch).ct_val = CtVal {
            xlate_ip: dst,
            client_ip: src,
            xlate_port: dport,
            client_port: sport,
            flags,
            pad: 0,
        };
    }
    let _ = CT_REV.insert(unsafe { &(*scratch).ct_key }, unsafe { &(*scratch).ct_val }, 0);
    Ok(())
}

fn reverse_nat(ctx: &TcContext) -> Result<(), u32> {
    let proto = load::<u8>(ctx, ETH_HDR_LEN + 9)?;
    if proto != IPPROTO_TCP && proto != IPPROTO_UDP && proto != IPPROTO_ICMP {
        return Ok(());
    }
    if proto == IPPROTO_ICMP {
        return reverse_icmp(ctx);
    }
    let src = ipv4_bits(load::<[u8; 4]>(ctx, IPV4_SRC_OFF)?);
    let dst = ipv4_bits(load::<[u8; 4]>(ctx, IPV4_DST_OFF)?);
    let (sport, dport) = l4_ports(ctx, proto)?;
    let scratch = scratch()?;
    unsafe {
        (*scratch).ct_key = CtKey {
            src,
            dst,
            sport,
            dport,
            proto,
            pad: 0,
        };
    }
    let Some(ct) = (unsafe { CT_REV.get(&(*scratch).ct_key) }) else {
        return Ok(());
    };
    apply_snat(ctx, proto, src, sport, ct.xlate_ip, ct.xlate_port)?;
    if ct.flags & CT_FLAG_HAIRPIN != 0 {
        apply_dnat(ctx, proto, dst, dport, ct.client_ip, ct.client_port)?;
    }
    Ok(())
}

fn reverse_icmp(ctx: &TcContext) -> Result<(), u32> {
    let icmp_type = load::<u8>(ctx, ETH_HDR_LEN + IPV4_HDR_LEN)?;
    if icmp_type != ICMP_ECHO && icmp_type != ICMP_ECHOREPLY {
        return Ok(());
    }
    let src = ipv4_bits(load::<[u8; 4]>(ctx, IPV4_SRC_OFF)?);
    let dst = ipv4_bits(load::<[u8; 4]>(ctx, IPV4_DST_OFF)?);
    let ident = u16::from_be(load::<u16>(ctx, ETH_HDR_LEN + IPV4_HDR_LEN + 4)?);
    let scratch = scratch()?;
    unsafe {
        (*scratch).ct_key = CtKey {
            src,
            dst,
            sport: ident,
            dport: ident,
            proto: IPPROTO_ICMP,
            pad: 0,
        };
    }
    let Some(ct) = (unsafe { CT_REV.get(&(*scratch).ct_key) }) else {
        return Ok(());
    };
    apply_snat(ctx, IPPROTO_ICMP, src, ident, ct.xlate_ip, ident)?;
    if ct.flags & CT_FLAG_HAIRPIN != 0 {
        apply_dnat(ctx, IPPROTO_ICMP, dst, ident, ct.client_ip, ident)?;
    }
    Ok(())
}

fn l4_ports(ctx: &TcContext, proto: u8) -> Result<(u16, u16), u32> {
    if proto == IPPROTO_ICMP {
        let ident = u16::from_be(load::<u16>(ctx, ETH_HDR_LEN + IPV4_HDR_LEN + 4)?);
        return Ok((ident, ident));
    }
    let sport = u16::from_be(load::<u16>(ctx, ETH_HDR_LEN + IPV4_HDR_LEN)?);
    let dport = u16::from_be(load::<u16>(ctx, ETH_HDR_LEN + IPV4_HDR_LEN + 2)?);
    Ok((sport, dport))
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

fn apply_dnat(
    ctx: &TcContext,
    proto: u8,
    old_ip: u32,
    old_port: u16,
    new_ip: u32,
    new_port: u16,
) -> Result<(), u32> {
    if old_ip != new_ip {
        rewrite_ip(ctx, IPV4_DST_OFF, old_ip, new_ip, proto)?;
    }
    if proto != IPPROTO_ICMP && old_port != new_port {
        rewrite_port(
            ctx,
            ETH_HDR_LEN + IPV4_HDR_LEN + 2,
            old_port,
            new_port,
            proto,
        )?;
    }
    Ok(())
}

fn apply_snat(
    ctx: &TcContext,
    proto: u8,
    old_ip: u32,
    old_port: u16,
    new_ip: u32,
    new_port: u16,
) -> Result<(), u32> {
    if old_ip != new_ip {
        rewrite_ip(ctx, IPV4_SRC_OFF, old_ip, new_ip, proto)?;
    }
    if proto != IPPROTO_ICMP && old_port != new_port {
        rewrite_port(ctx, ETH_HDR_LEN + IPV4_HDR_LEN, old_port, new_port, proto)?;
    }
    Ok(())
}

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
    let csum_off = l4_csum_offset(proto);
    if csum_off != 0 {
        let _ = ctx.l4_csum_replace(csum_off, old_be as u64, new_be as u64, 4 | BPF_F_PSEUDO_HDR);
    }
    ctx.store(offset, &new_ip.to_be_bytes(), 0)
        .map_err(|_| DROP_PARSE)?;
    Ok(())
}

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
    let ifindex = ep.ifindex;
    let pod_mac = ep.pod_mac;
    ctx.store(0, &pod_mac, 0).map_err(|_| DROP_REDIRECT)?;
    let ret = unsafe { bpf_redirect_peer(ifindex, 0) };
    if ret == i64::from(TC_ACT_REDIRECT) {
        bump_pass();
        return Ok(TC_ACT_REDIRECT as i32);
    }
    Err(DROP_REDIRECT)
}

fn encap_remote(ctx: &TcContext, underlay: u32) -> Result<i32, u32> {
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
fn load<T>(ctx: &TcContext, offset: usize) -> Result<T, u32> {
    ctx.load(offset).map_err(|_| DROP_PARSE)
}

fn bump_pass() {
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

#[panic_handler]
fn panic(_info: &core::panic::PanicInfo) -> ! {
    loop {}
}
