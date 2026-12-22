use std::collections::HashMap as StdHashMap;
use std::ffi::CString;
use std::fs;
use std::net::{Ipv4Addr, Ipv6Addr};
use std::path::{Path, PathBuf};

use anyhow::{anyhow, Context, Result};
use aya::maps::lpm_trie::{Key, LpmTrie};
use aya::maps::{Array, HashMap, MapData, MapError, RingBuf};
use aya::programs::links::FdLink;
use aya::programs::{tc, SchedClassifier, TcAttachType};
use aya::{Ebpf, EbpfLoader};
use pertisk_common::{
    ipv4_lpm_data, Addr6, BackendKey, BackendVal, BackendVal6, Config, CtKey, CtKey6, CtVal,
    CtVal6, EndpointV4, EndpointV6, FlowKey, FlowStat, NodeCfg, NodeCfg6, PolicyAllowKey,
    PolicyAllowKey6, PolicyAllowVal, PolicyCidrVal, PolicyCtVal, PolicyEp, PolicyLpmData,
    PolicyLpmData6, PolicyPortKey, RemoteNode, ServiceKey, ServiceKey6, ServiceVal, DROP_SLOTS,
    ENDPOINT_MAP_MAX, GENEVE_VNI, MAP_ABI, MAP_ABI_VERSION, MAP_BACKENDS, MAP_BACKENDS6,
    MAP_CT_FWD, MAP_CT_FWD6, MAP_CT_REV, MAP_CT_REV6, MAP_DROP_COUNT, MAP_ENDPOINTS,
    MAP_ENDPOINTS6, MAP_EVENTS, MAP_FLOWS, MAP_FLOW_CFG, MAP_FLOW_TRACK, MAP_IFACE_ADDR,
    MAP_IFACE_ADDR6, MAP_NODECFG, MAP_NODECFG6, MAP_NODE_IP, MAP_NODE_IP6, MAP_PASS_COUNT,
    MAP_POLICY_ALLOW, MAP_POLICY_CIDR_EG, MAP_POLICY_CIDR_EG6, MAP_POLICY_CIDR_IN,
    MAP_POLICY_CIDR_IN6, MAP_POLICY_CT, MAP_POLICY_CT6, MAP_POLICY_EG, MAP_POLICY_EG6,
    MAP_POLICY_EP, MAP_POLICY_EP6, MAP_POLICY_IN, MAP_POLICY_IN6, MAP_POLICY_PORT, MAP_ROUTES,
    MAP_ROUTES6, MAP_SERVICES, MAP_SERVICES6, MAX_BACKENDS, OVERLAY_IFACE, PROG_FROM_CONTAINER,
    PROG_FROM_OVERLAY, PROG_FROM_UPLINK, PROG_TO_CONTAINER, PROG_TO_UPLINK,
};

use super::stale_ct::LiveBackends;
use crate::peers::{self, Peer};
use tracing::info;

#[repr(transparent)]
#[derive(Clone, Copy)]
struct EndpointVal(EndpointV4);

unsafe impl aya::Pod for EndpointVal {}

#[repr(transparent)]
#[derive(Clone, Copy)]
struct NodeCfgVal(NodeCfg);

unsafe impl aya::Pod for NodeCfgVal {}

#[repr(transparent)]
#[derive(Clone, Copy)]
struct RemoteVal(RemoteNode);

unsafe impl aya::Pod for RemoteVal {}

#[repr(transparent)]
#[derive(Clone, Copy)]
struct ServiceKeyVal(ServiceKey);
unsafe impl aya::Pod for ServiceKeyVal {}

#[repr(transparent)]
#[derive(Clone, Copy)]
struct ServiceValWrap(ServiceVal);
unsafe impl aya::Pod for ServiceValWrap {}

#[repr(transparent)]
#[derive(Clone, Copy)]
struct BackendKeyVal(BackendKey);
unsafe impl aya::Pod for BackendKeyVal {}

#[repr(transparent)]
#[derive(Clone, Copy)]
struct BackendValWrap(BackendVal);
unsafe impl aya::Pod for BackendValWrap {}

#[repr(transparent)]
#[derive(Clone, Copy)]
struct PolicyEpVal(PolicyEp);
unsafe impl aya::Pod for PolicyEpVal {}

#[repr(transparent)]
#[derive(Clone, Copy)]
struct PolicyAllowKeyVal(PolicyAllowKey);
unsafe impl aya::Pod for PolicyAllowKeyVal {}

#[repr(transparent)]
#[derive(Clone, Copy)]
struct PolicyAllowValWrap(PolicyAllowVal);
unsafe impl aya::Pod for PolicyAllowValWrap {}

#[repr(transparent)]
#[derive(Clone, Copy)]
struct PolicyLpmVal(PolicyLpmData);
unsafe impl aya::Pod for PolicyLpmVal {}

#[repr(transparent)]
#[derive(Clone, Copy)]
struct PolicyCidrValWrap(PolicyCidrVal);
unsafe impl aya::Pod for PolicyCidrValWrap {}

#[repr(transparent)]
#[derive(Clone, Copy)]
struct PolicyPortKeyVal(PolicyPortKey);
unsafe impl aya::Pod for PolicyPortKeyVal {}

#[repr(transparent)]
#[derive(Clone, Copy)]
struct CtKeyVal(CtKey);
unsafe impl aya::Pod for CtKeyVal {}

#[repr(transparent)]
#[derive(Clone, Copy)]
struct PolicyCtValWrap(PolicyCtVal);
unsafe impl aya::Pod for PolicyCtValWrap {}

#[repr(transparent)]
#[derive(Clone, Copy)]
struct CtValWrap(CtVal);
unsafe impl aya::Pod for CtValWrap {}

#[repr(transparent)]
#[derive(Clone, Copy)]
struct CtVal6Wrap(CtVal6);
unsafe impl aya::Pod for CtVal6Wrap {}

#[repr(transparent)]
#[derive(Clone, Copy)]
struct Addr6Val(Addr6);
unsafe impl aya::Pod for Addr6Val {}

#[repr(transparent)]
#[derive(Clone, Copy)]
struct EndpointV6Val(EndpointV6);
unsafe impl aya::Pod for EndpointV6Val {}

#[repr(transparent)]
#[derive(Clone, Copy)]
struct NodeCfg6Val(NodeCfg6);
unsafe impl aya::Pod for NodeCfg6Val {}

#[repr(transparent)]
#[derive(Clone, Copy)]
struct ServiceKey6Val(ServiceKey6);
unsafe impl aya::Pod for ServiceKey6Val {}

#[repr(transparent)]
#[derive(Clone, Copy)]
struct BackendVal6Wrap(BackendVal6);
unsafe impl aya::Pod for BackendVal6Wrap {}

#[repr(transparent)]
#[derive(Clone, Copy)]
struct PolicyAllowKey6Val(PolicyAllowKey6);
unsafe impl aya::Pod for PolicyAllowKey6Val {}

#[repr(transparent)]
#[derive(Clone, Copy)]
struct PolicyLpm6Val(PolicyLpmData6);
unsafe impl aya::Pod for PolicyLpm6Val {}

#[repr(transparent)]
#[derive(Clone, Copy)]
struct CtKey6Val(CtKey6);
unsafe impl aya::Pod for CtKey6Val {}

#[repr(transparent)]
#[derive(Clone, Copy)]
struct Addr6Bytes([u8; 16]);
unsafe impl aya::Pod for Addr6Bytes {}

#[repr(transparent)]
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct FlowKeyVal(pub FlowKey);
unsafe impl aya::Pod for FlowKeyVal {}

