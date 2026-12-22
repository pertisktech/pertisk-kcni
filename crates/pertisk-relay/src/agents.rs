//! Discover node agents and poll their flow API.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, RwLock};
use std::time::Duration;

use anyhow::{Context, Result};
use pertisk_common::flow::{EdgesPage, FlowsPage, NodeStatus};
use serde::Serialize;
use tokio::task::JoinHandle;
use tracing::{debug, info, warn};

use crate::inventory::SharedInventory;
use crate::kube::Kube;
use crate::store::Store;

const FLOWS_EVERY: Duration = Duration::from_secs(1);
const EDGES_EVERY: Duration = Duration::from_secs(5);
const STATUS_EVERY: Duration = Duration::from_secs(10);
const DISCOVER_EVERY: Duration = Duration::from_secs(15);
const PAGE_LIMIT: usize = 2000;

#[derive(Clone, Debug, Default, Serialize)]
pub struct AgentState {
    pub name: String,
    pub ip: String,
    #[serde(skip)]
    pub pod: String,
    pub available: bool,
    pub last_seen_ms: u64,
    #[serde(skip)]
    pub status: Option<NodeStatus>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip)]
    pub lost: u64,
}

pub type Agents = Arc<RwLock<BTreeMap<String, AgentState>>>;

#[derive(Clone)]
pub struct AgentsConfig {
    pub namespace: String,
    pub selector: String,
    pub port: u16,
    pub send_token: bool,
}

#[derive(Clone)]
struct Ctx {
    http: reqwest::Client,
    store: Arc<Store>,
    inventory: SharedInventory,
    agents: Agents,
    cfg: AgentsConfig,
}

