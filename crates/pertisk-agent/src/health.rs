use std::sync::atomic::Ordering;
use std::sync::Arc;

use anyhow::{Context, Result};
use pertisk_common::rpc::drop_reason_name;
use pertisk_common::DROP_SLOTS;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tracing::{error, info};

use crate::observe::Hub;

pub fn spawn(addr: String, hub: Arc<Hub>) {
    tokio::spawn(async move {
        if let Err(err) = serve(addr, hub).await {
            error!(error = %err, "health server exited");
        }
    });
}

async fn serve(addr: String, hub: Arc<Hub>) -> Result<()> {
    let listener = TcpListener::bind(&addr)
        .await
        .with_context(|| format!("bind health {addr}"))?;
    info!(%addr, "health listening");
    loop {
        let (mut stream, _) = listener.accept().await?;
        let hub = Arc::clone(&hub);
        tokio::spawn(async move {
            let req = read_headers(&mut stream).await;
            let path = req.split_whitespace().nth(1).unwrap_or("/");
            let (status, content_type, body) = match path {
                "/healthz" | "/health" => ("200 OK", "text/plain", "ok\n".to_string()),
                "/readyz" | "/ready" => {
                    if hub.ready.load(Ordering::Relaxed) && bpffs_ready() {
                        ("200 OK", "text/plain", "ok\n".to_string())
                    } else {
                        (
                            "503 Service Unavailable",
                            "text/plain",
                            "not ready\n".to_string(),
                        )
                    }
                }
                "/metrics" => (
                    "200 OK",
                    "text/plain; version=0.0.4",
                    render_metrics(&hub).await,
                ),
                _ => ("404 Not Found", "text/plain", "not found\n".to_string()),
            };
            let resp = format!(
                "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(resp.as_bytes()).await;
            let _ = stream.flush().await;
            let _ = stream.shutdown().await;
        });
    }
}

async fn render_metrics(hub: &Hub) -> String {
    let mut out = String::new();
    let attach = hub.attach_failures.load(Ordering::Relaxed);
    metric(
        &mut out,
        "pertisk_attach_failures_total",
        "Endpoint attach failures",
        "counter",
        attach,
    );
    metric(
        &mut out,
        "pertisk_policy_compile_failures_total",
        "NetworkPolicy compile or map replace failures; last good maps kept",
        "counter",
        hub.policy_compile_failures.load(Ordering::Relaxed),
    );
    let state = hub.state.lock().await.clone();
    let Some(state) = state else {
        return out;
    };
    let guard = state.lock().await;
    let endpoints = guard
        .dataplane
        .as_ref()
        .and_then(|dp| dp.endpoints().ok())
        .map(|v| v.len())
        .unwrap_or(0);
    metric(
        &mut out,
        "pertisk_endpoints",
        "Local endpoint count",
        "gauge",
        endpoints as u64,
    );
    metric(
        &mut out,
        "pertisk_overlay_peers",
        "Overlay peer count",
        "gauge",
        guard.peers.len() as u64,
    );
    metric(
        &mut out,
        "pertisk_ipam_allocated",
        "IPAM allocated addresses",
        "gauge",
        guard.ipam.allocated() as u64,
    );
    metric(
        &mut out,
        "pertisk_ipam_free",
        "IPAM free addresses",
        "gauge",
        guard.ipam.capacity().saturating_sub(guard.ipam.allocated()) as u64,
    );
    let backends = guard
        .dataplane
        .as_ref()
        .and_then(|dp| dp.services().ok())
        .map(|svcs| svcs.iter().map(|s| s.backends.len()).sum::<usize>())
        .unwrap_or(0);
    metric(
        &mut out,
        "pertisk_service_backends",
        "Programmed Service backends",
        "gauge",
        backends as u64,
    );
    let policy_allow = guard
        .dataplane
        .as_ref()
        .map(|dp| dp.policy_allow_count())
        .unwrap_or(0);
    metric(
        &mut out,
        "pertisk_policy_allows_total",
        "Packets allowed by NetworkPolicy",
        "counter",
        policy_allow,
    );
    let drops = guard
        .dataplane
        .as_ref()
        .map(|dp| dp.drop_counts())
        .unwrap_or_else(|| vec![0; DROP_SLOTS as usize]);
    out.push_str("# HELP pertisk_drops_total Packets dropped by reason\n");
    out.push_str("# TYPE pertisk_drops_total counter\n");
    for (idx, count) in drops.iter().enumerate().take(7) {
        out.push_str(&format!(
            "pertisk_drops_total{{reason=\"{}\"}} {count}\n",
            drop_reason_name(idx as u32)
        ));
    }
    let other: u64 = drops.iter().skip(7).copied().sum();
    if drops.len() > 7 {
        out.push_str(&format!(
            "pertisk_drops_total{{reason=\"other\"}} {other}\n"
        ));
    }
    drop(guard);
    if let Some(flows) = hub.flows.get() {
        render_flow_metrics(&mut out, flows);
    }
    let policy_deny = drops.get(5).copied().unwrap_or(0);
    metric(
        &mut out,
        "pertisk_policy_denies_total",
        "Packets denied by NetworkPolicy",
        "counter",
        policy_deny,
    );
    out
}

pub(crate) async fn read_headers(stream: &mut tokio::net::TcpStream) -> String {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 1024];
    loop {
        match stream.read(&mut tmp).await {
            Ok(0) => break,
            Ok(n) => {
                buf.extend_from_slice(&tmp[..n]);
                if buf.windows(4).any(|w| w == b"\r\n\r\n") || buf.len() >= 8192 {
                    break;
                }
            }
            Err(_) => break,
        }
    }
    String::from_utf8_lossy(&buf).into_owned()
}

fn bpffs_ready() -> bool {
    #[cfg(target_os = "linux")]
    {
        std::fs::read_to_string("/proc/mounts")
            .unwrap_or_default()
            .lines()
            .any(|line| {
                let mut parts = line.split_whitespace();
                let _src = parts.next();
                parts.next() == Some("/sys/fs/bpf") && parts.next() == Some("bpf")
            })
    }
    #[cfg(not(target_os = "linux"))]
    {
        true
    }
}

fn render_flow_metrics(out: &mut String, flows: &crate::flows::FlowHub) {
    out.push_str("# HELP pertisk_flows_total Flow events read from the datapath by kind\n");
    out.push_str("# TYPE pertisk_flows_total counter\n");
    for (kind, value) in [
        ("new", &flows.new_total),
        ("close", &flows.close_total),
        ("drop", &flows.drop_total),
    ] {
        out.push_str(&format!(
            "pertisk_flows_total{{kind=\"{kind}\"}} {}\n",
            value.load(Ordering::Relaxed)
        ));
    }
    let stats = flows.stats();
    metric(
        out,
        "pertisk_flow_events_lost_total",
        "Flow events dropped by the agent rate limit",
        "counter",
        stats.rate_limited,
    );
    metric(
        out,
        "pertisk_flow_track_entries",
        "Entries in the FLOW_TRACK map at the last drain",
        "gauge",
        stats.track_entries,
    );
    metric(
        out,
        "pertisk_flow_edges",
        "Per-node flow edges kept for the relay",
        "gauge",
        stats.edges,
    );
}

fn metric(out: &mut String, name: &str, help: &str, kind: &str, value: u64) {
    out.push_str(&format!("# HELP {name} {help}\n"));
    out.push_str(&format!("# TYPE {name} {kind}\n"));
    out.push_str(&format!("{name} {value}\n"));
}