#[repr(transparent)]
#[derive(Clone, Copy)]
pub struct FlowStatVal(pub FlowStat);
unsafe impl aya::Pod for FlowStatVal {}

pub struct FlowMaps {
    pub ring: RingBuf<MapData>,
    pub track: HashMap<MapData, FlowKeyVal, FlowStatVal>,
}

#[derive(Clone, Debug, Default)]
pub struct PolicyProgram {
    pub endpoints: StdHashMap<u32, PolicyEp>,
    pub ingress_allows: StdHashMap<PolicyAllowKey, PolicyAllowVal>,
    pub egress_allows: StdHashMap<PolicyAllowKey, PolicyAllowVal>,
    pub ingress_cidrs: StdHashMap<(PolicyLpmData, u32), PolicyCidrVal>,
    pub egress_cidrs: StdHashMap<(PolicyLpmData, u32), PolicyCidrVal>,
    pub ports: StdHashMap<PolicyPortKey, u8>,
    pub endpoints6: StdHashMap<[u8; 16], PolicyEp>,
    pub ingress_allows6: StdHashMap<PolicyAllowKey6, PolicyAllowVal>,
    pub egress_allows6: StdHashMap<PolicyAllowKey6, PolicyAllowVal>,
    pub ingress_cidrs6: StdHashMap<(PolicyLpmData6, u32), PolicyCidrVal>,
    pub egress_cidrs6: StdHashMap<(PolicyLpmData6, u32), PolicyCidrVal>,
}

#[derive(Clone, Debug)]
pub struct ServiceProgram6 {
    pub vip: Ipv6Addr,
    pub port: u16,
    pub proto: u8,
    pub id: u32,
    pub backends: Vec<(Ipv6Addr, u16)>,
}

#[derive(Clone, Debug)]
pub struct ServiceProgram {
    pub vip: Ipv4Addr,
    pub port: u16,
    pub proto: u8,
    pub id: u32,
    pub backends: Vec<(Ipv4Addr, u16)>,
}

#[derive(Clone, Debug)]
pub struct EndpointDump {
    pub ip: Ipv4Addr,
    pub ifindex: u32,
    pub host_mac: [u8; 6],
    pub pod_mac: [u8; 6],
}

#[derive(Clone, Debug)]
pub struct ServiceDump {
    pub vip: Ipv4Addr,
    pub port: u16,
    pub proto: u8,
    pub backends: Vec<(Ipv4Addr, u16)>,
}

#[derive(Clone, Debug)]
pub struct PolicyAllowDump {
    pub owner: Ipv4Addr,
    pub peer: Ipv4Addr,
    pub port: u16,
    pub proto: u8,
    pub direction: String,
}

pub struct Dataplane {
    bpf: Ebpf,
    pin_path: PathBuf,
    attached: Vec<u32>,
    overlay_ifindex: u32,
    snat_ip: Ipv4Addr,
    uplink_ifindex: u32,
    uplinks_attached: bool,
}

impl Dataplane {
    pub fn load(cfg: &Config, overlay_ifindex: u32) -> Result<Self> {
        ensure_bpffs()?;
        fs::create_dir_all(&cfg.pin_path)
            .with_context(|| format!("create pin dir {}", cfg.pin_path.display()))?;
        fs::create_dir_all(cfg.pin_path.join("links"))?;
        fs::create_dir_all(cfg.pin_path.join("progs"))?;

        if !cfg.ebpf_object.exists() {
            anyhow::bail!(
                "eBPF object {} not found; set PERTISK_EBPF_OBJECT",
                cfg.ebpf_object.display()
            );
        }

        let mut bpf = EbpfLoader::new()
            .default_map_pin_directory(&cfg.pin_path)
            .load_file(&cfg.ebpf_object)
            .with_context(|| format!("load {}", cfg.ebpf_object.display()))?;

        check_abi(&mut bpf)?;
        load_and_pin_program(&mut bpf, PROG_FROM_CONTAINER, &cfg.pin_path)?;
        load_and_pin_program(&mut bpf, PROG_TO_CONTAINER, &cfg.pin_path)?;
        load_and_pin_program(&mut bpf, PROG_FROM_OVERLAY, &cfg.pin_path)?;
        load_and_pin_program(&mut bpf, PROG_FROM_UPLINK, &cfg.pin_path)?;
        load_and_pin_program(&mut bpf, PROG_TO_UPLINK, &cfg.pin_path)?;
        clear_link_pins(&cfg.pin_path)?;
        write_abi(&mut bpf)?;
        let (_uplink_name, uplink_ifindex, snat_ip) = crate::net::default_uplink()?;
        write_nodecfg(&mut bpf, cfg, overlay_ifindex, snat_ip, uplink_ifindex)?;
        write_nodecfg6(&mut bpf, cfg)?;
        write_flow_cfg(&mut bpf, cfg)?;

        info!(
            pin = %cfg.pin_path.display(),
            object = %cfg.ebpf_object.display(),
            max_endpoints = ENDPOINT_MAP_MAX,
            overlay_ifindex,
            "eBPF dataplane loaded"
        );

        let mut dp = Self {
            bpf,
            pin_path: cfg.pin_path.clone(),
            attached: Vec::new(),
            overlay_ifindex,
            snat_ip,
            uplink_ifindex,
            uplinks_attached: false,
        };
        dp.attach_overlay(overlay_ifindex)?;
        dp.attach_uplinks()?;
        dp.replace_node_ips(&[snat_ip])?;
        dp.uplinks_attached = true;
        dp.pin_service_maps()?;
        dp.pin_policy_maps()?;
        dp.pin_ipv6_maps()?;
        let _: Array<_, u64> = Array::try_from(
            dp.bpf
                .map(MAP_POLICY_ALLOW)
                .ok_or_else(|| anyhow!("missing {MAP_POLICY_ALLOW} map"))?,
        )?;
        Ok(dp)
    }

    pub fn take_ringbuf(&mut self) -> Result<RingBuf<MapData>> {
        let map = self
            .bpf
            .take_map(MAP_EVENTS)
            .ok_or_else(|| anyhow!("missing {MAP_EVENTS} map"))?;
        RingBuf::try_from(map).map_err(|err: MapError| anyhow!(err))
    }

    pub fn take_flow_maps(&mut self) -> Result<FlowMaps> {
        let ring = self
            .bpf
            .take_map(MAP_FLOWS)
            .ok_or_else(|| anyhow!("missing {MAP_FLOWS} map"))?;
        let track = self
            .bpf
            .take_map(MAP_FLOW_TRACK)
            .ok_or_else(|| anyhow!("missing {MAP_FLOW_TRACK} map"))?;
        Ok(FlowMaps {
            ring: RingBuf::try_from(ring)?,
            track: HashMap::try_from(track)?,
        })
    }

