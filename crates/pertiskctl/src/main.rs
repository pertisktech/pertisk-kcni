use anyhow::Result;
use clap::{Args, Parser, Subcommand};
use pertisk_common::flow::{FlowRecord, Identity};
use pertisk_common::rpc::{Request, Response};
use pertisk_common::Config;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;

#[derive(Parser, Debug)]
#[command(name = "pertiskctl", version, about = "pertisk-kcni CLI")]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand, Debug)]
enum Command {
    Version,
    Status,
    Endpoints,
    Peers,
    Peer {
        #[command(subcommand)]
        command: PeerCommand,
    },
    Maps,
    Policy {
        ip: Option<String>,
    },
    Drops,
    /// Recent flows from this node's agent, or cluster-wide with --relay
    Flows(FlowsArgs),
}

#[derive(Subcommand, Debug)]
enum PeerCommand {
    Add { cidr: String, underlay: String },
    Del { cidr: String },
}

#[derive(Args, Debug, Default)]
struct FlowsArgs {
    /// Keep printing new flows
    #[arg(long, short)]
    follow: bool,
    /// Maximum flows to print
    #[arg(long, default_value_t = 200)]
    limit: usize,
    /// forwarded, translated, dropped, or policy_denied
    #[arg(long)]
    verdict: Option<String>,
    /// new, close, or drop
    #[arg(long)]
    kind: Option<String>,
    /// Match either side of the flow
    #[arg(long)]
    ip: Option<String>,
    /// Match the destination or original destination port
    #[arg(long)]
    port: Option<u16>,
    #[arg(long, short)]
    namespace: Option<String>,
    #[arg(long)]
    pod: Option<String>,
    /// Print JSON lines instead of a table
    #[arg(long)]
    json: bool,
    /// Relay base URL, for example http://127.0.0.1:8080
    #[arg(long)]
    relay: Option<String>,
    /// Bearer token for the relay (or PERTISK_RELAY_TOKEN)
    #[arg(long, env = "PERTISK_RELAY_TOKEN", hide_env_values = true)]
    token: Option<String>,
}

#[tokio::main]
async fn main() -> Result<()> {
    match Cli::parse().command.unwrap_or(Command::Version) {
        Command::Version => {
            println!("pertiskctl {}", pertisk_common::VERSION);
            Ok(())
        }
        Command::Status => rpc(Request::Status).await,
        Command::Endpoints => rpc(Request::Endpoints).await,
        Command::Peers => rpc(Request::Peers).await,
        Command::Peer { command } => match command {
            PeerCommand::Add { cidr, underlay } => {
                rpc(Request::AddPeer {
                    cidr,
                    underlay: underlay.parse()?,
                })
                .await
            }
            PeerCommand::Del { cidr } => rpc(Request::DelPeer { cidr }).await,
        },
        Command::Maps => rpc(Request::Maps).await,
        Command::Policy { ip } => {
            let ip = match ip {
                Some(raw) => Some(raw.parse()?),
                None => None,
            };
            rpc(Request::Policy { ip }).await
        }
        Command::Drops => rpc(Request::Drops).await,
        Command::Flows(args) => match args.relay.clone() {
            Some(relay) => relay_flows(&relay, &args).await,
            None => node_flows(&args).await,
        },
    }
}

async fn call(req: &Request) -> Result<Response> {
    let cfg = Config::from_env();
    let stream = UnixStream::connect(&cfg.socket_path).await?;
    let (reader, mut writer) = stream.into_split();
    let mut payload = serde_json::to_vec(req)?;
    payload.push(b'\n');
    writer.write_all(&payload).await?;
    let mut lines = BufReader::new(reader).lines();
    let line = lines
        .next_line()
        .await?
        .ok_or_else(|| anyhow::anyhow!("empty agent response"))?;
    Ok(serde_json::from_str(&line)?)
}

async fn rpc(req: Request) -> Result<()> {
    let resp = call(&req).await?;
    println!("{}", serde_json::to_string_pretty(&resp)?);
    if resp.ok {
        Ok(())
    } else {
        anyhow::bail!(resp.error.unwrap_or_else(|| "request failed".into()))
    }
}

async fn node_flows(args: &FlowsArgs) -> Result<()> {
    let mut since = 0;
    let mut first = true;
    loop {
        let resp = call(&Request::Flows {
            since,
            limit: Some(10_000),
        })
        .await?;
        if !resp.ok {
            anyhow::bail!(resp.error.unwrap_or_else(|| "request failed".into()));
        }
        let page = resp.flows.unwrap_or_default();
        // A restarted agent starts numbering again from zero.
        let next = match page.flows.last() {
            Some(f) => f.seq,
            None if page.head < since => 0,
            None => since.max(page.head),
        };
        let mut flows: Vec<FlowRecord> = page
            .flows
            .into_iter()
            .filter(|f| matches(f, args))
            .collect();
        if first && flows.len() > args.limit {
            flows.drain(..flows.len() - args.limit);
        }
        print_flows(&flows, args.json)?;
        since = next;
        first = false;
        if !args.follow {
            return Ok(());
        }
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    }
}

