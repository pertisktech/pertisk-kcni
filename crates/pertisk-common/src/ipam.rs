use std::collections::BTreeMap;
use std::fs;
use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum IpamError {
    #[error("invalid CIDR: {0}")]
    InvalidCidr(String),
    #[error("address pool exhausted")]
    Exhausted,
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Allocation {
    pub container_id: String,
    pub ifname: String,
    pub ip: Ipv4Addr,
    #[serde(default)]
    pub ifindex: u32,
    #[serde(default)]
    pub host_mac: [u8; 6],
    #[serde(default)]
    pub pod_mac: [u8; 6],
    #[serde(default)]
    pub pod_namespace: String,
    #[serde(default)]
    pub pod_name: String,
    #[serde(default)]
    pub pod_uid: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct DiskState {
    cidr: String,
    allocations: Vec<Allocation>,
}

#[derive(Debug)]
pub struct Ipam {
    cidr: String,
    network: u32,
    prefix: u8,
    gateway: Ipv4Addr,
    broadcast: Ipv4Addr,
    path: PathBuf,
    by_key: BTreeMap<String, Allocation>,
}

impl Ipam {
    pub fn open(cidr: &str, path: impl AsRef<Path>) -> Result<Self, IpamError> {
        let (network, prefix, gateway, broadcast) = parse_cidr(cidr)?;
        let path = path.as_ref().to_path_buf();
        let mut ipam = Self {
            cidr: cidr.to_string(),
            network,
            prefix,
            gateway,
            broadcast,
            path,
            by_key: BTreeMap::new(),
        };
        ipam.load()?;
        Ok(ipam)
    }

    pub fn gateway(&self) -> Ipv4Addr {
        self.gateway
    }

    pub fn prefix(&self) -> u8 {
        self.prefix
    }

    pub fn allocate(&mut self, container_id: &str, ifname: &str) -> Result<Ipv4Addr, IpamError> {
        let key = alloc_key(container_id, ifname);
        if let Some(existing) = self.by_key.get(&key) {
            return Ok(existing.ip);
        }
        let ip = self.next_free()?;
        let alloc = Allocation {
            container_id: container_id.to_string(),
            ifname: ifname.to_string(),
            ip,
            ifindex: 0,
            host_mac: [0; 6],
            pod_mac: [0; 6],
            pod_namespace: String::new(),
            pod_name: String::new(),
            pod_uid: String::new(),
        };
        self.by_key.insert(key, alloc);
        self.persist()?;
        Ok(ip)
    }

    pub fn release(
        &mut self,
        container_id: &str,
        ifname: &str,
    ) -> Result<Option<Ipv4Addr>, IpamError> {
        let key = alloc_key(container_id, ifname);
        let removed = self.by_key.remove(&key).map(|a| a.ip);
        if removed.is_some() {
            self.persist()?;
        }
        Ok(removed)
    }

    pub fn get(&self, container_id: &str, ifname: &str) -> Option<Ipv4Addr> {
        self.by_key
            .get(&alloc_key(container_id, ifname))
            .map(|a| a.ip)
    }

    pub fn allocation(&self, container_id: &str, ifname: &str) -> Option<&Allocation> {
        self.by_key.get(&alloc_key(container_id, ifname))
    }

    pub fn allocations(&self) -> impl Iterator<Item = &Allocation> {
        self.by_key.values()
    }

    pub fn allocated(&self) -> usize {
        self.by_key.len()
    }

    pub fn capacity(&self) -> usize {
        let host_bits = 32 - self.prefix;
        let size = 1usize << host_bits;
        size.saturating_sub(3)
    }

    pub fn cidr(&self) -> &str {
        &self.cidr
    }

    pub fn record_pod(
        &mut self,
        container_id: &str,
        ifname: &str,
        pod_namespace: &str,
        pod_name: &str,
        pod_uid: &str,
    ) -> Result<(), IpamError> {
        let key = alloc_key(container_id, ifname);
        if let Some(alloc) = self.by_key.get_mut(&key) {
            alloc.pod_namespace = pod_namespace.to_string();
            alloc.pod_name = pod_name.to_string();
            alloc.pod_uid = pod_uid.to_string();
            self.persist()?;
        }
        Ok(())
    }

    pub fn record_endpoint(
        &mut self,
        container_id: &str,
        ifname: &str,
        ifindex: u32,
        host_mac: [u8; 6],
        pod_mac: [u8; 6],
    ) -> Result<(), IpamError> {
        let key = alloc_key(container_id, ifname);
        if let Some(alloc) = self.by_key.get_mut(&key) {
            alloc.ifindex = ifindex;
            alloc.host_mac = host_mac;
            alloc.pod_mac = pod_mac;
            self.persist()?;
        }
        Ok(())
    }

    fn next_free(&self) -> Result<Ipv4Addr, IpamError> {
        let host_bits = 32 - self.prefix;
        let size = 1u32 << host_bits;
        let used: Vec<u32> = self.by_key.values().map(|a| u32::from(a.ip)).collect();
        for offset in 0..size {
            let candidate = self.network + offset;
            let addr = Ipv4Addr::from(candidate);
            if addr == Ipv4Addr::from(self.network)
                || addr == self.gateway
                || addr == self.broadcast
            {
                continue;
            }
            if !used.contains(&candidate) {
                return Ok(addr);
            }
        }
        Err(IpamError::Exhausted)
    }

    fn load(&mut self) -> Result<(), IpamError> {
        if !self.path.exists() {
            return Ok(());
        }
        let data = fs::read_to_string(&self.path)?;
        let disk: DiskState = serde_json::from_str(&data)?;
        if disk.cidr != self.cidr {
            return Err(IpamError::InvalidCidr(format!(
                "state CIDR {} does not match {}",
                disk.cidr, self.cidr
            )));
        }
        for alloc in disk.allocations {
            self.by_key
                .insert(alloc_key(&alloc.container_id, &alloc.ifname), alloc);
        }
        Ok(())
    }

    fn persist(&self) -> Result<(), IpamError> {
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)?;
        }
        let disk = DiskState {
            cidr: self.cidr.clone(),
            allocations: self.by_key.values().cloned().collect(),
        };
        let tmp = self.path.with_extension("json.tmp");
        fs::write(&tmp, serde_json::to_vec_pretty(&disk)?)?;
        fs::rename(tmp, &self.path)?;
        Ok(())
    }
}

