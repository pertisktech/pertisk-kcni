use std::env;
use std::io::{self, Read};
use std::time::Duration;

use anyhow::{anyhow, Context, Result};
use pertisk_common::rpc::{Request, Response};
use pertisk_common::{Config, CNI_VERSION, SUPPORTED_CNI_VERSIONS};
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::net::UnixStream;

#[derive(Debug, Deserialize)]
struct NetConf {
    #[serde(rename = "cniVersion")]
    cni_version: Option<String>,
    #[serde(rename = "type")]
    plugin_type: Option<String>,
    #[serde(rename = "cni.dev/valid-attachments", default)]
    valid_attachments: Vec<ValidAttachment>,
}

#[derive(Debug, Deserialize)]
struct ValidAttachment {
    #[serde(rename = "containerID")]
    container_id: String,
    ifname: String,
}

#[derive(Debug, Serialize)]
struct VersionResult {
    #[serde(rename = "cniVersion")]
    cni_version: String,
    #[serde(rename = "supportedVersions")]
    supported_versions: Vec<String>,
}

#[derive(Debug, Serialize)]
struct AddResult {
    #[serde(rename = "cniVersion")]
    cni_version: String,
    interfaces: Vec<Iface>,
    ips: Vec<IpResult>,
    routes: Vec<Route>,
}

#[derive(Debug, Serialize)]
struct Iface {
    name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    mac: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sandbox: Option<String>,
}

#[derive(Debug, Serialize)]
struct IpResult {
    address: String,
    gateway: String,
    interface: usize,
}

#[derive(Debug, Serialize)]
struct Route {
    dst: String,
}

pub fn run() -> Result<()> {
    let command = env::var("CNI_COMMAND").unwrap_or_default();
    match command.as_str() {
        "VERSION" => {
            let result = VersionResult {
                cni_version: CNI_VERSION.to_string(),
                supported_versions: SUPPORTED_CNI_VERSIONS
                    .iter()
                    .map(|s| s.to_string())
                    .collect(),
            };
            println!("{}", serde_json::to_string(&result)?);
            Ok(())
        }
        "ADD" => cmd_add(),
        "DEL" => cmd_del(),
        "CHECK" => cmd_check(),
        "STATUS" => cmd_status(),
        "GC" => cmd_gc(),
        other => Err(anyhow!("unsupported CNI_COMMAND {other}")),
    }
}

fn cmd_add() -> Result<()> {
    let args = Args::from_env()?;
    let conf = read_conf()?;
    validate_conf(&conf)?;
    let resp = rpc_with_netns(
        Request::Add {
            container_id: args.container_id.clone(),
            ifname: args.ifname.clone(),
            netns: args.netns.clone(),
            pod_namespace: args.pod_namespace.clone(),
            pod_name: args.pod_name.clone(),
            pod_uid: args.pod_uid.clone(),
        },
        Some(&args.netns),
    )?;
    if !resp.ok {
        return Err(anyhow!(resp.error.unwrap_or_else(|| "ADD failed".into())));
    }
    let mut ips = Vec::new();
    let mut routes = Vec::new();
    if let (Some(ip), Some(gateway)) = (resp.ip, resp.gateway) {
        let prefix = resp.prefix.unwrap_or(24);
        ips.push(IpResult {
            address: format!("{ip}/{prefix}"),
            gateway: gateway.to_string(),
            interface: 1,
        });
        routes.push(Route {
            dst: "0.0.0.0/0".into(),
        });
    }
    if let (Some(ip6), Some(gateway6)) = (resp.ip6, resp.gateway6) {
        let prefix6 = resp.prefix6.unwrap_or(128);
        ips.push(IpResult {
            address: format!("{ip6}/{prefix6}"),
            gateway: gateway6.to_string(),
            interface: 1,
        });
        routes.push(Route { dst: "::/0".into() });
    }
    if ips.is_empty() {
        return Err(anyhow!("ADD response missing ip"));
    }
    let result = AddResult {
        cni_version: conf.cni_version.unwrap_or_else(|| CNI_VERSION.to_string()),
        interfaces: vec![
            Iface {
                name: resp.host_veth.unwrap_or_default(),
                mac: None,
                sandbox: None,
            },
            Iface {
                name: args.ifname.clone(),
                mac: None,
                sandbox: Some(args.netns.clone()),
            },
        ],
        ips,
        routes,
    };
    println!("{}", serde_json::to_string(&result)?);
    Ok(())
}

