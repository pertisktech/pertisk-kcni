# Phase 16 — Flow observability and admin UI

Operators see live and recent L3/L4 flows, a namespace service map, drop reasons, and Service/VIP state in a browser, like Hubble UI and Kiali, without sidecars.

**Depends on:** Phase 9 (drop ring, metrics, CLI), Phase 12 (`KcniNode`), Phase 13 (IPv6 maps), Phase 14 (VIP/Lease state), Phase 15 (image and chart publish).  
**Design:** [flow-ui-design.md](./flow-ui-design.md)  
**Exit:** with `flows.enabled`, `relay.enabled`, and `ui.enabled`, the UI shows a correct service map for a two-node kind lab, a denied flow appears with its policy and reason, and throughput loss stays within budget.

## 0. Decisions

- [x] UI base: `designs/spanline` template (React 19, TanStack, Tailwind 4) plus Cytoscape.js for the service map
- [ ] Confirm the `spanline` license allows redistribution in the published image and chart
- [x] Agent↔relay transport: HTTP/1.1 + JSON with keep-alive, relay polls each agent (flows 1s, edges 5s, status 10s)
- [x] v1 auth: Kubernetes token login → HttpOnly session cookie; TokenReview + per-namespace SubjectAccessReview (`list pods`); oauth2-proxy can front the Ingress later
- [x] Istio-compatible metrics for Kiali: out of scope for v1
- [x] Record the decisions in `flow-ui-design.md`

## 1. Datapath flow events

- [x] Define `FlowEvent` (v4/v6 addresses, ports, proto, TCP flags, verdict, reason, hook, original destination, timestamp) with `#[repr(C)]` and layout tests
- [x] Add `FLOW_TRACK` LRU map for first-packet detection
- [x] Per-flow stats (packets, bytes, first/last seen, flags) live in the `FLOW_TRACK` value instead of a separate per-CPU map
- [x] Emit on drop, first packet, and TCP FIN/RST from host-veth, overlay, and uplink programs (accounting modes below)
- [x] Emit IPv6 events from `ipv6.rs` paths
- [x] Record the original destination before DNAT; the policy on deny is resolved by the relay as candidate policies (no policy id in the datapath yet)
- [x] Gate every flow lookup behind `FLOW_CFG_ENABLED` so `flows.enabled=false` adds no per-packet work
- [x] No `MAP_ABI_VERSION` bump: flow maps are new pins and no existing map value changed; producer/consumer constants stay in `pertisk-common/src/constants.rs`
- [x] Keep `pertiskctl drops` working on top of the new events

## 2. Agent flow pipeline

- [x] Replace `Hub.drops` with a bounded `FlowHub` ring (default 8192) and per-second rate limit
- [x] Count lost and sampled-out events
- [x] Build an IP → identity index: Pod, workload owner, Service ClusterIP/VIP, node, LoadBalancer VIP, `world`
- [x] Refresh identity from the existing Pod and Service lists and watch events
- [x] Drain `FLOW_TRACK` stats periodically into per-edge counters and expire idle entries
- [x] Add `pertiskctl flows` with filters (namespace, pod, verdict, port, follow)
- [x] Add Prometheus `pertisk_flows_total`, bounded `pertisk_flow_edges_total`, `pertisk_flow_events_lost_total`

## 3. Agent flow API

- [x] Serve `/v1/flows` (since, limit), `/v1/edges`, `/v1/status` on `flows.port` (default 9965)
- [x] Authenticate the relay with ServiceAccount TokenReview (only `system:serviceaccount:<ns>:pertisk-relay`)
- [ ] Publish the flow API address in `KcniNode.status`
- [x] Keep the root-only Unix socket for node-local `pertiskctl`

## 4. Relay

- [x] New crate `crates/pertisk-relay` and container entrypoint
- [x] Discover agents from the DaemonSet Pod label selector; reconnect; mark nodes unavailable
- [x] Merge streams by timestamp; apply filters server-side
- [x] Keep a bounded cluster-wide window (default 15 minutes)
- [x] Aggregate the service graph: workload/Service/world/node vertices; edges with rates, drop ratio, policy denies, TCP RST ratio
- [x] REST + SSE API for flows, graph, nodes, Services, policies
- [x] Per-namespace authorization via SubjectAccessReview
- [x] `pertiskctl flows --relay <url>`

## 5. UI

- [x] Copy `designs/spanline` into `ui/`; rebrand `src/config/site.ts`, logo, and `public/` icons
- [x] Switch to a static SPA build: TanStack Start SPA mode, remove `nitro()` and `src/server.ts`
- [x] Remove landing, signup, password-reset, billing, keys, and team routes; keep `auth.tsx` styling for sign-in
- [x] Replace `src/lib/ops-*.ts` sample data with a typed relay client and SSE subscriptions
- [x] Rework the nav into Monitor / Network / Cluster groups
- [x] Overview (from template Overview): nodes, readiness, map usage, IPAM, peers, flows/s and drops/min charts
- [x] Service map (new, Cytoscape.js + ELK) per namespace with verdict-colored edges and an edge flow drill-down
- [x] Flows (from Requests & traces): live follow, filter bar, CSV export, flow detail drawer
- [x] Traffic (from Usage analytics): bytes and flows per namespace/workload, top talkers
- [x] Nodes (from Model health): agent health, eBPF readiness, map fill, lost events
- [x] Services (from Model routing): ClusterIP, NodePort, LoadBalancer VIPs, backends, L2 lease holder, pool
- [x] Drops & policy (from Alerts & guardrails): drops by reason and policy, compiled allow rules for a Pod
- [x] Cluster (from Workspace settings): read-only `KcniCluster` spec/status and versions
- [x] Workload detail (new) with Kiali-style health (rates, drop ratio, top peers)
- [x] Read-only; no policy editing
- [x] Embed the built assets in the relay image
- [ ] CI runs `npm ci`, typecheck, lint, and Vitest (local only so far: typecheck, 37 tests, build)

