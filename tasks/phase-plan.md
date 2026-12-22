# Phase plan

Ordered delivery for `pertisk-kcni`. Each phase has a single outcome. Do not start the next phase until the exit criteria pass.

MVP = Phases 0–8. Observability starts earlier as logs and counters, then lands as a product in Phase 9. Phases 10–15 are post-MVP. CRD, dual-stack, L2 LoadBalancer, and Helm designs are written up front. Helm install lands with Phase 6. Image and chart publish is Phase 15. CRD, dual-stack, and L2 implementation are Phases 12–14.

```
0 Scope
  └─ 1 Toolchain
       └─ 2 CNI plumbing (kernel routing)
            └─ 3 eBPF load/pin
                 └─ 4 Same-node eBPF forwarding
                      └─ 5 Cross-node overlay
                           └─ 6 Kubernetes DaemonSet + reconcile
                                └─ 7 ClusterIP
                                     └─ 8 NetworkPolicy   ← MVP
                                          └─ 9 Observability
                                               └─ 10 Hardening
                                                    └─ 11 Later
                                                    └─ 12 CRDs
                                                         └─ 13 Dual-stack
                                                              └─ 14 L2 LoadBalancer
                                                                   └─ 15 Image + chart publish
                                                                        └─ 16 Flow observability + admin UI
```

## Phase overview

| Phase | Outcome | Exit criteria | Depends on |
| --- | --- | --- | --- |
| 0. Scope | Written decisions | Scope, kernel floor, overlay choice, crate layout agreed in docs | — |
| 1. Toolchain | Reproducible build | Userspace and eBPF artifacts build on Linux; macOS uses Docker for eBPF | 0 |
| 2. CNI plumbing | Pods get IPs and same-node ping with kernel routing | Manual `ADD`/`DEL` works; kind node becomes Ready with a temporary routing datapath | 1 |
| 3. eBPF load/pin | Agent owns datapath objects | TC programs attach to a veth; maps pin under `/sys/fs/bpf/pertisk`; reload is safe | 2 |
| 4. Same-node | eBPF forwards local pod traffic | Two pods on one node ping through TC programs; kernel routing is no longer required for pod-to-pod | 3 |
| 5. Cross-node | Pods on two nodes reach each other | Overlay encap/decap works; MTU is correct; ping and TCP succeed | 4 |
| 6. Kubernetes | Cluster install is automated | Helm chart installs DaemonSet + CNI conf; node CIDR IPAM; agent restart does not break existing pods | 5 |
| 7. Services | ClusterIP works without kube-proxy | DNS and a sample Service succeed from a Pod | 6 |
| 8. NetworkPolicy | Standard policy is enforced | Allow/deny ingress (then egress) matches Kubernetes NetworkPolicy tests used in this repo | 7 |
| 9. Observability | Operators can see state | Metrics, drop reasons, `pertiskctl` dumps, health endpoints | 6 (can overlap 7–8) |
| 10. Hardening | Upgrade and failure paths hold | Pin-compatible upgrade, soak, leak checks; dual-stack design already written | 8 |
| 11. Later | Optional product surface | BGP native routing, encryption, operator, extra policy | 10 |
| 12. CRDs | Typed Kubernetes API | `KcniCluster`, `KcniNode`, `KcniEndpoint` live; ConfigMap fallback remains | 8 (Wave 1); Wave 2 after policy maps exist |
| 13. Dual-stack | IPv4 and IPv6 Pods and Services | Dual-stack kind: both families ping; dual-stack ClusterIP works | 8; CRD status fields after 12 |
| 14. L2 LoadBalancer | VIP on the LAN via ARP/NDP | Client reaches LoadBalancer VIP; leader failover works | 7, 12; IPv6 VIP after 13 |
| 15. Release | Image and chart published | Image pullable from `registry.tools.thaidevops.co/pertisk-tech/pertisk-kcni`; chart listed on `charts.tools.thaidevops.co` | 1 for Dockerfile; 6 for first cluster-ready publish |
| 16. Flow UI | Flows and service map in a browser | Kind lab service map is correct; denied flow shows policy and reason; flows off adds no datapath cost | 9, 12, 13, 14, 15 |

