/// Map ABI version stored with pinned objects. Bump when layout changes.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MapAbiVersion {
    pub version: u32,
}

/// IPv4 endpoint programmed into the datapath. Keyed by IPv4 address bits.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EndpointV4 {
    pub ifindex: u32,
    pub host_mac: [u8; 6],
    pub pod_mac: [u8; 6],
    pub flags: u16,
}

/// Node CIDR used to drop unknown local destinations instead of kernel-forwarding them.
/// Cluster CIDR, SNAT address, and masquerade flags are ABI v7.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NodeCfg {
    pub network: u32,
    pub gateway: u32,
    pub prefix: u32,
    pub overlay_ifindex: u32,
    pub tunnel_id: u32,
    pub cluster_network: u32,
    pub cluster_prefix: u32,
    pub snat_ip: u32,
    pub masquerade: u32,
    pub uplink_ifindex: u32,
}

/// Remote node underlay used as the Geneve VTEP.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RemoteNode {
    pub underlay: u32,
}

/// ClusterIP + port + protocol. Addresses and ports are host order.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ServiceKey {
    pub vip: u32,
    pub port: u16,
    pub proto: u8,
    pub pad: u8,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ServiceVal {
    pub id: u32,
    pub count: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BackendKey {
    pub id: u32,
    pub slot: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BackendVal {
    pub ip: u32,
    pub port: u16,
    pub pad: u16,
}

/// 5-tuple used for ClusterIP conntrack. Addresses and ports are host order.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CtKey {
    pub src: u32,
    pub dst: u32,
    pub sport: u16,
    pub dport: u16,
    pub proto: u8,
    pub pad: u8,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CtVal {
    pub xlate_ip: u32,
    pub client_ip: u32,
    pub xlate_port: u16,
    pub client_port: u16,
    pub flags: u16,
    pub pad: u16,
}

pub const CT_FLAG_HAIRPIN: u16 = 1;
pub const CT_FLAG_UPLINK: u16 = 2;

/// Local Pod policy enforcement flags. Keyed by Pod IPv4 bits.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PolicyEp {
    pub flags: u32,
}

/// Exact-peer allow entry. `owner` is the local Pod IP. Port 0 and proto 0 are wildcards.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PolicyAllowKey {
    pub owner: u32,
    pub peer: u32,
    pub port: u16,
    pub proto: u8,
    pub pad: u8,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PolicyAllowVal {
    pub rule_id: u32,
}

/// LPM data: owner IPv4 then peer IPv4, both big-endian for prefix match.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PolicyLpmData {
    pub owner: u32,
    pub addr: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PolicyCidrVal {
    pub rule_id: u32,
    pub action: u8,
    pub pad: [u8; 3],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PolicyPortKey {
    pub rule_id: u32,
    pub port: u16,
    pub proto: u8,
    pub pad: u8,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PolicyCtVal {
    pub allowed: u8,
    pub pad: [u8; 7],
}

/// Drop sample exported on the EVENTS ring buffer. Addresses and ports are host order.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DropEvent {
    pub src: u32,
    pub dst: u32,
    pub sport: u16,
    pub dport: u16,
    pub proto: u8,
    pub reason: u8,
    pub pad: u16,
}

/// Convert a host-order IPv4 value into the big-endian key bytes LPM tries expect.
pub const fn ipv4_lpm_data(addr: u32) -> u32 {
    addr.to_be()
}

/// IPv6 endpoint programmed into the datapath. Keyed by the 16 address bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EndpointV6 {
    pub ifindex: u32,
    pub host_mac: [u8; 6],
    pub pod_mac: [u8; 6],
    pub flags: u16,
}

/// Node IPv6 CIDR used to drop unknown local destinations.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NodeCfg6 {
    pub network: [u8; 16],
    pub gateway: [u8; 16],
    pub cluster_network: [u8; 16],
    pub prefix: u32,
    pub cluster_prefix: u32,
    pub enabled: u32,
    pub pad: u32,
}

