# Flow observability and admin UI

**Status:** proposed post-release feature. Implementation is [phase-16-flow-ui.md](./phase-16-flow-ui.md).  
**Depends on:** Phase 9 (drop ring, metrics, `pertiskctl`), Phase 12 (`KcniNode`), Phase 13 (IPv6 maps), Phase 14 (Service/VIP state).

Goal: answer "who talks to whom, what was dropped, and why" from a browser, the way Hubble UI does for Cilium, and show namespace/workload health the way Kiali does for Istio. Everything is derived from L3/L4 eBPF data. No sidecars, no L7 proxy.

## What exists today

| Area | Current state | Gap for a flow UI |
| --- | --- | --- |
| eBPF events | `EVENTS` ring (256 KiB) carries `DropEvent` (IPv4 5-tuple + reason) from `emit_drop` | Drops only; no forwarded flows; no IPv6; no direction, ifindex, Service, or policy id |
| Agent buffer | `Hub.drops` keeps the last 128 drops, 50 events/s | Too small for history; no filtering; no identity |
| Identity | Agent lists all Pods and Services for policy and Service sync | Not indexed by IP for lookup; no workload owner (Deployment/StatefulSet) |
| API | Unix-socket JSON RPC (`status`, `endpoints`, `maps`, `policy`, `drops`) | Root-only, node-local; no streaming; nothing cluster-wide |
| Metrics | `pertisk_drops_total`, policy allow/deny, endpoints, IPAM, peers | No per-workload or per-edge traffic metrics |
| Conntrack | `CT_FWD`/`CT_REV` for Services, `POLICY_CT` for selected Pods, `MASQ_*` for egress | Plain Pod-to-Pod traffic has no flow table, so "new flow" cannot be detected |

## Reference products

| Capability | Hubble (Cilium) | Kiali (Istio) | pertisk-kcni v1 |
| --- | --- | --- | --- |
| Data source | eBPF perf ring per node + Hubble relay | Prometheus metrics from Envoy sidecars | eBPF ring + per-node flow table, then relay |
| Flow log | Yes, L3/L4 and L7 via Envoy | No raw flows | Yes, L3/L4 |
| Service graph | Namespace map of workloads and edges | Rich graph with health, rates, errors | Namespace and workload graph with rates, drops, verdicts |
| Health | Drop counts | HTTP error rate, latency | Drop ratio, policy denies, TCP RST ratio, backend count |
| L7 (HTTP/DNS) | Yes | Yes | Out of scope; DNS is a later option |
| Config view | Policies via CLI | Istio config validation | Pods, Services, VIPs, Leases, policies, node/agent status |

Kiali itself needs Istio metric names (`istio_requests_total`). Emitting Istio-compatible metrics is a later compatibility track, not v1.

## Architecture

```
 eBPF TC programs ──(FLOWS ring + FLOW_STATS LRU)──► pertisk-agent (per node)
                                                     │  enrich: IP → Pod/workload/Service/node/world
                                                     │  ring buffer of recent flows (bounded)
                                                     │  /metrics edge counters (bounded labels)
                                                     ▼
                                       agent flow API (TCP, mTLS, streaming)
                                                     │
                                pertisk-relay (Deployment) ──── fan-in from all KcniNodes
                                                     │  merge, filter, aggregate service graph
                                                     ▼
                                  REST + SSE API  ◄──── pertisk-ui (SPA, served by relay)
                                                     ▲
                                  pertiskctl flows --relay / --node
```

### 1. Datapath

- New `FlowEvent` ABI for IPv4 and IPv6: family, src/dst address (16 bytes), ports, proto, TCP flags, verdict, drop reason, direction (from-pod, to-pod, uplink, overlay), ifindex, Service id after DNAT, policy match id, timestamp from `bpf_ktime_get_ns`.
- Verdicts: `FORWARDED`, `DROPPED`, `POLICY_DENIED`, `SERVICE_XLATE`, `MASQUERADED`, `TRACE` (sampled).
- Emit an event on:
  - every drop (replaces `DropEvent`; keep the old reader until the ABI bump lands);
  - the first packet of a flow, detected by a miss in a new `FLOW_TRACK` LRU map;
  - TCP FIN/RST, so the UI can show closed and reset flows.
