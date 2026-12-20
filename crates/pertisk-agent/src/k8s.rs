use std::collections::HashSet;
use std::net::Ipv4Addr;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use bytes::Bytes;
use serde_json::Value;
use tracing::{info, warn};

use crate::peers::Peer;
use crate::server::SharedState;

const TOKEN_PATH: &str = "/var/run/secrets/kubernetes.io/serviceaccount/token";
const CA_PATH: &str = "/var/run/secrets/kubernetes.io/serviceaccount/ca.crt";

#[derive(Clone)]
pub struct Client {
    http: reqwest::Client,
    base: String,
    h3: Option<Arc<crate::k8s_h3::H3>>,
}

enum Response {
    Tcp(reqwest::Response),
    H3(crate::k8s_h3::Response),
}

impl Response {
    fn status(&self) -> reqwest::StatusCode {
        match self {
            Response::Tcp(resp) => resp.status(),
            Response::H3(resp) => resp.status,
        }
    }

    async fn text(self) -> String {
        match self {
            Response::Tcp(resp) => resp.text().await.unwrap_or_default(),
            Response::H3(resp) => resp.text().await,
        }
    }

    async fn chunk(&mut self) -> Result<Option<Bytes>> {
        match self {
            Response::Tcp(resp) => Ok(resp.chunk().await?),
            Response::H3(resp) => resp.chunk().await,
        }
    }
}

#[derive(Clone, Debug)]
pub struct LocalPod {
    pub namespace: String,
    pub name: String,
    pub uid: String,
}

impl Client {
    pub fn in_cluster() -> Result<Self> {
        let host = std::env::var("KUBERNETES_SERVICE_HOST")
            .context("KUBERNETES_SERVICE_HOST is not set")?;
        let port = std::env::var("KUBERNETES_SERVICE_PORT").unwrap_or_else(|_| "443".into());
        let host = if host.contains(':') && !host.starts_with('[') {
            format!("[{host}]")
        } else {
            host
        };
        let ca = std::fs::read(CA_PATH).ok();
        let mut builder = reqwest::Client::builder().use_rustls_tls();
        if let Some(ca) = &ca {
            builder = builder.add_root_certificate(reqwest::Certificate::from_pem(ca)?);
        }
        // PERTISK_KUBE_HTTP3=false keeps every request on TCP.
        let h3_enabled = !matches!(
            std::env::var("PERTISK_KUBE_HTTP3").as_deref(),
            Ok("0" | "false" | "FALSE" | "no" | "NO")
        );
        let h3 = if h3_enabled {
            match port
                .parse()
                .map_err(anyhow::Error::from)
                .and_then(|port| crate::k8s_h3::H3::new(&host, port, ca.as_deref()))
            {
                Ok(h3) => Some(Arc::new(h3)),
                Err(err) => {
                    warn!(error = %err, "HTTP/3 to apiserver disabled; using TCP");
                    None
                }
            }
        } else {
            None
        };
        Ok(Self {
            http: builder.build()?,
            base: format!("https://{host}:{port}"),
            h3,
        })
    }

    async fn send(
        &self,
        method: reqwest::Method,
        path: &str,
        content_type: Option<&str>,
        body: Option<Vec<u8>>,
    ) -> Result<Response> {
        let token = read_token()?;
        let body = body.map(Bytes::from);
        if let Some(h3) = &self.h3 {
            if let Some(result) = h3
                .request(&method, path, &token, content_type, body.clone())
                .await
            {
                return Ok(Response::H3(
                    result.with_context(|| format!("{method} {path}"))?,
                ));
            }
        }
        let mut request = self
            .http
            .request(method.clone(), format!("{}{path}", self.base))
            .bearer_auth(token);
        if let Some(content_type) = content_type {
            request = request.header("Content-Type", content_type);
        }
        if let Some(body) = body {
            request = request.body(body);
        }
        Ok(Response::Tcp(
            request
                .send()
                .await
                .with_context(|| format!("{method} {path}"))?,
        ))
    }

    async fn get_inner(&self, path: &str) -> Result<Value> {
        match self.get_optional(path).await? {
            Some(value) => Ok(value),
            None => anyhow::bail!("GET {path} failed: 404"),
        }
    }