fn alloc_key(container_id: &str, ifname: &str) -> String {
    format!("{container_id}:{ifname}")
}

fn parse_cidr(cidr: &str) -> Result<(u32, u8, Ipv4Addr, Ipv4Addr), IpamError> {
    let (addr, prefix) = cidr
        .split_once('/')
        .ok_or_else(|| IpamError::InvalidCidr(cidr.to_string()))?;
    let ip: Ipv4Addr = addr
        .parse()
        .map_err(|_| IpamError::InvalidCidr(cidr.to_string()))?;
    let prefix: u8 = prefix
        .parse()
        .map_err(|_| IpamError::InvalidCidr(cidr.to_string()))?;
    if prefix == 0 || prefix > 30 {
        return Err(IpamError::InvalidCidr(cidr.to_string()));
    }
    let mask = if prefix == 0 {
        0
    } else {
        u32::MAX << (32 - prefix)
    };
    let network = u32::from(ip) & mask;
    let broadcast = network | !mask;
    let gateway = Ipv4Addr::from(network + 1);
    Ok((network, prefix, gateway, Ipv4Addr::from(broadcast)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_path() -> PathBuf {
        use std::sync::atomic::{AtomicU64, Ordering};
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        std::env::temp_dir().join(format!("pertisk-ipam-{nanos}-{seq}.json"))
    }

    #[test]
    fn allocate_is_idempotent_and_persists() {
        let path = temp_path();
        let mut ipam = Ipam::open("10.244.0.0/24", &path).unwrap();
        let first = ipam.allocate("c1", "eth0").unwrap();
        assert_eq!(first, Ipv4Addr::new(10, 244, 0, 2));
        assert_eq!(ipam.allocate("c1", "eth0").unwrap(), first);
        drop(ipam);

        let mut reloaded = Ipam::open("10.244.0.0/24", &path).unwrap();
        assert_eq!(reloaded.get("c1", "eth0"), Some(first));
        reloaded.release("c1", "eth0").unwrap();
        assert_eq!(reloaded.get("c1", "eth0"), None);
        assert_eq!(reloaded.capacity(), 253);
        assert_eq!(reloaded.allocated(), 0);
        let _ = fs::remove_file(path);
    }

    #[test]
    fn concurrent_allocate_is_unique() {
        let path = temp_path();
        let ipam = std::sync::Mutex::new(Ipam::open("10.244.0.0/24", &path).unwrap());
        std::thread::scope(|scope| {
            for i in 0..32 {
                let ipam = &ipam;
                scope.spawn(move || {
                    ipam.lock()
                        .unwrap()
                        .allocate(&format!("c{i}"), "eth0")
                        .unwrap();
                });
            }
        });
        let ipam = ipam.lock().unwrap();
        let mut ips: Vec<_> = ipam.allocations().map(|a| a.ip).collect();
        ips.sort();
        ips.dedup();
        assert_eq!(ips.len(), 32);
        assert_eq!(ipam.allocated(), 32);
        let _ = fs::remove_file(path);
    }

    #[test]
    fn skips_reserved_addresses() {
        let path = temp_path();
        let mut ipam = Ipam::open("10.244.0.0/29", &path).unwrap();
        let mut seen = Vec::new();
        for i in 0..5 {
            seen.push(ipam.allocate(&format!("c{i}"), "eth0").unwrap());
        }
        assert!(!seen.contains(&Ipv4Addr::new(10, 244, 0, 0)));
        assert!(!seen.contains(&Ipv4Addr::new(10, 244, 0, 1)));
        assert!(!seen.contains(&Ipv4Addr::new(10, 244, 0, 7)));
        assert!(ipam.allocate("full", "eth0").is_err());
        let _ = fs::remove_file(path);
    }
}