- `FLOW_STATS` per-CPU LRU keyed by 5-tuple: packets, bytes, first/last seen, last verdict. The agent drains it every N seconds into edge counters. This gives rates without one event per packet.
- Off by default behind `flows.enabled`. With it off, the datapath adds no map lookups to the forwarding path.
- New maps and the event layout bump `MAP_ABI_VERSION` (12). Layout tests go in `pertisk-common/src/abi.rs`.

### 2. Agent

- `FlowHub` replaces the drops-only `Hub.drops`: bounded ring (default 8192 flows), per-second rate limit, counters for lost and sampled-out events.
- Identity cache keyed by IP: Pod (namespace, name, labels, node), workload owner via `ownerReferences` (ReplicaSet → Deployment), Service ClusterIP/VIP, node InternalIP, LoadBalancer VIP, otherwise `world` or a named CIDR. Fed from the Pod/Service lists the agent already reads; refreshed on watch events.
- Flow API on a TCP port (default 9965):
  - `GetFlows(filter, since, follow)` streaming;
  - `GetEdges(window)` for graph aggregates;
  - `GetNodeStatus` for agent, maps, peers, readiness.
- The transport is mTLS with a cluster CA Secret, or ServiceAccount token review as a simpler first step. The root-only Unix socket stays for `pertiskctl` on the node.
- Prometheus:
  - `pertisk_flows_total{verdict,direction}`;
  - `pertisk_flow_edges_total{src_namespace,src_workload,dst_namespace,dst_workload,verdict}`, capped to the top K edges per node to bound cardinality;
  - `pertisk_flow_events_lost_total`.

### 3. Relay (`pertisk-relay`)

- New crate and Deployment (1–2 replicas). Discovers agents from `KcniNode` status (node IP + flow port).
- Fans in streams, merges by timestamp, applies filters server-side, keeps a short cluster-wide window (default 15 minutes) in memory.
- Builds the service graph: nodes are workloads, Services, `world`, and node hosts; edges carry flows/s, bytes/s, drop ratio, policy denies, and TCP RST ratio.
- Serves REST + Server-Sent Events for the UI and `pertiskctl flows --relay`.
- Uses Kubernetes RBAC for authorization. A user sees flows only for namespaces where they can `get pods` (SubjectAccessReview).

### 4. UI (`pertisk-ui`)

Static SPA built at image build time and served by the relay. No database.

**Template:** [`designs/spanline`](../../designs/spanline). It is a React 19 + TanStack Router/Start + Tailwind CSS 4 admin template with shadcn-style primitives (`button`, `dialog`, `sheet`), lucide icons, recharts, light/dark theme, and Vitest. Its "Requests & traces" table + `TraceDrawer` is the same pattern as a flow log with a flow detail drawer.

Adoption rules:

- Copy the template into `ui/` in this repo. Rename the product in `src/config/site.ts` (name `pertisk-kcni`, tagline, no demo user) and replace the logo and `public/` icons.
- Build a static SPA. Turn off SSR/Nitro (`tanstackStart` SPA mode, drop the `nitro()` plugin and `src/server.ts`) so the output is plain assets the Rust relay serves. No Node.js in the runtime image keeps the Wolfi image small and Trivy-clean.
- Replace the sample data in `src/lib/ops-*.ts` with a typed relay client (`src/lib/api.ts`) and SSE subscriptions. The template's sample data never leaves the browser, so nothing external is called today.
- Drop pages with no CNI meaning: landing, signup, forgot/reset password, billing, API keys, team. Keep `auth.tsx` styling for the token or OIDC sign-in screen.
- Keep the template's typecheck, ESLint/Prettier, and Vitest scripts and run them in CI.

Page mapping:

| Template page | pertisk-kcni view | Content |
| --- | --- | --- |
| Overview (`/`) | Overview | Nodes, agent readiness, kernel, map usage, IPAM free, overlay peers; flows/s and drops/min area charts |
| — (new) | Service map (`/map`) | Namespace graph of workloads, Services, world; edges colored by verdict; click an edge for its flows. Cytoscape.js + ELK layout, styled with the template tokens |
| Requests & traces (`/requests`) | Flows (`/flows`) | Live and recent flow table with the existing filter bar, CSV export, and drawer showing the full flow, identity, Service xlate, and policy verdict |
| Usage analytics (`/usage`) | Traffic (`/traffic`) | Bytes and flows per namespace/workload over time; top talkers |
| Model health (`/models`) | Nodes (`/nodes`) | Per-node agent health, eBPF readiness, map fill, peers, lost events |
| Model routing (`/routing`) | Services (`/services`) | ClusterIP, NodePort, LoadBalancer VIPs, backends, L2 lease holder, pool |
| Alerts & guardrails (`/alerts`) | Drops & policy (`/drops`) | Drops grouped by reason and policy, the selecting `NetworkPolicy` / `KcniNetworkPolicy`, compiled allow rules for a Pod |
| Workspace settings (`/settings`) | Cluster (`/cluster`) | Read-only `KcniCluster` spec/status, Helm values summary, versions |
| — (new) | Workload detail (`/workloads/$ns/$name`) | Kiali-style health: inbound/outbound rates, drop ratio, top peers |