    fn pin_policy_maps(&mut self) -> Result<()> {
        let _: HashMap<_, u32, PolicyEpVal> = HashMap::try_from(
            self.bpf
                .map_mut(MAP_POLICY_EP)
                .ok_or_else(|| anyhow!("missing {MAP_POLICY_EP} map"))?,
        )?;
        let _: HashMap<_, PolicyAllowKeyVal, PolicyAllowValWrap> = HashMap::try_from(
            self.bpf
                .map_mut(MAP_POLICY_IN)
                .ok_or_else(|| anyhow!("missing {MAP_POLICY_IN} map"))?,
        )?;
        let _: HashMap<_, PolicyAllowKeyVal, PolicyAllowValWrap> = HashMap::try_from(
            self.bpf
                .map_mut(MAP_POLICY_EG)
                .ok_or_else(|| anyhow!("missing {MAP_POLICY_EG} map"))?,
        )?;
        let _: LpmTrie<_, PolicyLpmVal, PolicyCidrValWrap> = LpmTrie::try_from(
            self.bpf
                .map_mut(MAP_POLICY_CIDR_IN)
                .ok_or_else(|| anyhow!("missing {MAP_POLICY_CIDR_IN} map"))?,
        )?;
        let _: LpmTrie<_, PolicyLpmVal, PolicyCidrValWrap> = LpmTrie::try_from(
            self.bpf
                .map_mut(MAP_POLICY_CIDR_EG)
                .ok_or_else(|| anyhow!("missing {MAP_POLICY_CIDR_EG} map"))?,
        )?;
        let _: HashMap<_, PolicyPortKeyVal, u8> = HashMap::try_from(
            self.bpf
                .map_mut(MAP_POLICY_PORT)
                .ok_or_else(|| anyhow!("missing {MAP_POLICY_PORT} map"))?,
        )?;
        let _: HashMap<_, CtKeyVal, PolicyCtValWrap> = HashMap::try_from(
            self.bpf
                .map_mut(MAP_POLICY_CT)
                .ok_or_else(|| anyhow!("missing {MAP_POLICY_CT} map"))?,
        )?;
        Ok(())
    }

    pub fn replace_policy(&mut self, policy: &PolicyProgram) -> Result<()> {
        {
            let mut ep_map: HashMap<_, u32, PolicyEpVal> = HashMap::try_from(
                self.bpf
                    .map_mut(MAP_POLICY_EP)
                    .ok_or_else(|| anyhow!("missing {MAP_POLICY_EP} map"))?,
            )?;
            for (ip, ep) in &policy.endpoints {
                ep_map.insert(ip, &PolicyEpVal(*ep), 0)?;
            }
        }
        replace_allow_map(self, MAP_POLICY_IN, &policy.ingress_allows)?;
        replace_allow_map(self, MAP_POLICY_EG, &policy.egress_allows)?;
        replace_cidr_map(self, MAP_POLICY_CIDR_IN, &policy.ingress_cidrs)?;
        replace_cidr_map(self, MAP_POLICY_CIDR_EG, &policy.egress_cidrs)?;
        {
            let mut port_map: HashMap<_, PolicyPortKeyVal, u8> = HashMap::try_from(
                self.bpf
                    .map_mut(MAP_POLICY_PORT)
                    .ok_or_else(|| anyhow!("missing {MAP_POLICY_PORT} map"))?,
            )?;
            let existing: Vec<PolicyPortKeyVal> = port_map.keys().collect::<Result<Vec<_>, _>>()?;
            for (key, val) in &policy.ports {
                port_map.insert(&PolicyPortKeyVal(*key), val, 0)?;
            }
            for key in existing {
                if !policy.ports.contains_key(&key.0) {
                    let _ = port_map.remove(&key);
                }
            }
        }
        {
            let mut ep_map: HashMap<_, u32, PolicyEpVal> = HashMap::try_from(
                self.bpf
                    .map_mut(MAP_POLICY_EP)
                    .ok_or_else(|| anyhow!("missing {MAP_POLICY_EP} map"))?,
            )?;
            let existing: Vec<u32> = ep_map.keys().collect::<Result<Vec<_>, _>>()?;
            for ip in existing {
                if !policy.endpoints.contains_key(&ip) {
                    let _ = ep_map.remove(&ip);
                }
            }
        }
        flush_policy_ct(self)?;
        self.replace_policy6(policy)?;
        info!(
            endpoints = policy.endpoints.len(),
            ingress = policy.ingress_allows.len(),
            egress = policy.egress_allows.len(),
            endpoints6 = policy.endpoints6.len(),
            "programmed NetworkPolicy maps"
        );
        Ok(())
    }

    fn pin_service_maps(&mut self) -> Result<()> {
        let _: HashMap<_, ServiceKeyVal, ServiceValWrap> = HashMap::try_from(
            self.bpf
                .map_mut(MAP_SERVICES)
                .ok_or_else(|| anyhow!("missing {MAP_SERVICES} map"))?,
        )?;
        let _: HashMap<_, BackendKeyVal, BackendValWrap> = HashMap::try_from(
            self.bpf
                .map_mut(MAP_BACKENDS)
                .ok_or_else(|| anyhow!("missing {MAP_BACKENDS} map"))?,
        )?;
        Ok(())
    }

    fn pin_ipv6_maps(&mut self) -> Result<()> {
        let _: HashMap<_, Addr6Val, EndpointV6Val> = HashMap::try_from(
            self.bpf
                .map_mut(MAP_ENDPOINTS6)
                .ok_or_else(|| anyhow!("missing {MAP_ENDPOINTS6} map"))?,
        )?;
        let _: Array<_, NodeCfg6Val> = Array::try_from(
            self.bpf
                .map_mut(MAP_NODECFG6)
                .ok_or_else(|| anyhow!("missing {MAP_NODECFG6} map"))?,
        )?;
        let _: HashMap<_, ServiceKey6Val, ServiceValWrap> = HashMap::try_from(
            self.bpf
                .map_mut(MAP_SERVICES6)
                .ok_or_else(|| anyhow!("missing {MAP_SERVICES6} map"))?,
        )?;
        let _: HashMap<_, BackendKeyVal, BackendVal6Wrap> = HashMap::try_from(
            self.bpf
                .map_mut(MAP_BACKENDS6)
                .ok_or_else(|| anyhow!("missing {MAP_BACKENDS6} map"))?,
        )?;
        let _: HashMap<_, Addr6Val, PolicyEpVal> = HashMap::try_from(
            self.bpf
                .map_mut(MAP_POLICY_EP6)
                .ok_or_else(|| anyhow!("missing {MAP_POLICY_EP6} map"))?,
        )?;
        let _: HashMap<_, Addr6Val, u32> = HashMap::try_from(
            self.bpf
                .map_mut(MAP_NODE_IP6)
                .ok_or_else(|| anyhow!("missing {MAP_NODE_IP6} map"))?,
        )?;
        Ok(())
    }

    pub fn replace_services6(&mut self, services: &[ServiceProgram6]) -> Result<()> {
        {
            let mut svc_map: HashMap<_, ServiceKey6Val, ServiceValWrap> = HashMap::try_from(
                self.bpf
                    .map_mut(MAP_SERVICES6)
                    .ok_or_else(|| anyhow!("missing {MAP_SERVICES6} map"))?,
            )?;
            let existing_svc: Vec<ServiceKey6Val> =
                svc_map.keys().collect::<Result<Vec<_>, _>>()?;
            for key in existing_svc {
                let _ = svc_map.remove(&key);
            }
            for svc in services {
                let count = svc.backends.len().min(MAX_BACKENDS as usize) as u32;
                if count == 0 {
                    continue;
                }
                svc_map.insert(
                    &ServiceKey6Val(ServiceKey6 {
                        vip: svc.vip.octets(),
                        port: svc.port,
                        proto: svc.proto,
                        pad: 0,
                    }),
                    &ServiceValWrap(ServiceVal { id: svc.id, count }),
                    0,
                )?;
            }
        }
        {
            let mut backend_map: HashMap<_, BackendKeyVal, BackendVal6Wrap> = HashMap::try_from(
                self.bpf
                    .map_mut(MAP_BACKENDS6)
                    .ok_or_else(|| anyhow!("missing {MAP_BACKENDS6} map"))?,
            )?;
            let existing_be: Vec<BackendKeyVal> =
                backend_map.keys().collect::<Result<Vec<_>, _>>()?;
            for key in existing_be {
                let _ = backend_map.remove(&key);
            }
            for svc in services {
                for (slot, (ip, port)) in
                    svc.backends.iter().take(MAX_BACKENDS as usize).enumerate()
                {
                    backend_map.insert(
                        &BackendKeyVal(BackendKey {
                            id: svc.id,
                            slot: slot as u32,
                        }),
                        &BackendVal6Wrap(BackendVal6 {
                            ip: ip.octets(),
                            port: *port,
                            pad: 0,
                        }),
                        0,
                    )?;
                }
            }
        }
        let mut live = LiveBackends::new();
        for svc in services {
            live.insert(
                (svc.vip.octets(), svc.port, svc.proto),
                svc.backends
                    .iter()
                    .take(MAX_BACKENDS as usize)
                    .map(|(ip, port)| (ip.octets(), *port)),
            );
        }
        let stale = prune_ct::<CtKey6Val, CtVal6Wrap>(self, MAP_CT_FWD6, |k, v| {
            !live.contains(
                (k.0.dst, k.0.dport, k.0.proto),
                (v.0.xlate_ip, v.0.xlate_port),
            )
        })? + prune_ct::<CtKey6Val, CtVal6Wrap>(self, MAP_CT_REV6, |k, v| {
            !live.contains(
                (v.0.xlate_ip, v.0.xlate_port, k.0.proto),
                (k.0.src, k.0.sport),
            )
        })?;
        info!(
            services = services.len(),
            stale_ct = stale,
            "programmed IPv6 ClusterIP services"
        );
        Ok(())
    }

