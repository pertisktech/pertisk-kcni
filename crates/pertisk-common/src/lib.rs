#![cfg_attr(not(feature = "std"), no_std)]

pub mod abi;
pub mod constants;

#[cfg(feature = "std")]
pub mod config;
#[cfg(feature = "std")]
pub mod flow;
#[cfg(feature = "std")]
pub mod ipam;
#[cfg(feature = "std")]
pub mod naming;
#[cfg(feature = "std")]
pub mod rpc;

pub use abi::{
    ipv4_bits, ipv4_in_prefix, ipv4_lpm_data, ipv6_in_prefix, Addr6, BackendKey, BackendVal,
    BackendVal6, CtKey, CtKey6, CtVal, CtVal6, DropEvent, EndpointV4, EndpointV6, FlowEvent,
    FlowKey, FlowStat, MapAbiVersion, NodeCfg, NodeCfg6, PolicyAllowKey, PolicyAllowKey6,
    PolicyAllowVal, PolicyCidrVal, PolicyCtVal, PolicyEp, PolicyLpmData, PolicyLpmData6,
    PolicyPortKey, RemoteNode, ServiceKey, ServiceKey6, ServiceVal, CT_FLAG_HAIRPIN,
    CT_FLAG_UPLINK,
};
pub use constants::*;

#[cfg(feature = "std")]
pub use config::Config;
#[cfg(feature = "std")]
pub use ipam::{Ipam, IpamError};