/// ClusterIP + port + protocol for IPv6. Address bytes are network order.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ServiceKey6 {
    pub vip: [u8; 16],
    pub port: u16,
    pub proto: u8,
    pub pad: u8,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BackendVal6 {
    pub ip: [u8; 16],
    pub port: u16,
    pub pad: u16,
}

/// 5-tuple used for IPv6 ClusterIP conntrack.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct CtKey6 {
    pub src: [u8; 16],
    pub dst: [u8; 16],
    pub sport: u16,
    pub dport: u16,
    pub proto: u8,
    pub pad: u8,
    pub pad2: u16,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CtVal6 {
    pub xlate_ip: [u8; 16],
    pub client_ip: [u8; 16],
    pub xlate_port: u16,
    pub client_port: u16,
    pub flags: u16,
    pub pad: u16,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PolicyAllowKey6 {
    pub owner: [u8; 16],
    pub peer: [u8; 16],
    pub port: u16,
    pub proto: u8,
    pub pad: u8,
}

/// LPM data: owner IPv6 then peer IPv6.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PolicyLpmData6 {
    pub owner: [u8; 16],
    pub addr: [u8; 16],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Addr6(pub [u8; 16]);

pub const fn ipv6_in_prefix(addr: [u8; 16], network: [u8; 16], prefix: u32) -> bool {
    if prefix == 0 {
        return true;
    }
    let mut i = 0;
    while i < 16 {
        let bit = (i as u32) * 8;
        if prefix <= bit {
            break;
        }
        let remain = prefix - bit;
        let mask = if remain >= 8 {
            0xff
        } else {
            0xffu8 << (8 - remain)
        };
        if (addr[i] & mask) != (network[i] & mask) {
            return false;
        }
        i += 1;
    }
    true
}

pub const fn ipv4_bits(octets: [u8; 4]) -> u32 {
    u32::from_be_bytes(octets)
}

pub const fn ipv4_in_prefix(addr: u32, network: u32, prefix: u32) -> bool {
    if prefix == 0 {
        return true;
    }
    if prefix >= 32 {
        return addr == network;
    }
    let mask = u32::MAX << (32 - prefix);
    (addr & mask) == (network & mask)
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::mem::{align_of, size_of};

    #[test]
    fn endpoint_v4_layout_is_stable() {
        assert_eq!(size_of::<EndpointV4>(), 20);
        assert_eq!(align_of::<EndpointV4>(), 4);
        assert_eq!(size_of::<NodeCfg>(), 40);
        assert_eq!(size_of::<RemoteNode>(), 4);
        assert_eq!(size_of::<ServiceKey>(), 8);
        assert_eq!(size_of::<ServiceVal>(), 8);
        assert_eq!(size_of::<BackendKey>(), 8);
        assert_eq!(size_of::<BackendVal>(), 8);
        assert_eq!(size_of::<CtKey>(), 16);
        assert_eq!(size_of::<CtVal>(), 16);
        assert_eq!(size_of::<PolicyEp>(), 4);
        assert_eq!(size_of::<PolicyAllowKey>(), 12);
        assert_eq!(size_of::<PolicyAllowVal>(), 4);
        assert_eq!(size_of::<PolicyLpmData>(), 8);
        assert_eq!(size_of::<PolicyCidrVal>(), 8);
        assert_eq!(size_of::<PolicyPortKey>(), 8);
        assert_eq!(size_of::<PolicyCtVal>(), 8);
        assert_eq!(size_of::<DropEvent>(), 16);
        assert_eq!(size_of::<EndpointV6>(), 20);
        assert_eq!(size_of::<NodeCfg6>(), 64);
        assert_eq!(align_of::<NodeCfg6>(), 4);
        assert_eq!(size_of::<ServiceKey6>(), 20);
        assert_eq!(size_of::<BackendVal6>(), 20);
        assert_eq!(size_of::<CtKey6>(), 40);
        assert_eq!(size_of::<CtVal6>(), 40);
        assert_eq!(size_of::<PolicyAllowKey6>(), 36);
        assert_eq!(size_of::<PolicyLpmData6>(), 32);
    }
}