async fn relay_flows(relay: &str, args: &FlowsArgs) -> Result<()> {
    let client = reqwest::Client::new();
    let base = relay.trim_end_matches('/');
    let mut since_ms = 0u64;
    loop {
        let mut query: Vec<(&str, String)> = vec![("limit", args.limit.to_string())];
        for (name, value) in [
            ("verdict", args.verdict.clone()),
            ("kind", args.kind.clone()),
            ("ip", args.ip.clone()),
            ("port", args.port.map(|p| p.to_string())),
            ("namespace", args.namespace.clone()),
            ("pod", args.pod.clone()),
        ] {
            if let Some(value) = value {
                query.push((name, value));
            }
        }
        if since_ms > 0 {
            query.push(("since_ms", since_ms.to_string()));
        }
        let mut req = client.get(format!("{base}/api/v1/flows")).query(&query);
        if let Some(token) = &args.token {
            req = req.bearer_auth(token);
        }
        let resp = req.send().await?;
        let status = resp.status();
        let body: serde_json::Value = resp.json().await?;
        if !status.is_success() {
            anyhow::bail!("relay returned {status}: {body}");
        }
        let mut flows: Vec<FlowRecord> =
            serde_json::from_value(body.get("flows").cloned().unwrap_or_default())?;
        flows.reverse();
        if let Some(last) = flows.last() {
            since_ms = since_ms.max(last.ts_ms + 1);
        }
        print_flows(&flows, args.json)?;
        if !args.follow {
            return Ok(());
        }
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    }
}

fn matches(f: &FlowRecord, args: &FlowsArgs) -> bool {
    if args.verdict.as_deref().is_some_and(|v| v != f.verdict) {
        return false;
    }
    if args.kind.as_deref().is_some_and(|k| k != f.kind) {
        return false;
    }
    if let Some(ip) = &args.ip {
        let hit = [Some(f.src), Some(f.dst), f.orig_src, f.orig_dst]
            .iter()
            .flatten()
            .any(|addr| addr.to_string() == *ip);
        if !hit {
            return false;
        }
    }
    if let Some(port) = args.port {
        if f.dport != port && f.orig_dport != Some(port) {
            return false;
        }
    }
    let ids = [f.src_id.as_ref(), f.dst_id.as_ref()];
    if let Some(ns) = &args.namespace {
        if !ids
            .iter()
            .flatten()
            .any(|id| id.namespace.as_deref() == Some(ns))
        {
            return false;
        }
    }
    if let Some(pod) = &args.pod {
        if !ids
            .iter()
            .flatten()
            .any(|id| id.name.as_deref() == Some(pod))
        {
            return false;
        }
    }
    true
}

fn print_flows(flows: &[FlowRecord], json: bool) -> Result<()> {
    for f in flows {
        if json {
            println!("{}", serde_json::to_string(f)?);
            continue;
        }
        let via = match (f.orig_dst, f.orig_dport) {
            (Some(addr), Some(port)) => format!(" via {}", endpoint(addr, port)),
            _ => String::new(),
        };
        let svc = f
            .service
            .as_ref()
            .map(|s| format!(" svc={}", label(s)))
            .unwrap_or_default();
        let detail = [
            f.reason.clone().map(|r| format!("reason={r}")),
            f.tcp_flags.clone(),
            (!f.policies.is_empty()).then(|| format!("policies={}", f.policies.join(","))),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" ");
        println!(
            "{} {:<14} {:<13} {} {} -> {} {}{}{} {}",
            clock(f.ts_ms),
            f.nodes.join(","),
            f.verdict,
            f.proto,
            side(f.src_id.as_ref(), endpoint(f.src, f.sport)),
            side(f.dst_id.as_ref(), endpoint(f.dst, f.dport)),
            f.kind,
            via,
            svc,
            detail
        );
    }
    Ok(())
}

fn endpoint(addr: std::net::IpAddr, port: u16) -> String {
    match addr {
        std::net::IpAddr::V6(v6) => format!("[{v6}]:{port}"),
        std::net::IpAddr::V4(v4) => format!("{v4}:{port}"),
    }
}

fn side(id: Option<&Identity>, addr: String) -> String {
    match id {
        Some(id) if id.name.is_some() => format!("{}({addr})", label(id)),
        _ => addr,
    }
}

fn label(id: &Identity) -> String {
    match (&id.namespace, id.workload.as_ref().or(id.name.as_ref())) {
        (Some(ns), Some(name)) => format!("{ns}/{name}"),
        (None, Some(name)) => name.clone(),
        _ => id.ip.clone(),
    }
}

fn clock(ts_ms: u64) -> String {
    let secs = ts_ms / 1000;
    format!(
        "{:02}:{:02}:{:02}.{:03}Z",
        (secs / 3600) % 24,
        (secs / 60) % 60,
        secs % 60,
        ts_ms % 1000
    )
}