## Phase details

### Phase 0 — Scope and design

Lock the product shape before code. Record decisions in the phase file: IPv4 first, overlay first, ClusterIP first, all-Rust layers, Linux-only runtime. Choose pin root, interface naming, map ABI ownership, and the CRD API group.

**Exit:** architecture sketch, crate list, kernel floor, and MVP test matrix are written.

### Phase 1 — Workspace and toolchain

Create the Cargo workspace and the eBPF build. Provide a Linux container so a macOS laptop can compile `pertisk-ebpf`. Add CI that at least builds both userspace and eBPF.

**Exit:** `cargo build` for userspace and a documented eBPF build produce objects on Linux.

### Phase 2 — CNI plugin and local networking

Implement the CNI binary and a minimal agent. Create netns-local veth pairs, allocate an IP, install addresses and routes, return a CNI result. Use kernel forwarding so kubelet can reach Ready before eBPF is in the path. This phase proves the control plumbing.

**Exit:** kind (or netns lab) can create a Pod that has an address and can ping another Pod on the same node.

### Phase 3 — eBPF load, attach, pin

Compile a pass-through TC classifier, load it with Aya, attach to host veth, pin maps and links. Prove that deleting the CNI process leaves the pin path intact. Add verifier-friendly packet parsing.

**Exit:** programs stay attached after agent restart of the loader process; `bpftool` (or equivalent) shows pinned objects.

### Phase 4 — Same-node eBPF forwarding

Replace same-node kernel pod forwarding with map-driven redirect. Endpoint map keyed by IPv4. Ingress and egress TC on the pod veth. Drop counters.

**Exit:** same-node Pod ping/TCP uses the eBPF datapath; deleting a Pod removes its map entry and veth.

### Phase 5 — Cross-node overlay

Add a tunnel device per node. Encap to remote node, decap, redirect to local veth. Exchange node endpoints (static in this phase, Kubernetes in Phase 6). Set MTU to leave room for overlay headers.

**Exit:** two Linux nodes (or two-node kind) pass Pod-to-Pod ping and TCP across the overlay.

### Phase 6 — Kubernetes integration

Install with the Helm chart in `deploy/helm/pertisk-kcni`. Read `Node.spec.podCIDR`. Render `/etc/cni/net.d`. Watch Pods. Persist IPAM. Reconcile after agent restart. Implement CNI CHECK. Document privileged requirements. Design: [helm-design.md](./helm-design.md).

**Exit:** fresh kind cluster with this CNI reaches Ready after Helm install; agent restart keeps existing Pods reachable.

### Phase 7 — Service load balancing

Watch Service and EndpointSlice. Program ClusterIP backends. Implement ClusterIP from Pods. Add reverse path so replies return to the client. Keep NodePort out of the first cut if needed; ClusterIP + cluster DNS is the MVP bar.

**Exit:** with kube-proxy disabled, a Pod reaches a ClusterIP Service and resolves `kubernetes.default`.

### Phase 8 — NetworkPolicy

Compile Kubernetes NetworkPolicy to identity or IP-port maps. Enforce on ingress first, then egress. Default allow until a policy selects the Pod, matching Kubernetes semantics. Add a cluster default-deny flag only after the standard model works.

**Exit:** selected Pods drop denied traffic and pass allowed traffic; unselected Pods stay open.

### Phase 9 — Observability and CLI

Prometheus metrics, structured logs, flow/drop events, health probes, `pertiskctl` for endpoints, maps, and policy. This is the operator loop for later hardening.

**Exit:** a failed ping can be explained from CLI dumps and a drop counter without attaching a debugger.

### Phase 10 — Hardening

Idempotent ADD/DEL, CNI GC/STATUS if targeting spec 1.1 fully, leak tests, map size limits, upgrade with pinned programs, and soak. Dual-stack design is [dual-stack-design.md](./dual-stack-design.md); implementation is Phase 13.

