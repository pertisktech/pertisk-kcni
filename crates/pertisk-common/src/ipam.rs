use std::collections::BTreeMap;
use std::fs;
use std::net::{Ipv4Addr, Ipv6Addr};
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
    pub ip6: Option<Ipv6Addr>,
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
    #[serde(default)]
    cidr6: String,
    allocations: Vec<Allocation>,
}

#[derive(Clone, Debug)]
struct Ipv6Pool {
    cidr: String,
    network: u128,
    prefix: u8,
    gateway: Ipv6Addr,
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
    v6: Option<Ipv6Pool>,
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
            v6: None,
        };
        ipam.load()?;
        Ok(ipam)
    }

    pub fn enable_ipv6(&mut self, cidr6: &str) -> Result<(), IpamError> {
        let pool = parse_cidr6(cidr6)?;
        if let Some(existing) = self.v6.as_ref() {
            if existing.cidr != pool.cidr {
                return Err(IpamError::InvalidCidr(format!(
                    "IPv6 CIDR {} does not match {}",
                    existing.cidr, pool.cidr
                )));
            }
        }
        self.v6 = Some(pool);
        self.persist()?;
        Ok(())
    }

    pub fn gateway(&self) -> Ipv4Addr {
        self.gateway
    }

    pub fn prefix(&self) -> u8 {
        self.prefix
    }

    pub fn gateway6(&self) -> Option<Ipv6Addr> {
        self.v6.as_ref().map(|p| p.gateway)
    }

    pub fn prefix6(&self) -> Option<u8> {
        self.v6.as_ref().map(|p| p.prefix)
    }

    pub fn cidr6(&self) -> Option<&str> {
        self.v6.as_ref().map(|p| p.cidr.as_str())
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
            ip6: None,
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

    pub fn allocate_v6(&mut self, container_id: &str, ifname: &str) -> Result<Ipv6Addr, IpamError> {
        let key = alloc_key(container_id, ifname);
        if let Some(existing) = self.by_key.get(&key).and_then(|a| a.ip6) {
            return Ok(existing);
        }
        if !self.by_key.contains_key(&key) {
            return Err(IpamError::InvalidCidr("allocate IPv4 before IPv6".into()));
        }
        let ip6 = self.next_free_v6()?;
        if let Some(alloc) = self.by_key.get_mut(&key) {
            alloc.ip6 = Some(ip6);
        }
        self.persist()?;
        Ok(ip6)
    }

    pub fn get_v6(&self, container_id: &str, ifname: &str) -> Option<Ipv6Addr> {
        self.by_key
            .get(&alloc_key(container_id, ifname))
            .and_then(|a| a.ip6)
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

    fn next_free_v6(&self) -> Result<Ipv6Addr, IpamError> {
        let pool = self
            .v6
            .as_ref()
            .ok_or_else(|| IpamError::InvalidCidr("IPv6 IPAM is disabled".into()))?;
        let used: Vec<u128> = self
            .by_key
            .values()
            .filter_map(|a| a.ip6.map(u128::from))
            .collect();
        let host_bits = 128u32.saturating_sub(u32::from(pool.prefix));
        let limit = if host_bits >= 16 {
            65536u128
        } else {
            1u128 << host_bits
        };
        for offset in 2..limit {
            let candidate = pool.network.saturating_add(offset);
            if candidate == u128::from(pool.gateway) {
                continue;
            }
            if !used.contains(&candidate) {
                return Ok(Ipv6Addr::from(candidate));
            }
        }
        Err(IpamError::Exhausted)
    }

    fn load(&mut self) -> Result<(), IpamError> {
        if !self.path.exists() {
            return Ok(());
        }
        let data = fs::read_to_string(&self.path)?;
        if data.trim().is_empty() {
            return Ok(());
        }
        let disk: DiskState = serde_json::from_str(&data)?;
        if disk.cidr != self.cidr {
            return Err(IpamError::InvalidCidr(format!(
                "state CIDR {} does not match {}",
                disk.cidr, self.cidr
            )));
        }
        if let Some(pool) = self.v6.as_ref() {
            if !disk.cidr6.is_empty() && disk.cidr6 != pool.cidr {
                return Err(IpamError::InvalidCidr(format!(
                    "state IPv6 CIDR {} does not match {}",
                    disk.cidr6, pool.cidr
                )));
            }
        } else if !disk.cidr6.is_empty() {
            self.v6 = Some(parse_cidr6(&disk.cidr6)?);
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
            cidr6: self.v6.as_ref().map(|p| p.cidr.clone()).unwrap_or_default(),
            allocations: self.by_key.values().cloned().collect(),
        };
        let tmp = self.path.with_extension("json.tmp");
        {
            use std::io::Write;
            let mut file = fs::File::create(&tmp)?;
            file.write_all(&serde_json::to_vec_pretty(&disk)?)?;
            file.sync_all()?;
        }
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

fn parse_cidr6(cidr: &str) -> Result<Ipv6Pool, IpamError> {
    let (addr, prefix) = cidr
        .split_once('/')
        .ok_or_else(|| IpamError::InvalidCidr(cidr.to_string()))?;
    let ip: Ipv6Addr = addr
        .parse()
        .map_err(|_| IpamError::InvalidCidr(cidr.to_string()))?;
    let prefix: u8 = prefix
        .parse()
        .map_err(|_| IpamError::InvalidCidr(cidr.to_string()))?;
    if prefix == 0 || prefix > 126 {
        return Err(IpamError::InvalidCidr(cidr.to_string()));
    }
    let mask = if prefix == 0 {
        0
    } else {
        u128::MAX << (128 - prefix)
    };
    let network = u128::from(ip) & mask;
    Ok(Ipv6Pool {
        cidr: cidr.to_string(),
        network,
        prefix,
        gateway: Ipv6Addr::from(network + 1),
    })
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

    #[test]
    fn allocate_v6_is_idempotent_and_persists() {
        let path = temp_path();
        let mut ipam = Ipam::open("10.244.0.0/24", &path).unwrap();
        ipam.enable_ipv6("fd00:244:0:1::/64").unwrap();
        let v4 = ipam.allocate("c1", "eth0").unwrap();
        let first = ipam.allocate_v6("c1", "eth0").unwrap();
        assert_eq!(v4, Ipv4Addr::new(10, 244, 0, 2));
        assert_eq!(first, "fd00:244:0:1::2".parse::<Ipv6Addr>().unwrap());
        assert_eq!(ipam.allocate_v6("c1", "eth0").unwrap(), first);
        assert_eq!(ipam.gateway6(), Some("fd00:244:0:1::1".parse().unwrap()));
        drop(ipam);

        let mut reloaded = Ipam::open("10.244.0.0/24", &path).unwrap();
        reloaded.enable_ipv6("fd00:244:0:1::/64").unwrap();
        assert_eq!(reloaded.get_v6("c1", "eth0"), Some(first));
        reloaded.release("c1", "eth0").unwrap();
        assert_eq!(reloaded.get_v6("c1", "eth0"), None);
        let _ = fs::remove_file(path);
    }

    #[test]
    fn empty_ipam_file_loads_as_empty() {
        let path = temp_path();
        fs::write(&path, "").unwrap();
        let ipam = Ipam::open("10.244.0.0/24", &path).unwrap();
        assert_eq!(ipam.allocated(), 0);
        let _ = fs::remove_file(path);
    }
}