Nav groups become **Monitor** (Overview, Service map, Flows, Traffic), **Network** (Services, Drops & policy, Nodes), and **Cluster** (Cluster). The relay embeds the built `ui/` assets, so one image ships relay and UI.

### Call path tracking

The UI must follow a call end to end: external client → LoadBalancer VIP → ingress → Service → Pod → other Pods/Services → external. Each hop is a separate TCP connection, so the path is joined at two levels.

**Connection level (always, L3/L4 only).** Every flow event records the observation point and both sides of any NAT:

| Hop | Hook | Recorded |
| --- | --- | --- |
| Client → VIP / NodePort | `from_uplink` → `service_nat_uplink` | client IP:port, VIP or NodePort, Service, chosen backend, local or SNAT, L2 lease holder |
| Ingress (hostNetwork) → Service | host egress to ClusterIP, `service_nat` | ingress workload (identified by node IP + listening port), ClusterIP, backend Pod |
| Pod → Service | `from_container` → `service_nat` | source Pod, ClusterIP:port, Service, backend Pod after DNAT |
| Pod → Pod (cross-node) | `from_container` + `from_overlay` | both nodes report the flow; the relay merges by 5-tuple and keeps one edge |
| Pod → external | `to_uplink` → `maybe_masquerade` | source Pod, pre-NAT and post-NAT source, external IP, optional DNS name |
| Pod → host / API server | `from_container` to node IP | source Pod, node or `kube-apiserver` identity |

- `FlowEvent` carries `orig_dst` and `xlate_dst` so Service hops show both the frontend and the backend.
- hostNetwork Pods are identified by node IP plus the Pod's `containerPort`/`hostPort`, so the ingress shows as its workload, not as the node.
- External names come from DNS answers: the agent reads sampled UDP/53 responses from CoreDNS and keeps an IP → FQDN map with the record TTL (opt-in, `flows.dns`).
- The relay builds the path graph from these edges. Inside one process (the ingress, or an app calling another Service), connection-level data shows a likely next hop by time and route config, not a guaranteed one.

**Request level (when an ID exists).** An exact per-request chain needs an ID carried in HTTP headers:

- **Ingress generates it.** pertisk-proxy sets `X-Request-ID` (UUIDv4) and a W3C `traceparent` when the client sent none, forwards both upstream, returns `X-Request-ID` in the response, and writes it with the client IP, route, and upstream `ip:port` to the access log. The relay joins access-log records to flows by upstream `ip:port` + time.
- **The CNI does not inject headers.** TC eBPF works on packets, and adding bytes to a TCP stream breaks sequence numbers and cannot work for TLS.
- **The CNI reads headers when visible.** For plaintext HTTP/1.x the datapath reads `x-request-id` and `traceparent` from the first request segment of a flow and attaches them to the flow event (opt-in, `flows.httpHeaders`, bounded to the first 512 bytes). HTTP/2 (HPACK) and TLS stay opaque.
- **Pods propagate it.** Pod → Service and Pod → Pod hops carry the same ID only if the application forwards incoming headers on outgoing calls (OpenTelemetry SDKs do this by default). Document this as the supported path.
- **Optional L7 mode, later.** Services annotated `kcni.pertisk.tech/l7: http` are redirected to a node-local pertisk-proxy in transparent mode, which generates the ID when missing, forwards it, and logs each hop with the chosen Pod. Plaintext HTTP/gRPC (h2c) only. This is a Cilium+Envoy-sized feature and stays out of v1.

**Worked example:** `a.com → ingress a → service a → pod a → pod b → db a`