**Exit:** documented upgrade and restart runbooks; leak test is clean.

### Phase 11 — Later

Native routing (BGP), encryption, NodePort/LoadBalancer polish, operator, richer policy. Start only after MVP soak. Feature CRDs for BGP, LB pools, and egress ship with those datapaths.

### Phase 12 — CRD support

Publish `kcni.pertisk.tech/v1alpha1`. Wave 1 is `KcniCluster`, `KcniNode`, and `KcniEndpoint`. Wave 2 adds policy CRDs on top of `NetworkPolicy`. Design: [crd-design.md](./crd-design.md).

**Exit:** kubectl shows cluster, node, and endpoint status; agents apply `KcniCluster.spec`; ConfigMap-only install still works.

### Phase 13 — Dual-stack

Allocate and forward IPv4 and IPv6. Read `Node.spec.podCIDRs`. Program dual-stack ClusterIP and IPv6 NetworkPolicy CIDRs. Design: [dual-stack-design.md](./dual-stack-design.md).

**Exit:** Pods have both addresses; `ping` and `ping -6` work on one node and across nodes; dual-stack ClusterIP works.

### Phase 14 — L2 LoadBalancer announcement

Allocate LoadBalancer VIPs and announce them on L2. One lease holder answers ARP/NDP per VIP, then eBPF load-balances to backends. Design: [l2-lb-design.md](./l2-lb-design.md).

**Exit:** a LAN client reaches the VIP; stopping the leader moves the VIP; deleting the Service frees the IP.

### Phase 15 — Image and Helm chart publish

Build the Linux runtime image, push `registry.tools.thaidevops.co/pertisk-tech/pertisk-kcni`, package the chart, and upload it to [charts.tools.thaidevops.co](https://charts.tools.thaidevops.co). Tasks: [phase-15-release.md](./phase-15-release.md).

**Exit:** the image is pullable; `helm search repo pertisk/pertisk-kcni` shows the version; install from the chart repo starts the DaemonSet.

### Phase 16 — Flow observability and admin UI

Export L3/L4 flow events and per-flow counters from eBPF, label them with Pod, workload, Service, and node identity in the agent, fan them in through `pertisk-relay`, and show flows, drops, a namespace service map, and Service/VIP state in a read-only UI. Comparable to Hubble UI for flows and Kiali for workload health, without sidecars or L7. Design: [flow-ui-design.md](./flow-ui-design.md). Tasks: [phase-16-flow-ui.md](./phase-16-flow-ui.md).

**Exit:** the kind lab service map is correct; a NetworkPolicy deny shows its policy and reason; `flows.enabled=false` adds no datapath cost.

## Suggested MVP test matrix

| Test | Phase |
| --- | --- |
| CNI VERSION/ADD/DEL/CHECK on a dummy netns | 2 |
| Same-node Pod ping | 2, then 4 |
| eBPF objects pinned across loader restart | 3 |
| Cross-node Pod ping/TCP | 5, then 6 |
| kind nodes Ready, CoreDNS Ready | 6 |
| Agent restart, existing Pods still ping | 6 |
| ClusterIP + DNS with kube-proxy off | 7 |
| NetworkPolicy allow/deny | 8 |
| DEL leaves no veth/IP/map leak | 2, re-run at 6 and 10 |

## Environment notes

- Runtime and eBPF tests: Linux kernel with bpffs, veth, and overlay modules.
- Dev laptop may be macOS: edit there, build eBPF in Docker, run kind on Linux or in a VM.
- Privileged lab is acceptable. Production capability drop is a Phase 10 item.

## Related docs

- [Summary](./summary.md)
- [CRD design](./crd-design.md)
- [Dual-stack design](./dual-stack-design.md)
- [L2 LoadBalancer design](./l2-lb-design.md)
- [Helm install design](./helm-design.md)
- [Phase 15 release](./phase-15-release.md)
- [Flow observability and admin UI design](./flow-ui-design.md)
- [Task index](./README.md)