pub fn spawn(
    kube: Kube,
    store: Arc<Store>,
    inventory: SharedInventory,
    agents: Agents,
    cfg: AgentsConfig,
) {
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        // Below the agent's 90s keep-alive so a pooled socket is never reused as it closes.
        .pool_idle_timeout(Duration::from_secs(30))
        .build()
        .expect("HTTP client");
    let ctx = Ctx {
        http,
        store,
        inventory,
        agents,
        cfg,
    };
    tokio::spawn(async move {
        let mut pollers: HashMap<String, (String, JoinHandle<()>)> = HashMap::new();
        // Flows ingested before the first inventory would all be named "world".
        while ctx.inventory.read().unwrap().nodes.is_empty() {
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
        loop {
            match discover(&kube, &ctx.cfg).await {
                Ok(found) => {
                    pollers.retain(|pod, (ip, handle)| {
                        let keep = found.iter().any(|a| &a.pod == pod && &a.ip == ip);
                        if !keep {
                            handle.abort();
                        }
                        keep
                    });
                    {
                        let mut agents = ctx.agents.write().unwrap();
                        agents.retain(|node, _| found.iter().any(|a| &a.name == node));
                    }
                    for agent in found {
                        if pollers.contains_key(&agent.pod) {
                            continue;
                        }
                        info!(node = %agent.name, ip = %agent.ip, "polling agent");
                        ctx.store.forget_node(&agent.name);
                        ctx.agents
                            .write()
                            .unwrap()
                            .insert(agent.name.clone(), agent.clone());
                        let handle =
                            tokio::spawn(poll(ctx.clone(), agent.name.clone(), agent.ip.clone()));
                        pollers.insert(agent.pod, (agent.ip, handle));
                    }
                }
                Err(err) => warn!(error = %format!("{err:#}"), "agent discovery failed"),
            }
            tokio::time::sleep(DISCOVER_EVERY).await;
        }
    });
}

async fn discover(kube: &Kube, cfg: &AgentsConfig) -> Result<Vec<AgentState>> {
    let selector = cfg.selector.replace('=', "%3D").replace(',', "%2C");
    let pods = kube
        .get(&format!(
            "/api/v1/namespaces/{}/pods?labelSelector={selector}",
            cfg.namespace
        ))
        .await?;
    Ok(pods
        .get("items")
        .and_then(|v| v.as_array())
        .into_iter()
        .flatten()
        .filter(|p| p.pointer("/status/phase").and_then(|v| v.as_str()) == Some("Running"))
        .filter_map(|p| {
            let ip = p.pointer("/status/podIP")?.as_str()?.to_string();
            Some(AgentState {
                name: p.pointer("/spec/nodeName")?.as_str()?.to_string(),
                pod: p.pointer("/metadata/name")?.as_str()?.to_string(),
                ip,
                ..Default::default()
            })
        })
        .collect())
}

async fn poll(ctx: Ctx, node: String, ip: String) {
    let host = if ip.contains(':') {
        format!("[{ip}]")
    } else {
        ip
    };
    let base = format!("http://{host}:{}", ctx.cfg.port);
    let mut head = 0u64;
    let mut ticks = 0u64;
    loop {
        let mut ok = true;
        match get::<FlowsPage>(
            &ctx,
            &format!("{base}/v1/flows?since={head}&limit={PAGE_LIMIT}"),
        )
        .await
        {
            Ok(page) => {
                if page.head < head {
                    debug!(%node, "agent sequence reset");
                    head = 0;
                    ctx.store.forget_node(&node);
                } else {
                    let lost = if head > 0 { page.lost } else { 0 };
                    if let Some(last) = page.flows.last() {
                        head = last.seq;
                    } else if head == 0 {
                        head = page.head;
                    }
                    let now = wall_ms();
                    let inv = Arc::clone(&ctx.inventory.read().unwrap());
                    let more = page.flows.len() >= PAGE_LIMIT;
                    ctx.store.ingest_flows(page.flows, &inv, now);
                    if let Some(a) = ctx.agents.write().unwrap().get_mut(&node) {
                        a.lost += lost;
                    }
                    if more {
                        continue;
                    }
                }
            }
            Err(err) => {
                ok = false;
                mark(&ctx, &node, Some(format!("{err:#}")));
            }
        }
        if ok && ticks % (EDGES_EVERY.as_secs() / FLOWS_EVERY.as_secs()) == 0 {
            match get::<EdgesPage>(&ctx, &format!("{base}/v1/edges")).await {
                Ok(page) => {
                    let inv = Arc::clone(&ctx.inventory.read().unwrap());
                    ctx.store.ingest_edges(&node, &page.edges, &inv, wall_ms());
                }
                Err(err) => {
                    ok = false;
                    mark(&ctx, &node, Some(format!("{err:#}")));
                }
            }
        }
        if ok && ticks % (STATUS_EVERY.as_secs() / FLOWS_EVERY.as_secs()) == 0 {
            match get::<NodeStatus>(&ctx, &format!("{base}/v1/status")).await {
                Ok(status) => {
                    if let Some(a) = ctx.agents.write().unwrap().get_mut(&node) {
                        a.status = Some(status);
                    }
                }
                Err(err) => {
                    ok = false;
                    mark(&ctx, &node, Some(format!("{err:#}")));
                }
            }
        }
        if ok {
            mark(&ctx, &node, None);
        }
        ticks += 1;
        tokio::time::sleep(FLOWS_EVERY).await;
    }
}

fn mark(ctx: &Ctx, node: &str, error: Option<String>) {
    if let Some(a) = ctx.agents.write().unwrap().get_mut(node) {
        if error.is_some() && a.error != error {
            warn!(%node, error = error.as_deref().unwrap_or_default(), "agent poll failed");
        }
        a.available = error.is_none();
        if error.is_none() {
            a.last_seen_ms = wall_ms();
        }
        a.error = error;
    }
}

async fn get<T: serde::de::DeserializeOwned>(ctx: &Ctx, url: &str) -> Result<T> {
    let mut req = ctx.http.get(url);
    if ctx.cfg.send_token {
        req = req.bearer_auth(Kube::token()?);
    }
    let resp = req.send().await.with_context(|| format!("GET {url}"))?;
    let status = resp.status();
    if !status.is_success() {
        anyhow::bail!("GET {url}: {status}");
    }
    resp.json().await.with_context(|| format!("decode {url}"))
}

pub fn wall_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}
