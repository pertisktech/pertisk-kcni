//! Cluster-wide flow relay and admin UI server.

mod agents;
mod api;
mod auth;
mod graph;
mod inventory;
mod kube;
#[allow(dead_code)]
#[path = "../../pertisk-agent/src/selector.rs"]
mod selector;
mod store;

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, RwLock};
use std::time::Duration;

use anyhow::{Context, Result};
use clap::Parser;
use tracing::info;
use tracing_subscriber::EnvFilter;

#[derive(Parser, Debug)]
#[command(
    name = "pertisk-relay",
    version,
    about = "pertisk-kcni flow relay and UI"
)]
struct Args {
    #[arg(long, env = "PERTISK_RELAY_ADDR", default_value = "0.0.0.0:8080")]
    addr: SocketAddr,
    #[arg(
        long,
        env = "PERTISK_RELAY_UI_DIR",
        default_value = "/usr/share/pertisk-kcni/ui"
    )]
    ui_dir: PathBuf,
    /// `token` validates Kubernetes bearer tokens; `none` trusts every caller.
    #[arg(long, env = "PERTISK_RELAY_AUTH", default_value = "token", value_parser = ["token", "none"])]
    auth: String,
    #[arg(
        long,
        env = "PERTISK_RELAY_AGENT_NAMESPACE",
        default_value = "kube-system"
    )]
    agent_namespace: String,
    #[arg(
        long,
        env = "PERTISK_RELAY_AGENT_SELECTOR",
        default_value = "app.kubernetes.io/name=pertisk-kcni"
    )]
    agent_selector: String,
    #[arg(long, env = "PERTISK_RELAY_AGENT_PORT", default_value_t = 9965)]
    agent_port: u16,
    /// Send the relay ServiceAccount token to agents (agents run TokenReview).
    #[arg(long, env = "PERTISK_RELAY_AGENT_AUTH", default_value_t = true, action = clap::ArgAction::Set)]
    agent_auth: bool,
    #[arg(long, env = "PERTISK_RELAY_WINDOW", default_value_t = 900)]
    window_s: u64,
    #[arg(long, env = "PERTISK_RELAY_MAX_FLOWS", default_value_t = 50_000)]
    max_flows: usize,
    #[arg(long, env = "PERTISK_RELAY_INVENTORY_INTERVAL", default_value_t = 15)]
    inventory_s: u64,
    /// Mark the session cookie `Secure` (set when served over HTTPS).
    #[arg(long, env = "PERTISK_RELAY_SECURE_COOKIE", default_value_t = false, action = clap::ArgAction::Set)]
    secure_cookie: bool,
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_ansi(std::io::IsTerminal::is_terminal(&std::io::stdout()))
        .with_env_filter(
            EnvFilter::try_from_env("PERTISK_LOG").unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();
    let args = Args::parse();
    let kube = kube::Kube::in_cluster()?;
    let shared: inventory::SharedInventory = Arc::new(RwLock::new(Arc::default()));
    let store = store::Store::new(args.window_s.max(60) * 1000, args.max_flows);
    let agents: agents::Agents = Arc::default();

    inventory::spawn(
        kube.clone(),
        Arc::clone(&shared),
        Duration::from_secs(args.inventory_s.max(5)),
    );
    agents::spawn(
        kube.clone(),
        Arc::clone(&store),
        Arc::clone(&shared),
        Arc::clone(&agents),
        agents::AgentsConfig {
            namespace: args.agent_namespace.clone(),
            selector: args.agent_selector.clone(),
            port: args.agent_port,
            send_token: args.agent_auth,
        },
    );

    let app = Arc::new(api::App {
        store,
        inventory: Arc::clone(&shared),
        agents,
        auth: auth::Auth::new(args.auth == "token", args.secure_cookie, Some(kube), shared),
    });
    let router = api::router(app, &args.ui_dir);
    let listener = tokio::net::TcpListener::bind(args.addr)
        .await
        .with_context(|| format!("bind {}", args.addr))?;
    info!(addr = %args.addr, auth = %args.auth, ui = %args.ui_dir.display(), "relay listening");
    axum::serve(listener, router)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await?;
    Ok(())
}