    fn replace_policy6(&mut self, policy: &PolicyProgram) -> Result<()> {
        {
            let mut ep_map: HashMap<_, Addr6Val, PolicyEpVal> = HashMap::try_from(
                self.bpf
                    .map_mut(MAP_POLICY_EP6)
                    .ok_or_else(|| anyhow!("missing {MAP_POLICY_EP6} map"))?,
            )?;
            for (ip, ep) in &policy.endpoints6 {
                ep_map.insert(&Addr6Val(Addr6(*ip)), &PolicyEpVal(*ep), 0)?;
            }
            let existing: Vec<Addr6Val> = ep_map.keys().collect::<Result<Vec<_>, _>>()?;
            for key in existing {
                if !policy.endpoints6.contains_key(&key.0 .0) {
                    let _ = ep_map.remove(&key);
                }
            }
        }
        replace_allow_map6(self, MAP_POLICY_IN6, &policy.ingress_allows6)?;
        replace_allow_map6(self, MAP_POLICY_EG6, &policy.egress_allows6)?;
        replace_cidr_map6(self, MAP_POLICY_CIDR_IN6, &policy.ingress_cidrs6)?;
        replace_cidr_map6(self, MAP_POLICY_CIDR_EG6, &policy.egress_cidrs6)?;
        flush_policy_ct6(self)?;
        Ok(())
    }

    pub fn replace_services(&mut self, services: &[ServiceProgram]) -> Result<()> {
        {
            let mut svc_map: HashMap<_, ServiceKeyVal, ServiceValWrap> = HashMap::try_from(
                self.bpf
                    .map_mut(MAP_SERVICES)
                    .ok_or_else(|| anyhow!("missing {MAP_SERVICES} map"))?,
            )?;
            let existing_svc: Vec<ServiceKeyVal> = svc_map.keys().collect::<Result<Vec<_>, _>>()?;
            for key in existing_svc {
                let _ = svc_map.remove(&key);
            }
            for svc in services {
                let count = svc.backends.len().min(MAX_BACKENDS as usize) as u32;
                if count == 0 {
                    continue;
                }
                svc_map.insert(
                    &ServiceKeyVal(ServiceKey {
                        vip: u32::from(svc.vip),
                        port: svc.port,
                        proto: svc.proto,
                        pad: 0,
                    }),
                    &ServiceValWrap(ServiceVal { id: svc.id, count }),
                    0,
                )?;
            }
        }
        {
            let mut backend_map: HashMap<_, BackendKeyVal, BackendValWrap> = HashMap::try_from(
                self.bpf
                    .map_mut(MAP_BACKENDS)
                    .ok_or_else(|| anyhow!("missing {MAP_BACKENDS} map"))?,
            )?;
            let existing_be: Vec<BackendKeyVal> =
                backend_map.keys().collect::<Result<Vec<_>, _>>()?;
            for key in existing_be {
                let _ = backend_map.remove(&key);
            }
            for svc in services {
                for (slot, (ip, port)) in
                    svc.backends.iter().take(MAX_BACKENDS as usize).enumerate()
                {
                    backend_map.insert(
                        &BackendKeyVal(BackendKey {
                            id: svc.id,
                            slot: slot as u32,
                        }),
                        &BackendValWrap(BackendVal {
                            ip: u32::from(*ip),
                            port: *port,
                            pad: 0,
                        }),
                        0,
                    )?;
                }
            }
        }
        let mut live = LiveBackends::new();
        for svc in services {
            live.insert(
                (u32::from(svc.vip), svc.port, svc.proto),
                svc.backends
                    .iter()
                    .take(MAX_BACKENDS as usize)
                    .map(|(ip, port)| (u32::from(*ip), *port)),
            );
        }
        let stale = prune_ct::<CtKeyVal, CtValWrap>(self, MAP_CT_FWD, |k, v| {
            !live.contains(
                (k.0.dst, k.0.dport, k.0.proto),
                (v.0.xlate_ip, v.0.xlate_port),
            )
        })? + prune_ct::<CtKeyVal, CtValWrap>(self, MAP_CT_REV, |k, v| {
            !live.contains(
                (v.0.xlate_ip, v.0.xlate_port, k.0.proto),
                (k.0.src, k.0.sport),
            )
        })?;
        info!(
            services = services.len(),
            stale_ct = stale,
            "programmed Service frontends"
        );
        Ok(())
    }

    pub fn apply_config(&mut self, cfg: &Config) -> Result<()> {
        write_nodecfg(
            &mut self.bpf,
            cfg,
            self.overlay_ifindex,
            self.snat_ip,
            self.uplink_ifindex,
        )?;
        write_nodecfg6(&mut self.bpf, cfg)?;
        write_flow_cfg(&mut self.bpf, cfg)?;
        if !self.uplinks_attached {
            self.attach_uplinks()?;
            self.uplinks_attached = true;
        }
        Ok(())
    }

    pub fn programs_attached(&self) -> bool {
        !self.attached.is_empty() || self.overlay_ifindex != 0
    }

    pub fn attach_overlay(&mut self, ifindex: u32) -> Result<()> {
        self.attach_named(
            OVERLAY_IFACE,
            ifindex,
            TcAttachType::Ingress,
            "overlay",
            PROG_FROM_OVERLAY,
        )
    }

