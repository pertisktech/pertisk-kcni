use anyhow::Result;
use clap::{Parser, Subcommand};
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
}

#[derive(Subcommand, Debug)]
enum PeerCommand {
    Add { cidr: String, underlay: String },
    Del { cidr: String },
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
    }
}

async fn rpc(req: Request) -> Result<()> {
    let cfg = Config::from_env();
    let stream = UnixStream::connect(&cfg.socket_path).await?;
    let (reader, mut writer) = stream.into_split();
    let mut payload = serde_json::to_vec(&req)?;
    payload.push(b'\n');
    writer.write_all(&payload).await?;
    let mut lines = BufReader::new(reader).lines();
    let line = lines
        .next_line()
        .await?
        .ok_or_else(|| anyhow::anyhow!("empty agent response"))?;
    let resp: Response = serde_json::from_str(&line)?;
    println!("{}", serde_json::to_string_pretty(&resp)?);
    if resp.ok {
        Ok(())
    } else {
        anyhow::bail!(resp.error.unwrap_or_else(|| "request failed".into()))
    }
}
