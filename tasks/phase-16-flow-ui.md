# Phase 16 — Flow observability and admin UI

Operators see live and recent L3/L4 flows, a namespace service map, drop reasons, and Service/VIP state in a browser, like Hubble UI and Kiali, without sidecars.

**Depends on:** Phase 9 (drop ring, metrics, CLI), Phase 12 (`KcniNode`), Phase 13 (IPv6 maps), Phase 14 (VIP/Lease state), Phase 15 (image and chart publish).  
**Design:** [flow-ui-design.md](./flow-ui-design.md)  
**Exit:** with `flows.enabled`, `relay.enabled`, and `ui.enabled`, the UI shows a correct service map for a two-node kind lab, a denied flow appears with its policy and reason, and throughput loss stays within budget.

## 0. Decisions

- [x] UI base: `designs/spanline` template (React 19, TanStack, Tailwind 4) plus Cytoscape.js for the service map
- [ ] Confirm the `spanline` license allows redistribution in the published image and chart
- [ ] Choose the agent↔relay transport: gRPC/protobuf or HTTP/2 + newline JSON
- [ ] Choose v1 auth: oauth2-proxy (OIDC) or Kubernetes token login
- [ ] Decide whether Istio-compatible metrics for Kiali are in scope
- [ ] Record the decisions in `flow-ui-design.md`

## 1. Datapath flow events

- [ ] Define `FlowEvent` (v4/v6 addresses, ports, proto, TCP flags, verdict, reason, direction, ifindex, Service id, policy id, timestamp) with `#[repr(C)]` and layout tests
- [ ] Add `FLOW_TRACK` LRU map for first-packet detection
- [ ] Add `FLOW_STATS` per-CPU LRU (packets, bytes, first/last seen, verdict)
- [ ] Emit on drop, first packet, and TCP FIN/RST from host-veth, overlay, and uplink programs
- [ ] Emit IPv6 events from `ipv6.rs` paths
- [ ] Record the Service id after DNAT and the policy id on deny
- [ ] Gate every flow lookup behind a `NODECFG` flag so `flows.enabled=false` adds no per-packet work
- [ ] Bump `MAP_ABI_VERSION` to 12 and keep producer/consumer constants in `pertisk-common/src/constants.rs`
- [ ] Keep `pertiskctl drops` working on top of the new events

## 2. Agent flow pipeline

- [ ] Replace `Hub.drops` with a bounded `FlowHub` ring (default 8192) and per-second rate limit
- [ ] Count lost and sampled-out events
- [ ] Build an IP → identity index: Pod, workload owner, Service ClusterIP/VIP, node, LoadBalancer VIP, `world`
- [ ] Refresh identity from the existing Pod and Service lists and watch events
- [ ] Drain `FLOW_STATS` periodically into per-edge counters and expire idle entries
- [ ] Add `pertiskctl flows` with filters (namespace, pod, verdict, port, follow)
- [ ] Add Prometheus `pertisk_flows_total`, bounded `pertisk_flow_edges_total`, `pertisk_flow_events_lost_total`

## 3. Agent flow API

- [ ] Serve `GetFlows` (filter, since, follow), `GetEdges`, `GetNodeStatus` on `flows.apiPort` (default 9965)
- [ ] Authenticate the relay (mTLS from a cluster CA Secret, or ServiceAccount token review)
- [ ] Publish the flow API address in `KcniNode.status`
- [ ] Keep the root-only Unix socket for node-local `pertiskctl`

## 4. Relay

- [ ] New crate `crates/pertisk-relay` and container entrypoint
- [ ] Discover agents from `KcniNode`; reconnect with backoff; mark nodes unavailable
- [ ] Merge streams by timestamp; apply filters server-side
- [ ] Keep a bounded cluster-wide window (default 15 minutes)
- [ ] Aggregate the service graph: workload/Service/world/node vertices; edges with rates, drop ratio, policy denies, TCP RST ratio
- [ ] REST + SSE API for flows, graph, nodes, Services, policies
- [ ] Per-namespace authorization via SubjectAccessReview
- [ ] `pertiskctl flows --relay <url>`

## 5. UI