fn cmd_del() -> Result<()> {
    let args = Args::from_env_optional_netns()?;
    let _ = read_conf().ok();
    let resp = rpc(Request::Del {
        container_id: args.container_id,
        ifname: args.ifname,
        netns: args.netns,
    })?;
    if !resp.ok {
        return Err(anyhow!(resp.error.unwrap_or_else(|| "DEL failed".into())));
    }
    Ok(())
}

fn cmd_check() -> Result<()> {
    let args = Args::from_env()?;
    let _ = read_conf()?;
    let resp = rpc_with_netns(
        Request::Check {
            container_id: args.container_id,
            ifname: args.ifname,
            netns: args.netns.clone(),
        },
        Some(&args.netns),
    )?;
    if !resp.ok {
        return Err(anyhow!(resp.error.unwrap_or_else(|| "CHECK failed".into())));
    }
    Ok(())
}

fn cmd_status() -> Result<()> {
    let _ = read_conf().ok();
    let resp = rpc(Request::Status)?;
    if !resp.ok {
        return Err(anyhow!(resp
            .error
            .unwrap_or_else(|| "STATUS failed".into())));
    }
    if resp.ready == Some(false) {
        return Err(anyhow!("agent is not ready"));
    }
    Ok(())
}

fn cmd_gc() -> Result<()> {
    let conf = read_conf()?;
    validate_conf(&conf)?;
    let attachments = conf
        .valid_attachments
        .into_iter()
        .map(|item| pertisk_common::rpc::GcAttachment {
            container_id: item.container_id,
            ifname: item.ifname,
        })
        .collect();
    let resp = rpc(Request::Gc { attachments })?;
    if !resp.ok {
        return Err(anyhow!(resp.error.unwrap_or_else(|| "GC failed".into())));
    }
    Ok(())
}

fn rpc(req: Request) -> Result<Response> {
    rpc_with_netns(req, None)
}

fn rpc_with_netns(req: Request, netns: Option<&str>) -> Result<Response> {
    let cfg = Config::from_env();
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    rt.block_on(async move {
        let stream = tokio::time::timeout(
            Duration::from_secs(5),
            UnixStream::connect(&cfg.socket_path),
        )
        .await
        .context("connect to agent timed out")?
        .with_context(|| format!("connect {}", cfg.socket_path.display()))?;
        let mut payload = serde_json::to_vec(&req)?;
        payload.push(b'\n');
        stream.writable().await?;
        send_line_and_fd(&stream, &payload, netns)?;
        let (reader, _) = stream.into_split();
        let mut lines = BufReader::new(reader).lines();
        let line = tokio::time::timeout(Duration::from_secs(10), lines.next_line())
            .await
            .context("agent response timed out")??
            .ok_or_else(|| anyhow!("agent closed connection"))?;
        Ok(serde_json::from_str(&line)?)
    })
}

fn send_line_and_fd(stream: &UnixStream, payload: &[u8], netns: Option<&str>) -> Result<()> {
    #[cfg(target_os = "linux")]
    {
        use nix::sys::socket::{sendmsg, ControlMessage, MsgFlags};
        use std::io::IoSlice;
        use std::os::fd::AsRawFd;

        let file = match netns {
            Some(path) if !path.is_empty() => {
                Some(std::fs::File::open(path).with_context(|| format!("open netns {path}"))?)
            }
            _ => None,
        };
        let iov = [IoSlice::new(payload)];
        let fd_buf;
        let cmsgs;
        let cmsg_slice: &[ControlMessage] = if let Some(file) = file.as_ref() {
            fd_buf = [file.as_raw_fd()];
            cmsgs = [ControlMessage::ScmRights(&fd_buf)];
            &cmsgs
        } else {
            &[]
        };
        sendmsg::<()>(
            stream.as_raw_fd(),
            &iov,
            cmsg_slice,
            MsgFlags::empty(),
            None,
        )
        .context("send ADD/CHECK with netns fd")?;
        Ok(())
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (stream, payload, netns);
        anyhow::bail!("CNI RPC requires Linux")
    }
}