    pub fn attach_uplinks(&mut self) -> Result<()> {
        let mut uplinks = Vec::new();
        {
            let mut pending = Vec::new();
            for (name, ifindex) in crate::net::masq_ifaces()? {
                let ip = crate::net::iface_ipv4(&name).ok();
                let ip6 = crate::net::iface_ipv6(&name).ok();
                if ip.is_none() && ip6.is_none() {
                    continue;
                }
                let _ = fs::write(format!("/proc/sys/net/ipv4/conf/{name}/rp_filter"), "0");
                let _ = fs::write(format!("/proc/sys/net/ipv4/conf/{name}/accept_local"), "1");
                pending.push((name, ifindex, ip, ip6));
            }
            {
                let mut iface_addr: HashMap<_, u32, u32> = HashMap::try_from(
                    self.bpf
                        .map_mut(MAP_IFACE_ADDR)
                        .ok_or_else(|| anyhow!("missing {MAP_IFACE_ADDR} map"))?,
                )?;
                for (_, ifindex, ip, _) in &pending {
                    if let Some(ip) = ip {
                        iface_addr.insert(ifindex, &u32::from(*ip), 0)?;
                    }
                }
            }
            {
                let mut iface_addr6: HashMap<_, u32, Addr6Val> = HashMap::try_from(
                    self.bpf
                        .map_mut(MAP_IFACE_ADDR6)
                        .ok_or_else(|| anyhow!("missing {MAP_IFACE_ADDR6} map"))?,
                )?;
                for (_, ifindex, _, ip6) in &pending {
                    if let Some(ip6) = ip6 {
                        iface_addr6.insert(ifindex, &Addr6Val(Addr6(ip6.octets())), 0)?;
                    }
                }
            }
            for (name, ifindex, ip, _) in pending {
                uplinks.push((name, ifindex, ip));
            }
        }
        for (name, ifindex, ip) in uplinks {
            self.attach_named(
                &name,
                ifindex,
                TcAttachType::Ingress,
                "uplink",
                PROG_FROM_UPLINK,
            )?;
            self.attach_named(
                &name,
                ifindex,
                TcAttachType::Egress,
                "uplink-eg",
                PROG_TO_UPLINK,
            )?;
            info!(iface = %name, ifindex, snat = ?ip, "attached uplink Service path");
        }
        Ok(())
    }

    pub fn add_peer(&mut self, peer: &Peer) -> Result<()> {
        let (network, prefix) = peers::parse_cidr(&peer.cidr)?;
        let mut routes: LpmTrie<_, u32, RemoteVal> = LpmTrie::try_from(
            self.bpf
                .map_mut(MAP_ROUTES)
                .ok_or_else(|| anyhow!("missing {MAP_ROUTES} map"))?,
        )?;
        let key = Key::new(prefix, ipv4_lpm_data(u32::from(network)));
        routes
            .insert(
                &key,
                &RemoteVal(RemoteNode {
                    underlay: u32::from(peer.underlay),
                }),
                0,
            )
            .with_context(|| format!("insert route {}", peer.cidr))?;
        if !peer.cidr6.is_empty() {
            self.add_peer6(&peer.cidr6, peer.underlay)?;
        }
        self.insert_node_ip(peer.underlay)?;
        info!(cidr = %peer.cidr, underlay = %peer.underlay, "programmed overlay peer");
        Ok(())
    }

    pub fn replace_node_ips(&mut self, ips: &[Ipv4Addr]) -> Result<()> {
        let mut map: HashMap<_, u32, u32> = HashMap::try_from(
            self.bpf
                .map_mut(MAP_NODE_IP)
                .ok_or_else(|| anyhow!("missing {MAP_NODE_IP} map"))?,
        )?;
        let existing: Vec<u32> = map.keys().collect::<Result<Vec<_>, _>>()?;
        for key in existing {
            let _ = map.remove(&key);
        }
        let mut programmed = StdHashMap::new();
        programmed.insert(self.snat_ip, self.snat_ip);
        for ip in ips {
            programmed.insert(*ip, *ip);
        }
        for (ip, underlay) in programmed {
            map.insert(&u32::from(ip), &u32::from(underlay), 0)?;
        }
        Ok(())
    }

    pub fn replace_node_ips6(&mut self, ips: &[(Ipv6Addr, Ipv4Addr)]) -> Result<()> {
        let mut map: HashMap<_, Addr6Val, u32> = HashMap::try_from(
            self.bpf
                .map_mut(MAP_NODE_IP6)
                .ok_or_else(|| anyhow!("missing {MAP_NODE_IP6} map"))?,
        )?;
        let existing: Vec<Addr6Val> = map.keys().collect::<Result<Vec<_>, _>>()?;
        for key in existing {
            let _ = map.remove(&key);
        }
        for (ip, underlay) in ips {
            map.insert(&Addr6Val(Addr6(ip.octets())), &u32::from(*underlay), 0)?;
        }
        if let Ok(local6) = crate::net::iface_ipv6(
            &crate::net::default_uplink()
                .map(|(name, _, _)| name)
                .unwrap_or_else(|_| "eth0".to_string()),
        ) {
            map.insert(
                &Addr6Val(Addr6(local6.octets())),
                &u32::from(self.snat_ip),
                0,
            )?;
        }
        Ok(())
    }

    fn insert_node_ip(&mut self, ip: Ipv4Addr) -> Result<()> {
        let mut map: HashMap<_, u32, u32> = HashMap::try_from(
            self.bpf
                .map_mut(MAP_NODE_IP)
                .ok_or_else(|| anyhow!("missing {MAP_NODE_IP} map"))?,
        )?;
        map.insert(&u32::from(ip), &u32::from(ip), 0)?;
        Ok(())
    }

    fn add_peer6(&mut self, cidr6: &str, underlay: Ipv4Addr) -> Result<()> {
        let (network, prefix) = parse_cidr6_bytes(cidr6)?;
        let mut routes: LpmTrie<_, Addr6Bytes, RemoteVal> = LpmTrie::try_from(
            self.bpf
                .map_mut(MAP_ROUTES6)
                .ok_or_else(|| anyhow!("missing {MAP_ROUTES6} map"))?,
        )?;
        let key = Key::new(prefix, Addr6Bytes(network));
        routes
            .insert(
                &key,
                &RemoteVal(RemoteNode {
                    underlay: u32::from(underlay),
                }),
                0,
            )
            .with_context(|| format!("insert IPv6 route {cidr6}"))?;
        Ok(())
    }

    pub fn del_peer(&mut self, cidr: &str) -> Result<()> {
        let (network, prefix) = peers::parse_cidr(cidr)?;
        let mut routes: LpmTrie<_, u32, RemoteVal> = LpmTrie::try_from(
            self.bpf
                .map_mut(MAP_ROUTES)
                .ok_or_else(|| anyhow!("missing {MAP_ROUTES} map"))?,
        )?;
        let key = Key::new(prefix, ipv4_lpm_data(u32::from(network)));
        let _ = routes.remove(&key);
        info!(%cidr, "removed overlay peer");
        Ok(())
    }

    pub fn del_peer6(&mut self, cidr6: &str) -> Result<()> {
        if cidr6.is_empty() {
            return Ok(());
        }
        let (network, prefix) = parse_cidr6_bytes(cidr6)?;
        let mut routes: LpmTrie<_, Addr6Bytes, RemoteVal> = LpmTrie::try_from(
            self.bpf
                .map_mut(MAP_ROUTES6)
                .ok_or_else(|| anyhow!("missing {MAP_ROUTES6} map"))?,
        )?;
        let key = Key::new(prefix, Addr6Bytes(network));
        let _ = routes.remove(&key);
        Ok(())
    }