- [ ] Copy `designs/spanline` into `ui/`; rebrand `src/config/site.ts`, logo, and `public/` icons
- [ ] Switch to a static SPA build: TanStack Start SPA mode, remove `nitro()` and `src/server.ts`
- [ ] Remove landing, signup, password-reset, billing, keys, and team routes; keep `auth.tsx` styling for sign-in
- [ ] Replace `src/lib/ops-*.ts` sample data with a typed relay client and SSE subscriptions
- [ ] Rework the nav into Monitor / Network / Cluster groups
- [ ] Overview (from template Overview): nodes, readiness, map usage, IPAM, peers, flows/s and drops/min charts
- [ ] Service map (new, Cytoscape.js + ELK) per namespace with verdict-colored edges and an edge flow drill-down
- [ ] Flows (from Requests & traces): live follow, filter bar, CSV export, flow detail drawer
- [ ] Traffic (from Usage analytics): bytes and flows per namespace/workload, top talkers
- [ ] Nodes (from Model health): agent health, eBPF readiness, map fill, lost events
- [ ] Services (from Model routing): ClusterIP, NodePort, LoadBalancer VIPs, backends, L2 lease holder, pool
- [ ] Drops & policy (from Alerts & guardrails): drops by reason and policy, compiled allow rules for a Pod
- [ ] Cluster (from Workspace settings): read-only `KcniCluster` spec/status and versions
- [ ] Workload detail (new) with Kiali-style health (rates, drop ratio, top peers)
- [ ] Read-only; no policy editing
- [ ] Embed the built assets in the relay image; CI runs `npm ci`, typecheck, lint, and Vitest

## 5a. Call path and request IDs

- [ ] `FlowEvent` carries `orig_dst` and `xlate_dst` for every Service hop (ClusterIP, NodePort, LoadBalancer VIP)
- [ ] Identify hostNetwork Pods (ingress) by node IP + container/host port
- [ ] Relay merges the same flow reported by source and destination nodes into one edge
- [ ] Opt-in `flows.dns`: IP → FQDN from sampled CoreDNS answers, expired by TTL
- [ ] Opt-in `flows.httpHeaders`: read `x-request-id` and `traceparent` from the first plaintext HTTP/1.x request segment
- [ ] pertisk-proxy: generate `X-Request-ID` (UUIDv4) and `traceparent` when missing, forward upstream, return `X-Request-ID`, log it with client IP, route, and upstream `ip:port`
- [ ] Relay ingests pertisk-proxy access logs and joins them to flows by upstream `ip:port` + time
- [ ] UI Flows drawer shows the connection chain; Trace view lists all hops for one request ID
- [ ] Docs: apps must forward `X-Request-ID`/`traceparent` (or use OpenTelemetry) for Pod → Service hops to share the ID
- [ ] Later phase: transparent L7 mode (`kcni.pertisk.tech/l7: http`) through a node-local pertisk-proxy

## 6. Helm and release

- [ ] Values `flows.*`, `relay.*`, `ui.*` with everything off by default
- [ ] Relay Deployment, Service, ServiceAccount, RBAC (Pods, Services, `KcniNode`, policies, SubjectAccessReviews)
- [ ] Optional UI Ingress and auth integration
- [ ] NetworkPolicy so only the relay reaches the agent flow port
- [ ] Grafana dashboard JSON for the flow metrics
- [ ] `make helm-lint` covers flows/relay/UI on and off
- [ ] Multi-arch image includes relay and UI assets; Trivy stays clean

## 7. Tests

- [ ] ABI layout tests for `FlowEvent` and `FLOW_STATS` values
- [ ] Unit tests: identity index, edge aggregation, filters, RBAC filtering, ring bounds
- [ ] Kind lab `make lab-kind-flows`: allowed Pod→Service flow appears with workload names
- [ ] Kind lab: a NetworkPolicy deny shows `POLICY_DENIED` with the policy name
- [ ] Kind lab: IPv6 flows appear in the dual-stack lab
- [ ] Kind lab: LoadBalancer VIP traffic shows `SERVICE_XLATE` and the L2 lease holder
- [ ] `iperf3` throughput with flows on vs off stays within the budget in the design
- [ ] Event flood: the agent stays responsive and counts lost events

## 8. Docs

- [ ] `docs/observability.md`: enable flows, relay, UI; auth; RBAC; cardinality limits
- [ ] Troubleshooting entries for "flow missing" and "lost events"
- [ ] Helm README values table and screenshots

## Exit checklist

- [ ] Service map is correct for the kind lab workloads
- [ ] Denied flows show reason and policy in the UI and in `pertiskctl flows`
- [ ] `flows.enabled=false` has no measurable datapath cost
- [ ] UI is unreachable without auth outside `ui.auth: none`