## 5a. Call path and request IDs

- [x] `FlowEvent` carries the original and translated destination for every Service hop (ClusterIP, NodePort, LoadBalancer VIP)
- [ ] Identify hostNetwork Pods (ingress) by node IP + container/host port
- [x] Relay merges the same flow reported by source and destination nodes into one edge
- [ ] Opt-in `flows.dns`: IP → FQDN from sampled CoreDNS answers, expired by TTL
- [ ] Opt-in `flows.httpHeaders`: read `x-request-id` and `traceparent` from the first plaintext HTTP/1.x request segment
- [ ] pertisk-proxy: generate `X-Request-ID` (UUIDv4) and `traceparent` when missing, forward upstream, return `X-Request-ID`, log it with client IP, route, and upstream `ip:port`
- [ ] Relay ingests pertisk-proxy access logs and joins them to flows by upstream `ip:port` + time
- [ ] UI Flows drawer shows the connection chain; Trace view lists all hops for one request ID
- [ ] Docs: apps must forward `X-Request-ID`/`traceparent` (or use OpenTelemetry) for Pod → Service hops to share the ID
- [ ] Later phase: transparent L7 mode (`kcni.pertisk.tech/l7: http`) through a node-local pertisk-proxy

## 6. Helm and release

- [x] Values `flows.*`, `relay.*` with everything off by default (the UI ships inside the relay, so there is no separate `ui.*`)
- [x] Relay Deployment, Service (ClusterIP or NodePort with `relay.service.nodePort`), ServiceAccount, RBAC (Pods, Services, `KcniNode`, policies, SubjectAccessReviews)
- [x] Optional UI Ingress and auth integration
- [ ] NetworkPolicy so only the relay reaches the agent flow port
- [ ] Grafana dashboard JSON for the flow metrics
- [x] `make helm-lint` covers flows/relay/UI on and off (the older `0.1.0` image-tag assertion still fails against chart 0.1.5 and needs updating)
- [ ] Multi-arch image includes relay and UI assets; Trivy stays clean (amd64 rc images verified; arm64 and Trivy not yet run)

## 7. Tests

- [ ] ABI layout tests for `FlowEvent` and `FLOW_STATS` values
- [x] Unit tests: identity index, edge aggregation, filters, RBAC filtering, ring bounds
- [ ] Kind lab `make lab-kind-flows`: allowed Pod→Service flow appears with workload names
- [ ] Kind lab: a NetworkPolicy deny shows `POLICY_DENIED` with the policy name
- [ ] Kind lab: IPv6 flows appear in the dual-stack lab
- [ ] Kind lab: LoadBalancer VIP traffic shows `SERVICE_XLATE` and the L2 lease holder
- [ ] `iperf3` throughput with flows on vs off stays within the budget in the design
- [x] Event flood: the agent stays responsive and counts lost events (minikos: a 480-connection API burst was rate-limited and counted)

## 8. Docs

- [ ] `docs/observability.md`: enable flows, relay, UI; auth; RBAC; cardinality limits
- [ ] Troubleshooting entries for "flow missing" and "lost events"
- [ ] Helm README values table and screenshots

## Implementation notes

- **BPF calls take at most 5 arguments.** A sixth argument makes LLVM pass it on the stack through `r11`, and the verifier rejects the program with `R11 is invalid`. `flow::emit` and `flow::maybe_close` stage fields in the per-CPU scratch instead. Check with `llvm-objdump -d target/ebpf/bpfel-unknown-none/release/pertisk-ebpf | grep -c r11` (must be 0).
- **Accounting modes.** `from_container` uses `ACCOUNT_ALL`, which creates entries. `from_uplink` uses `ACCOUNT_XLATE`, which creates an entry only for translated (NodePort/LoadBalancer) traffic and otherwise updates existing entries. `from_overlay` (IPv4 and IPv6) uses `ACCOUNT_EXISTING`, which only updates. Overlay accounting runs before reverse NAT, so a remote backend's reply lands on the client's Pod→backend entry and receive counters stay correct.
- **Agent flow API keep-alive.** The relay reuses one connection per agent (agent idle timeout 90s, relay pool idle 30s). Without keep-alive, the relay's own polling was about 8 new flows per second and dominated the flow log.
- **Relay start-up.** Agent polling waits for the first inventory, and identities still marked `world` are re-resolved at query time, so the map does not show early flows as external.
- **Sessions are in memory.** Restarting the relay signs everyone out.

## Known gaps

- IPv6 extension headers are not parsed for flow ports.
- The API-server VIP shows as `world` unless it belongs to a known node or Service.
- The datapath has no policy id on deny; the relay lists candidate policies for the destination.
- `KcniNode.status` does not publish the flow API address; discovery uses Pod labels.
- NetworkPolicy for the agent flow port and the Grafana dashboard are not done yet.
- Kind lab `make lab-kind-flows` and the throughput budget check are not written yet.

## Test deploy: minikos (0.1.6-rc.4)

- 8 nodes (3 control plane, 5 workers); 8 of 8 agents available on rc.4; relay exposed on NodePort 30965.
- Token login, overview, service map (18 nodes, 28 edges), live flows over SSE, nodes, and API endpoints verified in a browser and with curl.
- Relay→agent connections went from about 480 per minute to 5 per minute after keep-alive.

## Exit checklist

- [ ] Service map is correct for the kind lab workloads
- [ ] Denied flows show reason and policy in the UI and in `pertiskctl flows`
- [ ] `flows.enabled=false` has no measurable datapath cost
- [x] UI is unreachable without auth outside `relay.auth: none`
