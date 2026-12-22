mod bpf;
mod cni_install;
mod crd;
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
mod flows;
mod health;
mod k8s;
mod k8s_h3;
mod l2;
mod lb;
mod net;
mod observe;
mod peers;
mod policy;
mod selector;
mod server;
mod services;

use anyhow::Result;
use clap::{Parser, Subcommand};
use pertisk_common::Config;
use tracing_subscriber::EnvFilter;

#[derive(Parser, Debug)]
#[command(name = "pertisk-agent", version, about = "pertisk-kcni node agent")]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand, Debug)]
enum Command {
    /// Print version and exit
    Version,
    /// Run the node agent
    Serve,
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    let cfg = Config::from_env();
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new(&cfg.log_level)),
        )
        .with_writer(std::io::stderr)
        .init();

    match cli.command.unwrap_or(Command::Serve) {
        Command::Version => {
            println!("pertisk-agent {}", pertisk_common::VERSION);
            Ok(())
        }
        Command::Serve => server::serve(cfg).await,
    }
}
