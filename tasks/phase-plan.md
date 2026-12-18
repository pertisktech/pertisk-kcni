# Phase plan

Ordered delivery for `pertisk-kcni`. Each phase has a single outcome. Do not start the next phase until the exit criteria pass.

MVP = Phases 0–8. Observability starts earlier as logs and counters, then lands as a product in Phase 9. Phases 10–12 are post-MVP. CRD design is written in Phase 0; CRD implementation is Phase 12.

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
| 6. Kubernetes | Cluster install is automated | DaemonSet + CNI conf; node CIDR IPAM; agent restart does not break existing pods | 5 |
| 7. Services | ClusterIP works without kube-proxy | DNS and a sample Service succeed from a Pod | 6 |
| 8. NetworkPolicy | Standard policy is enforced | Allow/deny ingress (then egress) matches Kubernetes NetworkPolicy tests used in this repo | 7 |
| 9. Observability | Operators can see state | Metrics, drop reasons, `pertiskctl` dumps, health endpoints | 6 (can overlap 7–8) |
| 10. Hardening | Upgrade and failure paths hold | Pin-compatible upgrade, soak, leak checks, dual-stack spike decision | 8 |
| 11. Later | Optional product surface | BGP native routing, encryption, operator, extra policy | 10 |
| 12. CRDs | Typed Kubernetes API | `KcniCluster`, `KcniNode`, `KcniEndpoint` live; ConfigMap fallback remains | 8 (Wave 1); Wave 2 after policy maps exist |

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

Install as a DaemonSet. Read `Node.spec.podCIDR`. Render `/etc/cni/net.d`. Watch Pods. Persist IPAM. Reconcile after agent restart. Implement CNI CHECK. Document privileged requirements.

**Exit:** fresh kind cluster with this CNI reaches Ready without manual veth setup; agent restart keeps existing Pods reachable.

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

Idempotent ADD/DEL, CNI GC/STATUS if targeting spec 1.1 fully, leak tests, map size limits, upgrade with pinned programs, soak, and a dual-stack design spike. Decide the IPv6 implementation phase after the spike.

**Exit:** documented upgrade and restart runbooks; leak test is clean; dual-stack is either implemented or explicitly deferred with a written design.

### Phase 11 — Later

Native routing (BGP), encryption, NodePort/LoadBalancer polish, operator, richer policy. Start only after MVP soak. Feature CRDs for BGP, LB pools, and egress ship with those datapaths.

### Phase 12 — CRD support

Publish `kcni.pertisk.io/v1alpha1`. Wave 1 is `KcniCluster`, `KcniNode`, and `KcniEndpoint`. Wave 2 adds policy CRDs on top of `NetworkPolicy`. Design: [crd-design.md](./crd-design.md).

**Exit:** kubectl shows cluster, node, and endpoint status; agents apply `KcniCluster.spec`; ConfigMap-only install still works.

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
- [Task index](./README.md)