    pub async fn get_optional(&self, path: &str) -> Result<Option<Value>> {
        let resp = self.send(reqwest::Method::GET, path, None, None).await?;
        let status = resp.status();
        let body = resp.text().await;
        if status.as_u16() == 404 {
            return Ok(None);
        }
        if !status.is_success() {
            anyhow::bail!("GET {path} failed: {status} {body}");
        }
        Ok(Some(serde_json::from_str(&body)?))
    }

    pub async fn post_json(&self, path: &str, body: &Value) -> Result<Value> {
        self.send_json(reqwest::Method::POST, path, body, "application/json")
            .await
    }

    pub async fn put_json(&self, path: &str, body: &Value) -> Result<Value> {
        self.send_json(reqwest::Method::PUT, path, body, "application/json")
            .await
    }

    pub async fn patch_json(&self, path: &str, body: &Value) -> Result<Value> {
        self.send_json(
            reqwest::Method::PATCH,
            path,
            body,
            "application/merge-patch+json",
        )
        .await
    }

    pub async fn delete(&self, path: &str) -> Result<()> {
        let resp = self.send(reqwest::Method::DELETE, path, None, None).await?;
        let status = resp.status();
        if status.as_u16() == 404 || status.is_success() {
            return Ok(());
        }
        let body = resp.text().await;
        anyhow::bail!("DELETE {path} failed: {status} {body}");
    }

    async fn send_json(
        &self,
        method: reqwest::Method,
        path: &str,
        body: &Value,
        content_type: &str,
    ) -> Result<Value> {
        let resp = self
            .send(
                method.clone(),
                path,
                Some(content_type),
                Some(serde_json::to_vec(body)?),
            )
            .await?;
        let status = resp.status();
        let text = resp.text().await;
        if !status.is_success() {
            anyhow::bail!("{method} {path} failed: {status} {text}");
        }
        if text.is_empty() {
            return Ok(Value::Null);
        }
        Ok(serde_json::from_str(&text)?)
    }

    pub async fn get_node(&self, name: &str) -> Result<Value> {
        self.get_inner(&format!("/api/v1/nodes/{name}")).await
    }

    pub async fn list_nodes(&self) -> Result<Value> {
        self.get_inner("/api/v1/nodes").await
    }

    pub async fn get(&self, path: &str) -> Result<Value> {
        self.get_inner(path).await
    }

    pub async fn list_pods_on_node(&self, node: &str) -> Result<Vec<LocalPod>> {
        let value = self
            .get_inner(&format!(
                "/api/v1/pods?fieldSelector=spec.nodeName={}",
                urlencoding_lite(node)
            ))
            .await?;
        Ok(pods_from_list(&value))
    }
}

