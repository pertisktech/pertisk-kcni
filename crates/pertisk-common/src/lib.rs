#![cfg_attr(not(feature = "std"), no_std)]

pub mod abi;
pub mod constants;

#[cfg(feature = "std")]
pub mod config;
#[cfg(feature = "std")]
pub mod ipam;
#[cfg(feature = "std")]
pub mod naming;
#[cfg(feature = "std")]
pub mod rpc;

pub use abi::{
    ipv4_bits, ipv4_in_prefix, ipv4_lpm_data, BackendKey, BackendVal, CtKey, CtVal, DropEvent,
    EndpointV4, MapAbiVersion, NodeCfg, PolicyAllowKey, PolicyAllowVal, PolicyCidrVal, PolicyCtVal,
    PolicyEp, PolicyLpmData, PolicyPortKey, RemoteNode, ServiceKey, ServiceVal, CT_FLAG_HAIRPIN,
};
pub use constants::*;

#[cfg(feature = "std")]
pub use config::Config;
#[cfg(feature = "std")]
pub use ipam::{Ipam, IpamError};
