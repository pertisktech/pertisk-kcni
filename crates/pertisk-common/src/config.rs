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
    #[serde(default)]
    pub flows: FlowConfig,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FlowConfig {
    pub enabled: bool,
    pub addr: String,
    pub ring_size: usize,
    pub events_per_second: u32,
    /// `tokenreview` (relay ServiceAccount token) or `none`.
    pub auth: String,
    /// TokenReview username allowed to read flows.
    pub relay_user: String,
}

impl Default for FlowConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            addr: DEFAULT_FLOWS_ADDR.to_string(),
            ring_size: DEFAULT_FLOW_RING,
            events_per_second: DEFAULT_FLOW_RATE,
            auth: "tokenreview".to_string(),
            relay_user: "system:serviceaccount:kube-system:pertisk-relay".to_string(),
        }
    }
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
            flows: FlowConfig::default(),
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
        if matches!(
            env::var("PERTISK_FLOWS").ok().as_deref(),
            Some("1" | "true" | "yes" | "on")
        ) {
            cfg.flows.enabled = true;
        }
        if let Ok(v) = env::var("PERTISK_FLOWS_ADDR") {
            cfg.flows.addr = v;
        }
        if let Some(v) = env::var("PERTISK_FLOWS_RING")
            .ok()
            .and_then(|v| v.parse().ok())
        {
            cfg.flows.ring_size = std::cmp::max(v, 64);
        }
        if let Some(v) = env::var("PERTISK_FLOWS_RATE")
            .ok()
            .and_then(|v| v.parse().ok())
        {
            cfg.flows.events_per_second = v;
        }
        if let Ok(v) = env::var("PERTISK_FLOWS_AUTH") {
            cfg.flows.auth = v;
        }
        if let Ok(v) = env::var("PERTISK_FLOWS_RELAY_USER") {
            cfg.flows.relay_user = v;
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

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::Config;

    static ENV_LOCK: Mutex<()> = Mutex::new(());

    fn restore_env(key: &str, original: Option<String>) {
        if let Some(value) = original {
            std::env::set_var(key, value);
        } else {
            std::env::remove_var(key);
        }
    }

    #[test]
    fn environment_overrides_paths_and_network_options() {
        let _guard = ENV_LOCK.lock().unwrap();
        let keys = [
            "PERTISK_SOCKET",
            "PERTISK_STATE_DIR",
            "PERTISK_IPV6",
            "PERTISK_CLUSTER_CIDR_V6",
            "PERTISK_MASQUERADE",
            "PERTISK_L2",
        ];
        let originals: Vec<_> = keys
            .iter()
            .map(|key| (*key, std::env::var(key).ok()))
            .collect();

        std::env::set_var("PERTISK_SOCKET", "/tmp/agent.sock");
        std::env::set_var("PERTISK_STATE_DIR", "/tmp/state");
        std::env::set_var("PERTISK_IPV6", "true");
        std::env::set_var("PERTISK_CLUSTER_CIDR_V6", "fd00:244::/48");
        std::env::set_var("PERTISK_MASQUERADE", "off");
        std::env::set_var("PERTISK_L2", "yes");

        let cfg = Config::from_env();

        assert_eq!(cfg.socket_path, std::path::PathBuf::from("/tmp/agent.sock"));
        assert_eq!(cfg.state_dir, std::path::PathBuf::from("/tmp/state"));
        assert_eq!(
            cfg.ipam_path(),
            std::path::PathBuf::from("/tmp/state/ipam.json")
        );
        assert_eq!(
            cfg.peers_path(),
            std::path::PathBuf::from("/tmp/state/peers.json")
        );
        assert!(cfg.ipv6_enabled);
        assert_eq!(cfg.cluster_cidr_v6, "fd00:244::/48");
        assert!(!cfg.masquerade);
        assert!(cfg.l2_announcements);

        for (key, original) in originals {
            restore_env(key, original);
        }
    }
}