pub async fn wait_node_cidr(client: &Client, node_name: &str) -> Result<String> {
    loop {
        match client.get_node(node_name).await {
            Ok(node) => {
                if let Some(cidr) = node_ipv4_cidr(&node) {
                    info!(node = node_name, %cidr, "using Node.spec.podCIDR");
                    return Ok(cidr);
                }
                warn!(node = node_name, "Node.spec.podCIDR is empty; waiting");
            }
            Err(err) => warn!(error = %err, "read local Node failed"),
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}

pub async fn wait_node_cidr6(client: &Client, node_name: &str) -> Result<String> {
    loop {
        match client.get_node(node_name).await {
            Ok(node) => {
                if let Some(cidr) = node_ipv6_cidr(&node) {
                    info!(node = node_name, %cidr, "using Node.spec.podCIDRs IPv6");
                    return Ok(cidr);
                }
                warn!(
                    node = node_name,
                    "Node.spec.podCIDRs has no IPv6 block; waiting"
                );
            }
            Err(err) => warn!(error = %err, "read local Node failed"),
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}

pub fn spawn_watches(client: Client, node_name: String, state: SharedState) {
    let node_client = client.clone();
    let node_name_watch = node_name.clone();
    let node_state = state.clone();
    tokio::spawn(async move {
        loop {
            if let Err(err) = watch_nodes(
                node_client.clone(),
                node_name_watch.clone(),
                node_state.clone(),
            )
            .await
            {
                warn!(error = %err, "node watch ended");
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    });
    let pod_client = client.clone();
    let pod_node = node_name;
    let pod_state = state.clone();
    tokio::spawn(async move {
        loop {
            if let Err(err) =
                watch_pods(pod_client.clone(), pod_node.clone(), pod_state.clone()).await
            {
                warn!(error = %err, "pod watch ended");
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    });
    let svc_client = client.clone();
    let svc_state = state.clone();
    tokio::spawn(async move {
        loop {
            if let Err(err) = watch_services(svc_client.clone(), svc_state.clone()).await {
                warn!(error = %err, "service watch ended");
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    });
    tokio::spawn(async move {
        loop {
            if let Err(err) = watch_policy(client.clone(), state.clone()).await {
                warn!(error = %err, "policy watch ended");
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    });
}

async fn watch_policy(client: Client, state: SharedState) -> Result<()> {
    crate::policy::sync_policy(&client, &state).await?;
    let pods = client.get("/api/v1/pods").await?;
    let namespaces = client.get("/api/v1/namespaces").await?;
    let policies = client
        .get("/apis/networking.k8s.io/v1/networkpolicies")
        .await?;
    let knp = client
        .get_optional(&pertisk_api::network_policies_path())
        .await?;
    let kcnp = client
        .get_optional(&pertisk_api::clusterwide_network_policies_path())
        .await?;
    let pod_rv = resource_version(&pods);
    let ns_rv = resource_version(&namespaces);
    let pol_rv = resource_version(&policies);
    let client_b = client.clone();
    let state_b = state.clone();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(15)).await;
            if let Err(err) = crate::policy::sync_policy(&client_b, &state_b).await {
                warn!(error = %err, "policy resync failed");
            }
        }
    });
    spawn_policy_watch(
        client.clone(),
        state.clone(),
        format!("/api/v1/pods?watch=true&resourceVersion={pod_rv}"),
    );
    spawn_policy_watch(
        client.clone(),
        state.clone(),
        format!("/api/v1/namespaces?watch=true&resourceVersion={ns_rv}"),
    );
    if let Some(list) = knp {
        spawn_policy_watch(
            client.clone(),
            state.clone(),
            format!(
                "{}?watch=true&resourceVersion={}",
                pertisk_api::network_policies_path(),
                resource_version(&list)
            ),
        );
    }
    if let Some(list) = kcnp {
        spawn_policy_watch(
            client.clone(),
            state.clone(),
            format!(
                "{}?watch=true&resourceVersion={}",
                pertisk_api::clusterwide_network_policies_path(),
                resource_version(&list)
            ),
        );
    }
    watch_loop(
        &client,
        &format!("/apis/networking.k8s.io/v1/networkpolicies?watch=true&resourceVersion={pol_rv}"),
        |_| {
            let client = client.clone();
            let state = state.clone();
            async move { crate::policy::sync_policy(&client, &state).await }
        },
    )
    .await
}

fn spawn_policy_watch(client: Client, state: SharedState, path: String) {
    tokio::spawn(async move {
        loop {
            if let Err(err) = watch_loop(&client, &path, |_| {
                let client = client.clone();
                let state = state.clone();
                async move { crate::policy::sync_policy(&client, &state).await }
            })
            .await
            {
                warn!(error = %err, path = %path, "policy watch ended");
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    });
}

async fn watch_services(client: Client, state: SharedState) -> Result<()> {
    crate::services::sync_services(&client, &state).await?;
    let services = client.get("/api/v1/services").await?;
    let slices = client
        .get("/apis/discovery.k8s.io/v1/endpointslices")
        .await?;
    let svc_rv = resource_version(&services);
    let slice_rv = resource_version(&slices);
    let client_b = client.clone();
    let state_b = state.clone();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(15)).await;
            if let Err(err) = crate::services::sync_services(&client_b, &state_b).await {
                warn!(error = %err, "service resync failed");
            }
            if let Err(err) = crate::policy::sync_policy(&client_b, &state_b).await {
                warn!(error = %err, "policy resync after services failed");
            }
        }
    });
    let client_slice = client.clone();
    let state_slice = state.clone();
    tokio::spawn(async move {
        loop {
            if let Err(err) = watch_loop(
                &client_slice,
                &format!("/apis/discovery.k8s.io/v1/endpointslices?watch=true&resourceVersion={slice_rv}"),
                |_| {
                    let client = client_slice.clone();
                    let state = state_slice.clone();
                    async move {
                        crate::services::sync_services(&client, &state).await?;
                        crate::policy::sync_policy(&client, &state).await
                    }
                },
            )
            .await
            {
                warn!(error = %err, "endpointslice watch ended");
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    });
    watch_loop(
        &client,
        &format!("/api/v1/services?watch=true&resourceVersion={svc_rv}"),
        |_| {
            let client = client.clone();
            let state = state.clone();
            async move {
                crate::services::sync_services(&client, &state).await?;
                crate::policy::sync_policy(&client, &state).await
            }
        },
    )
    .await
}

async fn watch_nodes(client: Client, node_name: String, state: SharedState) -> Result<()> {
    let list = client.list_nodes().await?;
    let rv = resource_version(&list);
    {
        let mut guard = state.lock().await;
        if let Some(items) = list.get("items").and_then(|v| v.as_array()) {
            for node in items {
                apply_node(&mut guard, &node_name, node).await?;
            }
        }
    }
    watch_loop(
        &client,
        &format!("/api/v1/nodes?watch=true&resourceVersion={rv}"),
        |event| {
            let state = state.clone();
            let node_name = node_name.clone();
            async move {
                let mut guard = state.lock().await;
                match event_type(&event) {
                    "ADDED" | "MODIFIED" => {
                        if let Some(obj) = event.get("object") {
                            apply_node(&mut guard, &node_name, obj).await?;
                        }
                    }
                    "DELETED" => {
                        if let Some(obj) = event.get("object") {
                            let name = obj
                                .pointer("/metadata/name")
                                .and_then(|v| v.as_str())
                                .unwrap_or_default();
                            if name != node_name {
                                if let Some(cidr) = node_ipv4_cidr(obj) {
                                    crate::server::del_peer_locked(&mut guard, &cidr)?;
                                }
                            }
                        }
                    }
                    _ => {}
                }
                Ok(())
            }
        },
    )
    .await
}

async fn watch_pods(client: Client, node_name: String, state: SharedState) -> Result<()> {
    let pods = client.list_pods_on_node(&node_name).await?;
    crate::server::cleanup_missing_pods(&state, &pods).await?;
    let list = client
        .get(&format!(
            "/api/v1/pods?fieldSelector=spec.nodeName={}",
            urlencoding_lite(&node_name)
        ))
        .await?;
    let rv = resource_version(&list);
    watch_loop(
        &client,
        &format!(
            "/api/v1/pods?watch=true&fieldSelector=spec.nodeName={}&resourceVersion={rv}",
            urlencoding_lite(&node_name)
        ),
        |event| {
            let state = state.clone();
            async move {
                if event_type(&event) == "DELETED" {
                    if let Some(obj) = event.get("object") {
                        if let Some(pod) = pod_from_value(obj) {
                            crate::server::cleanup_pod(&state, &pod).await?;
                        }
                    }
                }
                Ok(())
            }
        },
    )
    .await
}

pub async fn watch_loop<F, Fut>(client: &Client, path: &str, mut on_event: F) -> Result<()>
where
    F: FnMut(Value) -> Fut,
    Fut: std::future::Future<Output = Result<()>>,
{
    let mut resp = client
        .send(reqwest::Method::GET, path, None, None)
        .await
        .with_context(|| format!("WATCH {path}"))?;
    if !resp.status().is_success() {
        anyhow::bail!("WATCH {path} failed: {}", resp.status());
    }
    let mut buf = Vec::new();
    while let Some(chunk) = resp.chunk().await? {
        buf.extend_from_slice(&chunk);
        while let Some(pos) = buf.iter().position(|b| *b == b'\n') {
            let line = buf.drain(..=pos).collect::<Vec<_>>();
            let line = String::from_utf8_lossy(&line);
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            let event: Value = serde_json::from_str(line)?;
            if event_type(&event) == "ERROR" {
                anyhow::bail!("watch error: {event}");
            }
            on_event(event).await?;
        }
    }
    Ok(())
}

async fn apply_node(
    state: &mut crate::server::AgentState,
    local: &str,
    node: &Value,
) -> Result<()> {
    let name = node
        .pointer("/metadata/name")
        .and_then(|v| v.as_str())
        .unwrap_or_default();
    if name.is_empty() || name == local {
        return Ok(());
    }
    let Some(cidr) = node_ipv4_cidr(node) else {
        return Ok(());
    };
    let Some(underlay) = node_internal_ip(node) else {
        return Ok(());
    };
    let cidr6 = if state.cfg.ipv6_enabled {
        node_ipv6_cidr(node).unwrap_or_default()
    } else {
        String::new()
    };
    crate::server::add_peer_locked(
        state,
        Peer {
            cidr,
            underlay,
            cidr6,
        },
    )?;
    Ok(())
}

pub fn node_ipv6_cidr(node: &Value) -> Option<String> {
    node.pointer("/spec/podCIDRs")
        .and_then(|v| v.as_array())
        .and_then(|cidrs| {
            cidrs.iter().find_map(|c| {
                c.as_str()
                    .filter(|s| s.contains(':'))
                    .map(|s| s.to_string())
            })
        })
}

pub fn node_ipv4_cidr(node: &Value) -> Option<String> {
    if let Some(cidr) = node.pointer("/spec/podCIDR").and_then(|v| v.as_str()) {
        if cidr.contains('.') {
            return Some(cidr.to_string());
        }
    }
    node.pointer("/spec/podCIDRs")
        .and_then(|v| v.as_array())
        .and_then(|cidrs| {
            cidrs.iter().find_map(|c| {
                c.as_str()
                    .filter(|s| s.contains('.'))
                    .map(|s| s.to_string())
            })
        })
}

pub fn node_internal_ip_str(node: &Value) -> Option<String> {
    node.pointer("/status/addresses")
        .and_then(|v| v.as_array())
        .and_then(|addrs| {
            addrs.iter().find_map(|addr| {
                let typ = addr.get("type").and_then(|v| v.as_str())?;
                let ip = addr.get("address").and_then(|v| v.as_str())?;
                if typ == "InternalIP" && ip.contains('.') {
                    Some(ip.to_string())
                } else {
                    None
                }
            })
        })
}

fn node_internal_ip(node: &Value) -> Option<Ipv4Addr> {
    node.pointer("/status/addresses")
        .and_then(|v| v.as_array())
        .and_then(|addrs| {
            addrs.iter().find_map(|addr| {
                let typ = addr.get("type").and_then(|v| v.as_str())?;
                let ip = addr.get("address").and_then(|v| v.as_str())?;
                if typ == "InternalIP" {
                    ip.parse().ok()
                } else {
                    None
                }
            })
        })
}

fn pods_from_list(value: &Value) -> Vec<LocalPod> {
    value
        .get("items")
        .and_then(|v| v.as_array())
        .map(|items| items.iter().filter_map(pod_from_value).collect())
        .unwrap_or_default()
}

fn pod_from_value(value: &Value) -> Option<LocalPod> {
    Some(LocalPod {
        namespace: value.pointer("/metadata/namespace")?.as_str()?.to_string(),
        name: value.pointer("/metadata/name")?.as_str()?.to_string(),
        uid: value
            .pointer("/metadata/uid")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_string(),
    })
}

pub fn live_pod_keys(pods: &[LocalPod]) -> (HashSet<(String, String)>, HashSet<String>) {
    let mut names = HashSet::new();
    let mut uids = HashSet::new();
    for pod in pods {
        names.insert((pod.namespace.clone(), pod.name.clone()));
        if !pod.uid.is_empty() {
            uids.insert(pod.uid.clone());
        }
    }
    (names, uids)
}

fn resource_version(value: &Value) -> String {
    value
        .pointer("/metadata/resourceVersion")
        .and_then(|v| v.as_str())
        .unwrap_or("0")
        .to_string()
}

fn event_type(event: &Value) -> &str {
    event.get("type").and_then(|v| v.as_str()).unwrap_or("")
}

fn read_token() -> Result<String> {
    Ok(std::fs::read_to_string(TOKEN_PATH)
        .context("read service account token")?
        .trim()
        .to_string())
}

fn urlencoding_lite(value: &str) -> String {
    value
        .replace('%', "%25")
        .replace('=', "%3D")
        .replace(' ', "%20")
}
