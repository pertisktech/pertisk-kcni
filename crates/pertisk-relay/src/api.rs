//! HTTP API for the UI and `pertiskctl flows --relay`, plus static UI assets.

use std::collections::BTreeMap;
use std::convert::Infallible;
use std::path::Path as FsPath;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use pertisk_common::flow::FlowStats;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio_stream::wrappers::BroadcastStream;
use tokio_stream::{Stream, StreamExt};
use tower_http::services::{ServeDir, ServeFile};
use tower_http::set_header::SetResponseHeaderLayer;

use crate::agents::{wall_ms, Agents};
use crate::auth::{cookie_value, Access, Auth, COOKIE};
use crate::graph::{self, GraphEdge, GraphNode, Scope};
use crate::inventory::{Inventory, SharedInventory};
use crate::kube::Kube;
use crate::store::{FlowFilter, Store};

const FLOWS_DEFAULT: usize = 500;
const FLOWS_MAX: usize = 5000;

pub struct App {
    pub store: Arc<Store>,
    pub inventory: SharedInventory,
    pub agents: Agents,
    pub auth: Auth,
    pub kube: Option<Kube>,
    /// Release namespace holding the chart's `pertisk-kcni-config` and
    /// `pertisk-kcni-helm` ConfigMaps.
    pub namespace: String,
}

const AGENT_CONFIG_MAP: &str = "pertisk-kcni-config";
const HELM_CONFIG_MAP: &str = "pertisk-kcni-helm";

type Shared = State<Arc<App>>;

pub fn router(app: Arc<App>, ui_dir: &FsPath) -> Router {
    let api = Router::new()
        .route("/api/v1/session", get(session))
        .route("/api/v1/login", post(login))
        .route("/api/v1/logout", post(logout))
        .route("/api/v1/flows", get(flows))
        .route("/api/v1/flows/stream", get(stream))
        .route("/api/v1/graph", get(graph_handler))
        .route("/api/v1/nodes", get(nodes))
        .route("/api/v1/services", get(services))
        .route("/api/v1/drops", get(drops))
        .route("/api/v1/policies", get(policies))
        .route("/api/v1/overview", get(overview))
        .route("/api/v1/traffic", get(traffic))
        .route("/api/v1/workloads/{namespace}/{name}", get(workload))
        .route("/api/v1/cluster", get(cluster))
        .route("/api/v1/config", get(config))
        .route("/api/{*rest}", get(not_found))
        .route("/healthz", get(|| async { "ok\n" }))
        .with_state(app);
    let index = ui_dir.join("index.html");
    let ui = ServeDir::new(ui_dir).fallback(ServeFile::new(index));
    api.fallback_service(ui)
        .layer(SetResponseHeaderLayer::if_not_present(
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static(
                "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; \
                 img-src 'self' data:; font-src 'self' data:; connect-src 'self'; \
                 frame-ancestors 'none'; base-uri 'self'; form-action 'self'",
            ),
        ))
        .layer(SetResponseHeaderLayer::if_not_present(
            header::X_CONTENT_TYPE_OPTIONS,
            HeaderValue::from_static("nosniff"),
        ))
        .layer(SetResponseHeaderLayer::if_not_present(
            header::X_FRAME_OPTIONS,
            HeaderValue::from_static("DENY"),
        ))
        .layer(SetResponseHeaderLayer::if_not_present(
            header::REFERRER_POLICY,
            HeaderValue::from_static("no-referrer"),
        ))
}

pub struct ApiError(StatusCode, String);

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(json!({"error": self.1}))).into_response()
    }
}

type ApiResult<T> = Result<Json<T>, ApiError>;

/// Browsers may split cookies into one `Cookie` field each over HTTP/2 and
/// HTTP/3, and a proxy can forward them unmerged, so search every field.
fn session_cookie(headers: &HeaderMap) -> Option<&str> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .find_map(|v| cookie_value(Some(v), COOKIE))
}

async fn caller(app: &App, headers: &HeaderMap) -> Result<Arc<Access>, ApiError> {
    let bearer = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(str::trim);
    app.auth
        .resolve(session_cookie(headers), bearer)
        .await
        .ok_or_else(|| ApiError(StatusCode::UNAUTHORIZED, "authentication required".into()))
}

fn inventory(app: &App) -> Arc<Inventory> {
    Arc::clone(&app.inventory.read().unwrap())
}

#[derive(Debug, Default, Deserialize)]
struct WindowQuery {
    namespace: Option<String>,
    window_s: Option<u64>,
    group: Option<String>,
}

