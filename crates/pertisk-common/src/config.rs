use serde::{Deserialize, Serialize};
use std::env;
use std::path::PathBuf;

use crate::constants::*;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Config {
    pub pod_cidr: String,
    pub mtu: u16,
    pub pin_path: PathBuf,
    pub socket_path: PathBuf,
    pub state_dir: PathBuf,
    pub ebpf_object: PathBuf,
    pub log_level: String,
    pub node_name: String,
    pub kubernetes: bool,
    pub cni_bin_src: PathBuf,
    pub cni_bin_dst: PathBuf,
    pub cni_conf_src: PathBuf,
    pub cni_conf_dst: PathBuf,
    pub cni_exclusive: bool,
    pub health_addr: String,
    pub cluster_cidr: String,
    pub cluster_cidr_v6: String,
    pub pod_cidr_v6: String,
    pub ipv4_enabled: bool,
    pub ipv6_enabled: bool,
    pub masquerade: bool,
    pub l2_announcements: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            pod_cidr: DEFAULT_POD_CIDR.to_string(),
            mtu: DEFAULT_MTU,
            pin_path: PathBuf::from(PIN_ROOT),
            socket_path: PathBuf::from(AGENT_SOCKET),
            state_dir: PathBuf::from(STATE_DIR),
            ebpf_object: PathBuf::from(DEFAULT_EBPF_OBJECT),
            log_level: "info".to_string(),
            node_name: String::new(),
            kubernetes: false,
            cni_bin_src: PathBuf::from("/usr/bin/pertisk-cni"),
            cni_bin_dst: PathBuf::from("/opt/cni/bin/pertisk-cni"),
            cni_conf_src: PathBuf::from("/etc/pertisk/05-pertisk-kcni.conflist"),
            cni_conf_dst: PathBuf::from(CNI_CONF),
            cni_exclusive: true,
            health_addr: "0.0.0.0:9962".to_string(),
            cluster_cidr: String::new(),
            cluster_cidr_v6: String::new(),
            pod_cidr_v6: String::new(),
            ipv4_enabled: true,
            ipv6_enabled: false,
            masquerade: true,
            l2_announcements: false,
        }
    }
}

impl Config {
    pub fn from_env() -> Self {
        let mut cfg = Self::default();
        if let Ok(v) = env::var("PERTISK_POD_CIDR") {
            cfg.pod_cidr = v;
        }
        if let Ok(v) = env::var("PERTISK_MTU") {
            if let Ok(mtu) = v.parse() {
                cfg.mtu = mtu;
            }
        }
        if let Ok(v) = env::var("PERTISK_PIN_PATH") {
            cfg.pin_path = PathBuf::from(v);
        }
        if let Ok(v) = env::var("PERTISK_SOCKET") {
            cfg.socket_path = PathBuf::from(v);
        }
        if let Ok(v) = env::var("PERTISK_STATE_DIR") {
            cfg.state_dir = PathBuf::from(v);
        }
        if let Ok(v) = env::var("PERTISK_EBPF_OBJECT") {
            cfg.ebpf_object = PathBuf::from(v);
        }
        if let Ok(v) = env::var("PERTISK_LOG") {
            cfg.log_level = v;
        }
        if let Ok(v) = env::var("NODE_NAME") {
            cfg.node_name = v;
        }
        if env::var("PERTISK_KUBERNETES").ok().as_deref() == Some("1")
            || (!cfg.node_name.is_empty() && env::var("KUBERNETES_SERVICE_HOST").is_ok())
        {
            cfg.kubernetes = true;
        }
        if let Ok(v) = env::var("PERTISK_CNI_BIN_SRC") {
            cfg.cni_bin_src = PathBuf::from(v);
        }
        if let Ok(v) = env::var("PERTISK_CNI_BIN_DST") {
            cfg.cni_bin_dst = PathBuf::from(v);
        }
        if let Ok(v) = env::var("PERTISK_CNI_CONF_SRC") {
            cfg.cni_conf_src = PathBuf::from(v);
        }
        if let Ok(v) = env::var("PERTISK_CNI_CONF_DST") {
            cfg.cni_conf_dst = PathBuf::from(v);
        }
        if env::var("PERTISK_CNI_EXCLUSIVE").ok().as_deref() == Some("0") {
            cfg.cni_exclusive = false;
        }
        if let Ok(v) = env::var("PERTISK_HEALTH_ADDR") {
            cfg.health_addr = v;
        }
        if let Ok(v) = env::var("PERTISK_CLUSTER_CIDR") {
            cfg.cluster_cidr = v;
        } else if cfg.kubernetes {
            cfg.cluster_cidr = DEFAULT_CLUSTER_CIDR.to_string();
        }
        if let Ok(v) = env::var("PERTISK_CLUSTER_CIDR_V6") {
            cfg.cluster_cidr_v6 = v;
        }
        if let Ok(v) = env::var("PERTISK_POD_CIDR_V6") {
            cfg.pod_cidr_v6 = v;
        }
        if env::var("PERTISK_IPV4").ok().as_deref() == Some("0") {
            cfg.ipv4_enabled = false;
        }
        if matches!(
            env::var("PERTISK_IPV6").ok().as_deref(),
            Some("1" | "true" | "yes" | "on")
        ) {
            cfg.ipv6_enabled = true;
        }
        if cfg.ipv6_enabled && cfg.cluster_cidr_v6.is_empty() && cfg.kubernetes {
            cfg.cluster_cidr_v6 = DEFAULT_CLUSTER_CIDR_V6.to_string();
        }
        if let Ok(v) = env::var("PERTISK_MASQUERADE") {
            cfg.masquerade = !matches!(
                v.to_ascii_lowercase().as_str(),
                "0" | "false" | "no" | "off"
            );
        }
        if matches!(
            env::var("PERTISK_L2").ok().as_deref(),
            Some("1" | "true" | "yes" | "on")
        ) {
            cfg.l2_announcements = true;
        }
        cfg
    }

    pub fn cluster_cidr_or_pod(&self) -> &str {
        if self.cluster_cidr.is_empty() {
            &self.pod_cidr
        } else {
            &self.cluster_cidr
        }
    }

    pub fn ipam_path(&self) -> PathBuf {
        self.state_dir.join("ipam.json")
    }

    pub fn peers_path(&self) -> PathBuf {
        self.state_dir.join("peers.json")
    }
}