    pub fn attach_endpoint(
        &mut self,
        host_veth: &str,
        ifindex: u32,
        ip: Ipv4Addr,
        host_mac: [u8; 6],
        pod_mac: [u8; 6],
        ip6: Option<Ipv6Addr>,
    ) -> Result<()> {
        self.attach_iface(host_veth, ifindex, TcAttachType::Ingress, "from")?;
        self.attach_iface(host_veth, ifindex, TcAttachType::Egress, "to")?;
        let _ = fs::write(
            format!("/proc/sys/net/ipv4/conf/{host_veth}/accept_local"),
            "1",
        );
        let mut endpoints: HashMap<_, u32, EndpointVal> = HashMap::try_from(
            self.bpf
                .map_mut(MAP_ENDPOINTS)
                .ok_or_else(|| anyhow!("missing {MAP_ENDPOINTS} map"))?,
        )?;
        endpoints
            .insert(
                &u32::from(ip),
                &EndpointVal(EndpointV4 {
                    ifindex,
                    host_mac,
                    pod_mac,
                    flags: 0,
                }),
                0,
            )
            .with_context(|| {
                format!("endpoint map full ({ENDPOINT_MAP_MAX} entries) or insert failed for {ip}")
            })?;
        if let Some(ip6) = ip6 {
            let mut endpoints6: HashMap<_, Addr6Val, EndpointV6Val> = HashMap::try_from(
                self.bpf
                    .map_mut(MAP_ENDPOINTS6)
                    .ok_or_else(|| anyhow!("missing {MAP_ENDPOINTS6} map"))?,
            )?;
            endpoints6
                .insert(
                    &Addr6Val(Addr6(ip6.octets())),
                    &EndpointV6Val(EndpointV6 {
                        ifindex,
                        host_mac,
                        pod_mac,
                        flags: 0,
                    }),
                    0,
                )
                .with_context(|| format!("IPv6 endpoint insert failed for {ip6}"))?;
        }
        if !self.attached.contains(&ifindex) {
            self.attached.push(ifindex);
        }
        info!(iface = host_veth, ifindex, %ip, ip6 = ?ip6, "attached TC programs");
        Ok(())
    }

    pub fn detach_endpoint(
        &mut self,
        ifindex: u32,
        ip: Option<Ipv4Addr>,
        ip6: Option<Ipv6Addr>,
    ) -> Result<()> {
        if let Some(ip) = ip {
            if let Some(map) = self.bpf.map_mut(MAP_ENDPOINTS) {
                let mut endpoints: HashMap<_, u32, EndpointVal> = HashMap::try_from(map)?;
                let _ = endpoints.remove(&u32::from(ip));
            }
        }
        if let Some(ip6) = ip6 {
            if let Some(map) = self.bpf.map_mut(MAP_ENDPOINTS6) {
                let mut endpoints: HashMap<_, Addr6Val, EndpointV6Val> = HashMap::try_from(map)?;
                let _ = endpoints.remove(&Addr6Val(Addr6(ip6.octets())));
            }
        }
        if ifindex != 0 {
            for suffix in ["from", "to"] {
                let path = self.link_path(ifindex, suffix);
                if path.exists() {
                    fs::remove_file(&path).with_context(|| format!("unpin {}", path.display()))?;
                }
            }
            self.attached.retain(|idx| *idx != ifindex);
        }
        Ok(())
    }

    pub fn attached(&self) -> Vec<u32> {
        self.attached.clone()
    }

    pub fn pin_path(&self) -> &Path {
        &self.pin_path
    }

    pub fn pass_count(&self) -> u64 {
        let Some(map) = self.bpf.map(MAP_PASS_COUNT) else {
            return 0;
        };
        Array::<_, u64>::try_from(map)
            .ok()
            .and_then(|m| m.get(&0, 0).ok())
            .unwrap_or(0)
    }

    pub fn drop_counts(&self) -> Vec<u64> {
        let Some(raw) = self.bpf.map(MAP_DROP_COUNT) else {
            return vec![0; DROP_SLOTS as usize];
        };
        let Ok(map) = Array::<_, u64>::try_from(raw) else {
            return vec![0; DROP_SLOTS as usize];
        };
        (0..DROP_SLOTS)
            .map(|i| map.get(&i, 0).unwrap_or(0))
            .collect()
    }

    pub fn endpoints(&self) -> Result<Vec<EndpointDump>> {
        let map: HashMap<_, u32, EndpointVal> = HashMap::try_from(
            self.bpf
                .map(MAP_ENDPOINTS)
                .ok_or_else(|| anyhow!("missing {MAP_ENDPOINTS} map"))?,
        )?;
        let mut out = Vec::new();
        for key in map.keys() {
            let key = key?;
            let val = map.get(&key, 0)?;
            out.push(EndpointDump {
                ip: Ipv4Addr::from(key),
                ifindex: val.0.ifindex,
                host_mac: val.0.host_mac,
                pod_mac: val.0.pod_mac,
            });
        }
        out.sort_by_key(|e| u32::from(e.ip));
        Ok(out)
    }

    pub fn policy_allow_count(&self) -> u64 {
        let Some(map) = self.bpf.map(MAP_POLICY_ALLOW) else {
            return 0;
        };
        Array::<_, u64>::try_from(map)
            .ok()
            .and_then(|m| m.get(&0, 0).ok())
            .unwrap_or(0)
    }

    pub fn services(&self) -> Result<Vec<ServiceDump>> {
        let svc_map: HashMap<_, ServiceKeyVal, ServiceValWrap> = HashMap::try_from(
            self.bpf
                .map(MAP_SERVICES)
                .ok_or_else(|| anyhow!("missing {MAP_SERVICES} map"))?,
        )?;
        let backend_map: HashMap<_, BackendKeyVal, BackendValWrap> = HashMap::try_from(
            self.bpf
                .map(MAP_BACKENDS)
                .ok_or_else(|| anyhow!("missing {MAP_BACKENDS} map"))?,
        )?;
        let mut out = Vec::new();
        for key in svc_map.keys() {
            let key = key?;
            let val = svc_map.get(&key, 0)?;
            let mut backends = Vec::new();
            for slot in 0..val.0.count {
                let be_key = BackendKeyVal(BackendKey { id: val.0.id, slot });
                if let Ok(be) = backend_map.get(&be_key, 0) {
                    backends.push((Ipv4Addr::from(be.0.ip), be.0.port));
                }
            }
            out.push(ServiceDump {
                vip: Ipv4Addr::from(key.0.vip),
                port: key.0.port,
                proto: key.0.proto,
                backends,
            });
        }
        out.sort_by_key(|s| (u32::from(s.vip), s.port, s.proto));
        Ok(out)
    }

    pub fn policy_endpoints(&self) -> Result<Vec<(Ipv4Addr, u32)>> {
        let map: HashMap<_, u32, PolicyEpVal> = HashMap::try_from(
            self.bpf
                .map(MAP_POLICY_EP)
                .ok_or_else(|| anyhow!("missing {MAP_POLICY_EP} map"))?,
        )?;
        let mut out = Vec::new();
        for key in map.keys() {
            let key = key?;
            let val = map.get(&key, 0)?;
            out.push((Ipv4Addr::from(key), val.0.flags));
        }
        out.sort_by_key(|(ip, _)| u32::from(*ip));
        Ok(out)
    }

    pub fn policy_allows(&self, owner: Option<Ipv4Addr>) -> Result<Vec<PolicyAllowDump>> {
        let mut out = Vec::new();
        out.extend(dump_allows(self, MAP_POLICY_IN, "ingress", owner)?);
        out.extend(dump_allows(self, MAP_POLICY_EG, "egress", owner)?);
        Ok(out)
    }

    fn attach_iface(
        &mut self,
        host_veth: &str,
        ifindex: u32,
        attach_type: TcAttachType,
        suffix: &str,
    ) -> Result<()> {
        let pin = self.link_path(ifindex, suffix);
        if pin.exists() {
            return Ok(());
        }
        let prog_name = if suffix == "from" {
            PROG_FROM_CONTAINER
        } else {
            PROG_TO_CONTAINER
        };
        self.attach_named(host_veth, ifindex, attach_type, suffix, prog_name)
    }