| # | Hop | Seen by | Connection-level record | Request ID |
| --- | --- | --- | --- | --- |
| 1 | client → `a.com` VIP | `from_uplink` on the L2 lease holder | client IP:port → VIP:443, Service `ingress-a`, backend = ingress Pod, local or SNAT | ingress creates `X-Request-ID=R` if missing |
| 2 | VIP → ingress a | ingress access log | route `a.com/`, upstream `service-a` ClusterIP:port | logged with `R` |
| 3 | ingress a → service a → pod a | host egress `service_nat` (hostNetwork ingress) or `from_container` | ingress workload → ClusterIP `service-a` → `xlate_dst` pod a | `R` read from HTTP/1.x first segment, or joined from the access log by upstream `ip:port` + time |
| 4 | pod a → pod b | `from_container` on pod a's node, `from_overlay` on pod b's node | workload a → workload b (or via `service-b` with `orig_dst`/`xlate_dst`); one merged edge | `R` only if pod a forwards the header (OpenTelemetry or manual) |
| 5 | pod b → db a | `from_container`, plus `to_uplink` + masquerade if the DB is outside | workload b → `db-a` Service/Pod, or → external IP/FQDN (`flows.dns`) with pre/post-NAT source | none: database protocols carry no HTTP header; the hop is joined at connection level |

The Trace view for `R` lists hops 1–4 exactly. Hop 5 appears as the connection pod b opened while handling `R`, matched by pod b's identity and time window, and is marked "inferred". The service map shows the same chain as `world → ingress-a → service-a → workload-a → workload-b → db-a` with rates, drops, and policy verdicts on each edge.

UI: the Flows drawer shows the connection chain for a flow; when a request ID is present, a **Trace** view lists every hop with that ID (ingress access log, Service xlate, backend Pod, downstream calls, external egress).

### 5. Helm

```yaml
flows:
  enabled: false
  dns: false          # map external IPs to FQDNs from CoreDNS answers
  httpHeaders: false  # read x-request-id / traceparent from plaintext HTTP/1.x
  ringSize: 8192
  eventsPerSecond: 1000
  apiPort: 9965
relay:
  enabled: false
  replicas: 1
ui:
  enabled: false
  ingress:
    enabled: false
    host: ""
  auth: oidc-proxy   # oidc-proxy | token | none (lab only)
```

## Security

- Flow metadata exposes who talks to whom. The relay enforces per-namespace RBAC, the agent flow port accepts only the relay (mTLS or NetworkPolicy plus a token), and the UI is never exposed without auth except with `ui.auth: none` in a lab.
- No packet payloads are captured. L7 visibility stays out of scope.
- New RBAC: the relay needs `get/list/watch` on Pods, Services, `KcniNode`, NetworkPolicies, and `create` on SubjectAccessReviews.

## Performance budget

- `flows.enabled=false`: zero additional per-packet work.
- `flows.enabled=true`: one LRU lookup and one per-CPU counter update per packet, plus one ring write per new flow, drop, or FIN/RST. Target under 5% throughput loss on the existing `iperf3` lab, and no packet-path regression for established flows.
- The ring is lossy by design. Lost-event counters are exported and shown in the UI.

## Decisions

1. UI base is the `spanline` template (React 19, TanStack, Tailwind 4), built as a static SPA and served by the relay. **Still open:** confirm the template license allows shipping it inside the published image and chart; its documentation lists only font and icon licenses.
2. Agent↔relay transport: HTTP/1.1 + JSON with keep-alive. The relay polls `/v1/flows` (by sequence number), `/v1/edges`, and `/v1/status` on each agent. This keeps the agent dependency-free and matches the existing JSON RPC style; gRPC streaming can replace polling later without changing the relay API.
3. Auth for v1: Kubernetes token login in the relay. The token is checked with TokenReview, exchanged for an HttpOnly `SameSite=Strict` session cookie, and namespace visibility comes from SubjectAccessReview `list pods`. Agents accept only the relay ServiceAccount through TokenReview. OIDC can sit in front through oauth2-proxy on the Ingress.
4. Istio-compatible metric names for Kiali are out of scope for v1.
5. Identity enrichment (Pod, workload, Service, node, world) happens in the relay from its own inventory, so flow records from agents stay small and identities are consistent across nodes.
6. No `MAP_ABI_VERSION` bump: the flow maps are new pins and no existing map value changed.

## Non-goals for v1

- L7 HTTP/gRPC/Kafka parsing beyond reading request-ID headers, latency percentiles, or a tracing backend.
- Injecting headers from the CNI; the transparent L7 proxy mode is a later phase.
- Long-term flow storage. Export to Loki/OpenSearch/OTLP is a later option.
- Editing policies from the UI. The UI is read-only.
