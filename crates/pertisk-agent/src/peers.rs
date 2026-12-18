use std::fs;
use std::net::Ipv4Addr;
use std::path::Path;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Peer {
    pub cidr: String,
    pub underlay: Ipv4Addr,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub cidr6: String,
}

pub fn load(path: &Path) -> Result<Vec<Peer>> {
    if !path.exists() {
        return Ok(Vec::new());
    }
    let data = fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;
    if data.trim().is_empty() {
        return Ok(Vec::new());
    }
    serde_json::from_str(&data).with_context(|| format!("parse {}", path.display()))
}

pub fn save(path: &Path, peers: &[Peer]) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("json.tmp");
    {
        use std::io::Write;
        let mut file =
            fs::File::create(&tmp).with_context(|| format!("create {}", tmp.display()))?;
        file.write_all(&serde_json::to_vec_pretty(peers)?)?;
        file.sync_all()?;
    }
    fs::rename(&tmp, path)?;
    Ok(())
}

pub fn parse_env(raw: &str) -> Result<Vec<Peer>> {
    let mut peers = Vec::new();
    for item in raw.split(',') {
        let item = item.trim();
        if item.is_empty() {
            continue;
        }
        let (cidr, underlay) = item
            .split_once('=')
            .ok_or_else(|| anyhow::anyhow!("peer must be CIDR=UNDERLAY, got {item}"))?;
        peers.push(Peer {
            cidr: cidr.trim().to_string(),
            underlay: underlay.trim().parse()?,
            cidr6: String::new(),
        });
    }
    Ok(peers)
}

#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub fn parse_cidr(cidr: &str) -> Result<(Ipv4Addr, u32)> {
    let (addr, prefix) = cidr
        .split_once('/')
        .ok_or_else(|| anyhow::anyhow!("invalid CIDR {cidr}"))?;
    let ip: Ipv4Addr = addr.parse()?;
    let prefix: u32 = prefix.parse()?;
    if prefix == 0 || prefix > 32 {
        anyhow::bail!("invalid CIDR prefix {cidr}");
    }
    let mask = if prefix == 32 {
        u32::MAX
    } else {
        u32::MAX << (32 - prefix)
    };
    Ok((Ipv4Addr::from(u32::from(ip) & mask), prefix))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_path() -> std::path::PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!("pertisk-peers-{nanos}.json"))
    }

    #[test]
    fn empty_peers_file_loads_as_empty() {
        let path = temp_path();
        fs::write(&path, "").unwrap();
        assert!(load(&path).unwrap().is_empty());
        let _ = fs::remove_file(path);
    }
}