    fn attach_named(
        &mut self,
        iface_name: &str,
        ifindex: u32,
        attach_type: TcAttachType,
        suffix: &str,
        prog_name: &str,
    ) -> Result<()> {
        let pin = self.link_path(ifindex, suffix);
        if pin.exists() {
            return Ok(());
        }
        let iface = CString::new(iface_name).context("interface name contains NUL")?;
        let _ = tc::qdisc_add_clsact(iface.as_c_str());
        let prog: &mut SchedClassifier = self
            .bpf
            .program_mut(prog_name)
            .ok_or_else(|| anyhow!("missing program {prog_name}"))?
            .try_into()?;
        let link_id = prog
            .attach(iface.as_c_str(), attach_type)
            .with_context(|| format!("attach {prog_name} to {iface_name}"))?;
        let link = prog.take_link(link_id)?;
        let fd_link = FdLink::try_from(link)
            .map_err(|err| anyhow!("pin requires an fd-backed TC link on {iface_name}: {err}"))?;
        fd_link
            .pin(&pin)
            .with_context(|| format!("pin link {}", pin.display()))?;
        Ok(())
    }

    fn link_path(&self, ifindex: u32, suffix: &str) -> PathBuf {
        self.pin_path
            .join("links")
            .join(format!("{ifindex}-{suffix}"))
    }
}

fn replace_allow_map(
    dp: &mut Dataplane,
    name: &str,
    desired: &StdHashMap<PolicyAllowKey, PolicyAllowVal>,
) -> Result<()> {
    let mut map: HashMap<_, PolicyAllowKeyVal, PolicyAllowValWrap> = HashMap::try_from(
        dp.bpf
            .map_mut(name)
            .ok_or_else(|| anyhow!("missing {name} map"))?,
    )?;
    let existing: Vec<PolicyAllowKeyVal> = map.keys().collect::<Result<Vec<_>, _>>()?;
    for (key, val) in desired {
        map.insert(&PolicyAllowKeyVal(*key), &PolicyAllowValWrap(*val), 0)?;
    }
    for key in existing {
        if !desired.contains_key(&key.0) {
            let _ = map.remove(&key);
        }
    }
    Ok(())
}

fn replace_cidr_map(
    dp: &mut Dataplane,
    name: &str,
    desired: &StdHashMap<(PolicyLpmData, u32), PolicyCidrVal>,
) -> Result<()> {
    let mut map: LpmTrie<_, PolicyLpmVal, PolicyCidrValWrap> = LpmTrie::try_from(
        dp.bpf
            .map_mut(name)
            .ok_or_else(|| anyhow!("missing {name} map"))?,
    )?;
    let existing: Vec<Key<PolicyLpmVal>> = map.keys().collect::<Result<Vec<_>, _>>()?;
    for ((data, prefix), val) in desired {
        let key = Key::new(*prefix, PolicyLpmVal(*data));
        map.insert(&key, &PolicyCidrValWrap(*val), 0)?;
    }
    for key in existing {
        if !desired.contains_key(&(key.data().0, key.prefix_len())) {
            let _ = map.remove(&key);
        }
    }
    Ok(())
}

fn replace_allow_map6(
    dp: &mut Dataplane,
    name: &str,
    desired: &StdHashMap<PolicyAllowKey6, PolicyAllowVal>,
) -> Result<()> {
    let mut map: HashMap<_, PolicyAllowKey6Val, PolicyAllowValWrap> = HashMap::try_from(
        dp.bpf
            .map_mut(name)
            .ok_or_else(|| anyhow!("missing {name} map"))?,
    )?;
    let existing: Vec<PolicyAllowKey6Val> = map.keys().collect::<Result<Vec<_>, _>>()?;
    for (key, val) in desired {
        map.insert(&PolicyAllowKey6Val(*key), &PolicyAllowValWrap(*val), 0)?;
    }
    for key in existing {
        if !desired.contains_key(&key.0) {
            let _ = map.remove(&key);
        }
    }
    Ok(())
}

fn replace_cidr_map6(
    dp: &mut Dataplane,
    name: &str,
    desired: &StdHashMap<(PolicyLpmData6, u32), PolicyCidrVal>,
) -> Result<()> {
    let mut map: LpmTrie<_, PolicyLpm6Val, PolicyCidrValWrap> = LpmTrie::try_from(
        dp.bpf
            .map_mut(name)
            .ok_or_else(|| anyhow!("missing {name} map"))?,
    )?;
    let existing: Vec<Key<PolicyLpm6Val>> = map.keys().collect::<Result<Vec<_>, _>>()?;
    for ((data, prefix), val) in desired {
        let key = Key::new(*prefix, PolicyLpm6Val(*data));
        map.insert(&key, &PolicyCidrValWrap(*val), 0)?;
    }
    for key in existing {
        if !desired.contains_key(&(key.data().0, key.prefix_len())) {
            let _ = map.remove(&key);
        }
    }
    Ok(())
}

fn flush_policy_ct6(dp: &mut Dataplane) -> Result<()> {
    let mut map: HashMap<_, CtKey6Val, PolicyCtValWrap> = HashMap::try_from(
        dp.bpf
            .map_mut(MAP_POLICY_CT6)
            .ok_or_else(|| anyhow!("missing {MAP_POLICY_CT6} map"))?,
    )?;
    let existing: Vec<CtKey6Val> = map.keys().collect::<Result<Vec<_>, _>>()?;
    for key in existing {
        let _ = map.remove(&key);
    }
    Ok(())
}

/// Removes entries for which `stale` holds and returns how many were removed.
/// The datapath keeps inserting and evicting while we iterate, so entries that
/// vanish mid-walk are skipped rather than failing the Service sync.
fn prune_ct<K: aya::Pod, V: aya::Pod>(
    dp: &mut Dataplane,
    name: &str,
    stale: impl Fn(&K, &V) -> bool,
) -> Result<usize> {
    let mut map: HashMap<_, K, V> = HashMap::try_from(
        dp.bpf
            .map_mut(name)
            .ok_or_else(|| anyhow!("missing {name} map"))?,
    )?;
    let keys: Vec<K> = map
        .iter()
        .filter_map(|entry| entry.ok())
        .filter(|(k, v)| stale(k, v))
        .map(|(k, _)| k)
        .collect();
    let mut removed = 0;
    for key in &keys {
        if map.remove(key).is_ok() {
            removed += 1;
        }
    }
    Ok(removed)
}

fn flush_policy_ct(dp: &mut Dataplane) -> Result<()> {
    let mut map: HashMap<_, CtKeyVal, PolicyCtValWrap> = HashMap::try_from(
        dp.bpf
            .map_mut(MAP_POLICY_CT)
            .ok_or_else(|| anyhow!("missing {MAP_POLICY_CT} map"))?,
    )?;
    let existing: Vec<CtKeyVal> = map.keys().collect::<Result<Vec<_>, _>>()?;
    for key in existing {
        let _ = map.remove(&key);
    }
    Ok(())
}

fn dump_allows(
    dp: &Dataplane,
    name: &str,
    direction: &str,
    owner: Option<Ipv4Addr>,
) -> Result<Vec<PolicyAllowDump>> {
    let map: HashMap<_, PolicyAllowKeyVal, PolicyAllowValWrap> = HashMap::try_from(
        dp.bpf
            .map(name)
            .ok_or_else(|| anyhow!("missing {name} map"))?,
    )?;
    let mut out = Vec::new();
    for key in map.keys() {
        let key = key?;
        if let Some(want) = owner {
            if key.0.owner != u32::from(want) {
                continue;
            }
        }
        out.push(PolicyAllowDump {
            owner: Ipv4Addr::from(key.0.owner),
            peer: Ipv4Addr::from(key.0.peer),
            port: key.0.port,
            proto: key.0.proto,
            direction: direction.to_string(),
        });
    }
    Ok(out)
}