impl WindowQuery {
    fn namespace(&self) -> Option<&str> {
        self.namespace
            .as_deref()
            .filter(|ns| !ns.is_empty() && *ns != "all")
    }

    fn window_ms(&self, store: &Store) -> u64 {
        self.window_s
            .map(|s| (s * 1000).clamp(60_000, store.window_ms))
            .unwrap_or(store.window_ms.min(300_000))
    }

    fn scope<'a>(&'a self, access: &'a Access, store: &Store) -> Scope<'a> {
        Scope {
            access,
            namespace: self.namespace(),
            now_ms: wall_ms(),
            window_ms: self.window_ms(store),
        }
    }
}

fn auth_mode(app: &App) -> &'static str {
    if app.auth.enabled {
        "password"
    } else {
        "none"
    }
}

async fn session(State(app): Shared, headers: HeaderMap) -> Json<Value> {
    let access = caller(&app, &headers).await.ok();
    Json(json!({
        "auth_mode": auth_mode(&app),
        "authenticated": access.is_some(),
        "user": access.and_then(|a| a.user.clone()),
    }))
}

#[derive(Deserialize)]
struct LoginBody {
    username: String,
    password: String,
}

async fn login(State(app): Shared, Json(body): Json<LoginBody>) -> Result<Response, ApiError> {
    if !app.auth.enabled {
        return Ok(Json(json!({"user": "anonymous"})).into_response());
    }
    let username = body.username.trim();
    if username.is_empty() || body.password.is_empty() {
        return Err(ApiError(
            StatusCode::BAD_REQUEST,
            "username and password are required".into(),
        ));
    }
    let (id, access) = app
        .auth
        .login(username, &body.password)
        .await
        .map_err(|err| ApiError(StatusCode::UNAUTHORIZED, format!("{err:#}")))?;
    let secure = if app.auth.secure_cookie {
        "; Secure"
    } else {
        ""
    };
    let cookie = format!("{COOKIE}={id}; Path=/; HttpOnly; SameSite=Strict; Max-Age=28800{secure}");
    let mut resp = Json(json!({"user": access.user})).into_response();
    resp.headers_mut().insert(
        header::SET_COOKIE,
        HeaderValue::from_str(&cookie).expect("cookie header"),
    );
    Ok(resp)
}

async fn logout(State(app): Shared, headers: HeaderMap) -> Response {
    if let Some(id) = session_cookie(&headers) {
        app.auth.logout(id);
    }
    let mut resp = StatusCode::NO_CONTENT.into_response();
    resp.headers_mut().insert(
        header::SET_COOKIE,
        HeaderValue::from_str(&format!(
            "{COOKIE}=; Path=/; HttpOnly; SameSite=Strict; Max-Age=0"
        ))
        .expect("cookie header"),
    );
    resp
}

#[derive(Serialize)]
struct FlowsResponse {
    flows: Vec<pertisk_common::flow::FlowRecord>,
    total: usize,
    lost: u64,
}

async fn flows(
    State(app): Shared,
    headers: HeaderMap,
    Query(filter): Query<FlowFilter>,
) -> ApiResult<FlowsResponse> {
    let access = caller(&app, &headers).await?;
    let limit = filter.limit.unwrap_or(FLOWS_DEFAULT).clamp(1, FLOWS_MAX);
    let (flows, total) = app.store.with(|inner| {
        let mut total = 0;
        let mut out = Vec::new();
        for f in inner.flows.iter().rev() {
            if filter.matches(f, &access) {
                total += 1;
                if out.len() < limit {
                    out.push(f.clone());
                }
            }
        }
        (out, total)
    });
    Ok(Json(FlowsResponse {
        flows,
        total,
        lost: app.store.lost.load(std::sync::atomic::Ordering::Relaxed) + agent_lost(&app),
    }))
}

async fn stream(
    State(app): Shared,
    headers: HeaderMap,
    Query(filter): Query<FlowFilter>,
) -> Result<Sse<impl Stream<Item = Result<Event, Infallible>>>, ApiError> {
    let access = caller(&app, &headers).await?;
    let rx = app.store.subscribe();
    let events = BroadcastStream::new(rx).filter_map(move |item| {
        let flow = item.ok()?;
        if !filter.matches(&flow, &access) {
            return None;
        }
        let data = serde_json::to_string(&*flow).ok()?;
        Some(Ok(Event::default().event("flow").data(data)))
    });
    Ok(Sse::new(events).keep_alive(
        KeepAlive::new()
            .interval(Duration::from_secs(15))
            .event(Event::default().event("ping").data("{}")),
    ))
}

