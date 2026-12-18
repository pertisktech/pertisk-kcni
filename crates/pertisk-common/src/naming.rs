use sha2::{Digest, Sha256};

use crate::constants::{IFACE_HASH_LEN, IFACE_PREFIX};

/// Host-side veth name derived from container ID and CNI ifname.
pub fn host_veth_name(container_id: &str, ifname: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(container_id.as_bytes());
    hasher.update(b":");
    hasher.update(ifname.as_bytes());
    let digest = hasher.finalize();
    let hex = hex::encode(digest);
    format!("{IFACE_PREFIX}{}", &hex[..IFACE_HASH_LEN])
}

/// Temporary peer name used before the Pod end is renamed to `CNI_IFNAME`.
/// Linux interface names are at most 15 bytes, so this stays within that limit.
pub fn temp_peer_name(host_veth: &str) -> String {
    let hash = host_veth.strip_prefix(IFACE_PREFIX).unwrap_or(host_veth);
    format!("p{hash}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn veth_name_fits_linux_limit() {
        let name = host_veth_name("abc", "eth0");
        assert!(name.starts_with("ptk"));
        assert_eq!(name.len(), 15);
        assert_eq!(name, host_veth_name("abc", "eth0"));
        assert_ne!(name, host_veth_name("abc", "eth1"));
        let peer = temp_peer_name(&name);
        assert_eq!(peer.len(), 13);
        assert!(peer.len() <= 15);
    }
}