fn ensure_bpffs() -> Result<()> {
    let path = Path::new("/sys/fs/bpf");
    if !path.exists() {
        fs::create_dir_all(path).context("create /sys/fs/bpf")?;
    }
    let mounted = fs::read_to_string("/proc/mounts")
        .unwrap_or_default()
        .lines()
        .any(|line| {
            let mut parts = line.split_whitespace();
            let _src = parts.next();
            parts.next() == Some("/sys/fs/bpf") && parts.next() == Some("bpf")
        });
    if !mounted {
        let status = std::process::Command::new("mount")
            .args(["-t", "bpf", "bpffs", "/sys/fs/bpf"])
            .status()
            .context("mount bpffs")?;
        if !status.success() {
            anyhow::bail!("bpffs is not mounted at /sys/fs/bpf");
        }
    }
    Ok(())
}

fn check_abi(bpf: &mut Ebpf) -> Result<()> {
    let abi: Array<_, u32> = Array::try_from(
        bpf.map_mut(MAP_ABI)
            .ok_or_else(|| anyhow!("missing {MAP_ABI} map"))?,
    )?;
    let version = abi.get(&0, 0).unwrap_or(0);
    if version != 0 && version != MAP_ABI_VERSION {
        anyhow::bail!(
            "pinned map ABI {version} does not match agent ABI {MAP_ABI_VERSION}; wipe {} and restart",
            "the pin directory"
        );
    }
    Ok(())
}

fn write_abi(bpf: &mut Ebpf) -> Result<()> {
    let mut abi: Array<_, u32> = Array::try_from(
        bpf.map_mut(MAP_ABI)
            .ok_or_else(|| anyhow!("missing {MAP_ABI} map"))?,
    )?;
    abi.set(0, &MAP_ABI_VERSION, 0)?;
    Ok(())
}

fn write_nodecfg(
    bpf: &mut Ebpf,
    cfg: &Config,
    overlay_ifindex: u32,
    snat_ip: Ipv4Addr,
    uplink_ifindex: u32,
) -> Result<()> {
    let (network, prefix, gateway) = parse_cidr(&cfg.pod_cidr)?;
    let (cluster_network, cluster_prefix, _) = parse_cidr(cfg.cluster_cidr_or_pod())?;
    let mut map: Array<_, NodeCfgVal> = Array::try_from(
        bpf.map_mut(MAP_NODECFG)
            .ok_or_else(|| anyhow!("missing {MAP_NODECFG} map"))?,
    )?;
    map.set(
        0,
        &NodeCfgVal(NodeCfg {
            network: u32::from(network),
            gateway: u32::from(gateway),
            prefix: u32::from(prefix),
            overlay_ifindex,
            tunnel_id: GENEVE_VNI,
            cluster_network: u32::from(cluster_network),
            cluster_prefix: u32::from(cluster_prefix),
            snat_ip: u32::from(snat_ip),
            masquerade: u32::from(cfg.masquerade),
            uplink_ifindex,
        }),
        0,
    )?;
    info!(
        snat = %snat_ip,
        cluster = cfg.cluster_cidr_or_pod(),
        masquerade = cfg.masquerade,
        "programmed node datapath config"
    );
    Ok(())
}

fn write_flow_cfg(bpf: &mut Ebpf, cfg: &Config) -> Result<()> {
    let mut map: Array<_, u32> = Array::try_from(
        bpf.map_mut(MAP_FLOW_CFG)
            .ok_or_else(|| anyhow!("missing {MAP_FLOW_CFG} map"))?,
    )?;
    let flags = if cfg.flows.enabled {
        pertisk_common::FLOW_CFG_ENABLED
    } else {
        0
    };
    map.set(0, &flags, 0)?;
    Ok(())
}

fn write_nodecfg6(bpf: &mut Ebpf, cfg: &Config) -> Result<()> {
    let mut map: Array<_, NodeCfg6Val> = Array::try_from(
        bpf.map_mut(MAP_NODECFG6)
            .ok_or_else(|| anyhow!("missing {MAP_NODECFG6} map"))?,
    )?;
    let mut value = NodeCfg6 {
        network: [0; 16],
        gateway: [0; 16],
        cluster_network: [0; 16],
        prefix: 0,
        cluster_prefix: 0,
        enabled: 0,
        pad: 0,
    };
    if cfg.ipv6_enabled && !cfg.pod_cidr_v6.is_empty() {
        let (network, prefix, gateway) = parse_cidr6(cfg.pod_cidr_v6.as_str())?;
        let cluster = if cfg.cluster_cidr_v6.is_empty() {
            cfg.pod_cidr_v6.as_str()
        } else {
            cfg.cluster_cidr_v6.as_str()
        };
        let (cluster_network, cluster_prefix, _) = parse_cidr6(cluster)?;
        value.network = network;
        value.gateway = gateway;
        value.cluster_network = cluster_network;
        value.prefix = u32::from(prefix);
        value.cluster_prefix = u32::from(cluster_prefix);
        value.enabled = 1;
    }
    map.set(0, &NodeCfg6Val(value), 0)?;
    Ok(())
}

fn parse_cidr6(cidr: &str) -> Result<([u8; 16], u8, [u8; 16])> {
    let (addr, prefix) = cidr
        .split_once('/')
        .ok_or_else(|| anyhow!("invalid IPv6 CIDR {cidr}"))?;
    let ip: Ipv6Addr = addr
        .parse()
        .with_context(|| format!("invalid IPv6 CIDR {cidr}"))?;
    let prefix: u8 = prefix
        .parse()
        .with_context(|| format!("invalid IPv6 CIDR {cidr}"))?;
    let mask = if prefix == 0 {
        0
    } else {
        u128::MAX << (128 - prefix)
    };
    let network = Ipv6Addr::from(u128::from(ip) & mask);
    Ok((
        network.octets(),
        prefix,
        Ipv6Addr::from(u128::from(network) + 1).octets(),
    ))
}

fn parse_cidr6_bytes(cidr: &str) -> Result<([u8; 16], u32)> {
    let (network, prefix, _) = parse_cidr6(cidr)?;
    Ok((network, u32::from(prefix)))
}

fn parse_cidr(cidr: &str) -> Result<(Ipv4Addr, u8, Ipv4Addr)> {
    let (addr, prefix) = cidr
        .split_once('/')
        .ok_or_else(|| anyhow!("invalid CIDR {cidr}"))?;
    let ip: Ipv4Addr = addr
        .parse()
        .with_context(|| format!("invalid CIDR {cidr}"))?;
    let prefix: u8 = prefix
        .parse()
        .with_context(|| format!("invalid CIDR {cidr}"))?;
    let mask = if prefix == 0 {
        0
    } else {
        u32::MAX << (32 - prefix)
    };
    let network = Ipv4Addr::from(u32::from(ip) & mask);
    let gateway = Ipv4Addr::from(u32::from(network) + 1);
    Ok((network, prefix, gateway))
}

fn clear_link_pins(pin_path: &Path) -> Result<()> {
    let dir = pin_path.join("links");
    if !dir.exists() {
        return Ok(());
    }
    for entry in fs::read_dir(&dir)? {
        let path = entry?.path();
        if path.is_file() {
            fs::remove_file(&path).with_context(|| format!("unpin {}", path.display()))?;
        }
    }
    Ok(())
}

fn load_and_pin_program(bpf: &mut Ebpf, name: &str, pin_path: &Path) -> Result<()> {
    let prog: &mut SchedClassifier = bpf
        .program_mut(name)
        .ok_or_else(|| anyhow!("missing program {name}"))?
        .try_into()?;
    prog.load()
        .with_context(|| format!("load program {name}; check verifier log"))?;
    let pin = pin_path.join("progs").join(name);
    if pin.exists() {
        fs::remove_file(&pin)?;
    }
    prog.pin(&pin)
        .with_context(|| format!("pin program {}", pin.display()))?;
    Ok(())
}