async fn graph_handler(
    State(app): Shared,
    headers: HeaderMap,
    Query(q): Query<WindowQuery>,
) -> ApiResult<graph::Graph> {
    let access = caller(&app, &headers).await?;
    let inv = inventory(&app);
    let scope = q.scope(&access, &app.store);
    Ok(Json(
        app.store.with(|inner| graph::build(inner, &inv, &scope)),
    ))
}

#[derive(Serialize)]
struct AgentNode {
    name: String,
    ip: String,
    available: bool,
    ready: bool,
    last_seen_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    kernel: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pod_cidr: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pod_cidr_v6: Option<String>,
    endpoints: u64,
    endpoint_capacity: u64,
    ipam_allocated: u64,
    ipam_free: u64,
    peers: u64,
    drops: BTreeMap<String, u64>,
    flows: FlowStats,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

fn agent_nodes(app: &App) -> Vec<AgentNode> {
    let inv = inventory(app);
    let agents = app.agents.read().unwrap();
    let mut out: Vec<AgentNode> = inv
        .nodes
        .iter()
        .map(|node| {
            let agent = agents.get(&node.name);
            let status = agent.and_then(|a| a.status.clone()).unwrap_or_default();
            let has_status = agent.is_some_and(|a| a.status.is_some());
            AgentNode {
                name: node.name.clone(),
                ip: node
                    .ips
                    .first()
                    .map(|ip| ip.to_string())
                    .unwrap_or_default(),
                available: agent.is_some_and(|a| a.available),
                ready: node.ready && (!has_status || status.ready),
                last_seen_ms: agent.map(|a| a.last_seen_ms).unwrap_or(0),
                version: has_status.then(|| status.version.clone()),
                kernel: has_status.then(|| status.kernel.clone()),
                pod_cidr: has_status.then(|| status.pod_cidr.clone()),
                pod_cidr_v6: status.pod_cidr_v6.clone(),
                endpoints: status.endpoints,
                endpoint_capacity: status.endpoint_capacity,
                ipam_allocated: status.ipam_allocated,
                ipam_free: status.ipam_free,
                peers: status.peers,
                drops: status.drops.clone(),
                flows: status.flows.clone(),
                error: match agent {
                    None => Some("no agent discovered on this node".into()),
                    Some(a) => a.error.clone(),
                },
            }
        })
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

fn agent_lost(app: &App) -> u64 {
    app.agents.read().unwrap().values().map(|a| a.lost).sum()
}

async fn nodes(State(app): Shared, headers: HeaderMap) -> ApiResult<Value> {
    caller(&app, &headers).await?;
    Ok(Json(json!({"nodes": agent_nodes(&app)})))
}

async fn services(
    State(app): Shared,
    headers: HeaderMap,
    Query(q): Query<WindowQuery>,
) -> ApiResult<Value> {
    let access = caller(&app, &headers).await?;
    let inv = inventory(&app);
    let list: Vec<_> = inv
        .services
        .iter()
        .filter(|s| {
            access.sees(Some(&s.namespace)) && q.namespace().is_none_or(|ns| ns == s.namespace)
        })
        .collect();
    Ok(Json(json!({"services": list})))
}

async fn drops(
    State(app): Shared,
    headers: HeaderMap,
    Query(q): Query<WindowQuery>,
) -> ApiResult<graph::Drops> {
    let access = caller(&app, &headers).await?;
    let scope = q.scope(&access, &app.store);
    Ok(Json(app.store.with(|inner| graph::drops(inner, &scope))))
}

async fn policies(
    State(app): Shared,
    headers: HeaderMap,
    Query(q): Query<WindowQuery>,
) -> ApiResult<Value> {
    let access = caller(&app, &headers).await?;
    let inv = inventory(&app);
    let list: Vec<_> = inv
        .policies
        .iter()
        .filter(|p| match &p.namespace {
            Some(ns) => access.sees(Some(ns)) && q.namespace().is_none_or(|f| f == ns),
            None => access.all,
        })
        .collect();
    Ok(Json(json!({"policies": list})))
}

#[derive(Serialize)]
struct TopTalker {
    source: String,
    target: String,
    source_id: String,
    target_id: String,
    bytes: u64,
    flows: u64,
}

async fn overview(
    State(app): Shared,
    headers: HeaderMap,
    Query(q): Query<WindowQuery>,
) -> ApiResult<Value> {
    let access = caller(&app, &headers).await?;
    let inv = inventory(&app);
    let scope = q.scope(&access, &app.store);
    let recent = Scope {
        access: &access,
        namespace: scope.namespace,
        now_ms: scope.now_ms,
        window_ms: 60_000,
    };
    let (g, series, last_min) = app.store.with(|inner| {
        let last = graph::build(inner, &inv, &recent);
        (
            graph::build(inner, &inv, &scope),
            graph::series(inner, &scope),
            last,
        )
    });
    let label = |id: &str| -> String {
        g.nodes
            .iter()
            .find(|n| n.id == id)
            .map(|n| match &n.namespace {
                Some(ns) if n.kind != "service" => format!("{ns}/{}", n.label),
                Some(ns) => format!("svc {ns}/{}", n.label),
                None => n.label.clone(),
            })
            .unwrap_or_else(|| id.to_string())
    };
    let mut edges: Vec<&GraphEdge> = g.edges.iter().collect();
    edges.sort_by_key(|e| std::cmp::Reverse(e.bytes));
    let top: Vec<TopTalker> = edges
        .iter()
        .take(10)
        .map(|e| TopTalker {
            source: label(&e.source),
            target: label(&e.target),
            source_id: e.source.clone(),
            target_id: e.target.clone(),
            bytes: e.bytes,
            flows: e.flows,
        })
        .collect();
    let agents = agent_nodes(&app);
    let namespaces: Vec<&String> = inv
        .namespaces
        .iter()
        .filter(|ns| access.sees(Some(ns)))
        .collect();
    let flows_last_min: u64 = last_min.edges.iter().map(|e| e.flows).sum();
    let drops_last_min: u64 = last_min.edges.iter().map(|e| e.drops).sum();
    Ok(Json(json!({
        "nodes_total": inv.nodes.len(),
        "nodes_ready": inv.nodes.iter().filter(|n| n.ready).count(),
        "agents_available": agents.iter().filter(|a| a.available).count(),
        "endpoints": agents.iter().map(|a| a.endpoints).sum::<u64>(),
        "ipam_allocated": agents.iter().map(|a| a.ipam_allocated).sum::<u64>(),
        "ipam_free": agents.iter().map(|a| a.ipam_free).sum::<u64>(),
        "peers": agents.iter().map(|a| a.peers).max().unwrap_or(0),
        "services": inv.services.iter().filter(|s| access.sees(Some(&s.namespace))).count(),
        "namespaces": namespaces,
        "flows_per_s": flows_last_min as f64 / 60.0,
        "drops_per_min": drops_last_min,
        "lost_events": app.store.lost.load(std::sync::atomic::Ordering::Relaxed) + agent_lost(&app),
        "series": series,
        "top_talkers": top,
    })))
}

async fn traffic(
    State(app): Shared,
    headers: HeaderMap,
    Query(q): Query<WindowQuery>,
) -> ApiResult<graph::Traffic> {
    let access = caller(&app, &headers).await?;
    let by_workload = q.group.as_deref() == Some("workload");
    let scope = q.scope(&access, &app.store);
    let inv = inventory(&app);
    Ok(Json(app.store.with(|inner| {
        graph::traffic(inner, &inv, &scope, by_workload)
    })))
}

#[derive(Serialize)]
struct Peer {
    peer: GraphNode,
    edge: GraphEdge,
}

async fn workload(
    State(app): Shared,
    headers: HeaderMap,
    Path((namespace, name)): Path<(String, String)>,
    Query(q): Query<WindowQuery>,
) -> Result<Json<Value>, ApiError> {
    let access = caller(&app, &headers).await?;
    if !access.sees(Some(&namespace)) {
        return Err(ApiError(
            StatusCode::FORBIDDEN,
            format!("no access to namespace {namespace}"),
        ));
    }
    let inv = inventory(&app);
    let window = WindowQuery {
        namespace: Some(namespace.clone()),
        window_s: q.window_s,
        group: None,
    };
    let scope = window.scope(&access, &app.store);
    let g = app.store.with(|inner| graph::build(inner, &inv, &scope));
    let id = format!("wl:{namespace}/{name}");
    let pods: Vec<Value> = inv
        .pods
        .iter()
        .filter(|p| p.namespace == namespace && p.workload == name)
        .map(|p| {
            json!({
                "name": p.name,
                "ip": p.ips.first().map(|ip| ip.to_string()).unwrap_or_default(),
                "node": (!p.node.is_empty()).then_some(&p.node),
                "phase": (!p.phase.is_empty()).then_some(&p.phase),
            })
        })
        .collect();
    let node = g.nodes.iter().find(|n| n.id == id).cloned();
    let Some(node) = node.or_else(|| {
        let pod = inv
            .pods
            .iter()
            .find(|p| p.namespace == namespace && p.workload == name)?;
        Some(GraphNode {
            id: id.clone(),
            kind: "workload".into(),
            namespace: Some(namespace.clone()),
            name: name.clone(),
            label: name.clone(),
            workload_kind: Some(pod.workload_kind.clone()),
            health: "idle".into(),
            ..Default::default()
        })
    }) else {
        return Err(ApiError(
            StatusCode::NOT_FOUND,
            format!("workload {namespace}/{name} not found"),
        ));
    };
    let find = |peer: &str| g.nodes.iter().find(|n| n.id == peer).cloned();
    let mut inbound = Vec::new();
    let mut outbound = Vec::new();
    for edge in &g.edges {
        if edge.target == id {
            if let Some(peer) = find(&edge.source) {
                inbound.push(Peer {
                    peer,
                    edge: edge.clone(),
                });
            }
        } else if edge.source == id {
            if let Some(peer) = find(&edge.target) {
                outbound.push(Peer {
                    peer,
                    edge: edge.clone(),
                });
            }
        }
    }
    Ok(Json(json!({
        "workload": node,
        "pods": pods,
        "inbound": inbound,
        "outbound": outbound,
    })))
}

async fn cluster(State(app): Shared, headers: HeaderMap) -> ApiResult<Value> {
    caller(&app, &headers).await?;
    let inv = inventory(&app);
    let mut versions: BTreeMap<String, u64> = BTreeMap::new();
    for agent in app.agents.read().unwrap().values() {
        if let Some(status) = &agent.status {
            *versions.entry(status.version.clone()).or_default() += 1;
        }
    }
    Ok(Json(json!({
        "kcni_cluster": inv.cluster,
        "relay_version": env!("CARGO_PKG_VERSION"),
        "agent_versions": versions,
        "auth_mode": auth_mode(&app),
    })))
}

/// `{ "data": {...} }` for a present ConfigMap, `{ "data": null }` when it is
/// absent, `{ "error": "..." }` when it cannot be read (for example RBAC).
async fn config_map(kube: Option<&Kube>, namespace: &str, name: &str) -> Value {
    let Some(kube) = kube else {
        return json!({ "error": "no Kubernetes client" });
    };
    let path = format!("/api/v1/namespaces/{namespace}/configmaps/{name}");
    match kube.get_optional(&path).await {
        Ok(cm) => json!({ "data": cm.and_then(|cm| cm.get("data").cloned()) }),
        Err(err) => json!({ "error": format!("{err:#}") }),
    }
}

async fn config(State(app): Shared, headers: HeaderMap) -> ApiResult<Value> {
    caller(&app, &headers).await?;
    let kube = app.kube.as_ref();
    let (helm, agent) = tokio::join!(
        config_map(kube, &app.namespace, HELM_CONFIG_MAP),
        config_map(kube, &app.namespace, AGENT_CONFIG_MAP),
    );
    Ok(Json(json!({
        "namespace": app.namespace,
        "helm": helm,
        "agent_config": agent,
    })))
}

async fn not_found() -> ApiError {
    ApiError(StatusCode::NOT_FOUND, "not found".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cookies(values: &[&str]) -> HeaderMap {
        let mut headers = HeaderMap::new();
        for v in values {
            headers.append(header::COOKIE, HeaderValue::from_str(v).unwrap());
        }
        headers
    }

    #[test]
    fn session_cookie_searches_every_cookie_field() {
        let id = Some("abc");
        assert_eq!(session_cookie(&cookies(&["pertisk_session=abc"])), id);
        assert_eq!(session_cookie(&cookies(&["cf=1; pertisk_session=abc"])), id);
        assert_eq!(
            session_cookie(&cookies(&["cf=1", "pertisk_session=abc"])),
            id
        );
        assert_eq!(
            session_cookie(&cookies(&["pertisk_session=abc", "cf=1"])),
            id
        );
        assert_eq!(session_cookie(&cookies(&["cf=1", "other=2"])), None);
        assert_eq!(session_cookie(&HeaderMap::new()), None);
    }
}