fn read_conf() -> Result<NetConf> {
    let mut buf = String::new();
    io::stdin().read_to_string(&mut buf)?;
    if buf.trim().is_empty() {
        return Ok(NetConf {
            cni_version: Some(CNI_VERSION.to_string()),
            plugin_type: None,
            valid_attachments: Vec::new(),
        });
    }
    serde_json::from_str(&buf).context("parse CNI config")
}

fn validate_conf(conf: &NetConf) -> Result<()> {
    if let Some(version) = &conf.cni_version {
        if !SUPPORTED_CNI_VERSIONS.contains(&version.as_str()) {
            return Err(anyhow!("unsupported cniVersion {version}"));
        }
    }
    if let Some(t) = &conf.plugin_type {
        if t != "pertisk-cni" {
            return Err(anyhow!("unexpected plugin type {t}"));
        }
    }
    Ok(())
}

struct Args {
    container_id: String,
    netns: String,
    ifname: String,
    pod_namespace: String,
    pod_name: String,
    pod_uid: String,
}

impl Args {
    fn from_env() -> Result<Self> {
        let _ = env::var("CNI_PATH");
        let cni_args = parse_cni_args(&env::var("CNI_ARGS").unwrap_or_default());
        Ok(Self {
            container_id: required("CNI_CONTAINERID")?,
            netns: required("CNI_NETNS")?,
            ifname: env::var("CNI_IFNAME").unwrap_or_else(|_| "eth0".into()),
            pod_namespace: cni_args
                .get("K8S_POD_NAMESPACE")
                .cloned()
                .unwrap_or_default(),
            pod_name: cni_args.get("K8S_POD_NAME").cloned().unwrap_or_default(),
            pod_uid: cni_args.get("K8S_POD_UID").cloned().unwrap_or_default(),
        })
    }

    fn from_env_optional_netns() -> Result<Self> {
        let _ = env::var("CNI_PATH");
        let cni_args = parse_cni_args(&env::var("CNI_ARGS").unwrap_or_default());
        Ok(Self {
            container_id: required("CNI_CONTAINERID")?,
            netns: env::var("CNI_NETNS").unwrap_or_default(),
            ifname: env::var("CNI_IFNAME").unwrap_or_else(|_| "eth0".into()),
            pod_namespace: cni_args
                .get("K8S_POD_NAMESPACE")
                .cloned()
                .unwrap_or_default(),
            pod_name: cni_args.get("K8S_POD_NAME").cloned().unwrap_or_default(),
            pod_uid: cni_args.get("K8S_POD_UID").cloned().unwrap_or_default(),
        })
    }
}

fn parse_cni_args(raw: &str) -> std::collections::HashMap<String, String> {
    let mut out = std::collections::HashMap::new();
    for part in raw.split(';') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        if let Some((key, value)) = part.split_once('=') {
            out.insert(key.trim().to_string(), value.trim().to_string());
        }
    }
    out
}

fn required(key: &str) -> Result<String> {
    env::var(key).with_context(|| format!("missing {key}"))
}

#[cfg(test)]
mod tests {
    use super::parse_cni_args;

    #[test]
    fn parses_kubernetes_cni_args() {
        let args = parse_cni_args(
            "IgnoreUnknown=1;K8S_POD_NAMESPACE=kube-system;K8S_POD_NAME=coredns;K8S_POD_INFRA_CONTAINER_ID=abc",
        );
        assert_eq!(
            args.get("K8S_POD_NAMESPACE").map(String::as_str),
            Some("kube-system")
        );
        assert_eq!(
            args.get("K8S_POD_NAME").map(String::as_str),
            Some("coredns")
        );
    }
}
