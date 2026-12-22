# Master task list

Flat index of work to build `pertisk-kcni`. Details and extra checkboxes live in the phase files.

MVP is Phases 0–8.

## Phase 0 — Scope

- [x] Lock MVP: IPv4, overlay, ClusterIP, NetworkPolicy, all-Rust
- [x] Set kernel floor, CNI spec target, pin path, socket path, veth naming
- [x] Study CNI spec, NovaNet, Sarena, Emerita, Cilium datapath
- [x] Write crate layout and packet-path sketch
- [x] Record out-of-scope items (BGP, encryption, L7)
- [x] Confirm CRD API group and that MVP does not require CRDs
- [x] Confirm dual-stack is Phase 13 and L2 LoadBalancer announcement is Phase 14
- [x] Confirm Helm is the supported cluster install path

File: [phase-00-scope.md](./phase-00-scope.md)

## Phase 1 — Toolchain

- [x] Cargo workspace: `pertisk-common`, `pertisk-ebpf`, `pertisk-agent`, `pertisk-cni`, `pertiskctl`
- [x] Nightly + `rust-src` + `bpf-linker` eBPF build
- [x] Docker eBPF build for macOS
- [x] Skeleton binaries and CI build jobs

File: [phase-01-toolchain.md](./phase-01-toolchain.md)

## Phase 2 — CNI plumbing

- [x] CNI VERSION / ADD / DEL / CHECK
- [x] Netns, veth, address, route, MTU
- [x] Node-local IPAM with disk persistence
- [x] Agent Unix socket
- [x] Same-node ping via temporary kernel datapath
- [x] kind node Ready

File: [phase-02-cni-plugin.md](./phase-02-cni-plugin.md)

## Phase 3 — eBPF load and pin

- [x] Pass-through TC programs on host veth
- [x] Aya load, attach, pin under `/sys/fs/bpf/pertisk`
- [x] Pins survive CNI exit and agent reload

File: [phase-03-ebpf-dataplane.md](./phase-03-ebpf-dataplane.md)

## Phase 4 — Same-node eBPF

- [x] Endpoint map and `bpf_redirect` between local Pods
- [x] Drop counters
- [x] Remove kernel same-node shortcut
- [x] Restart and DEL tests

File: [phase-04-same-node.md](./phase-04-same-node.md)

## Phase 5 — Cross-node overlay

- [x] Geneve or VXLAN device and MTU rule
- [x] Encap / decap programs
- [x] Static two-node lab: ping and TCP

File: [phase-05-cross-node.md](./phase-05-cross-node.md)

## Phase 6 — Kubernetes

- [x] Helm chart `deploy/helm/pertisk-kcni`
- [x] DaemonSet, CNI install, conflist, RBAC
- [x] IPAM from `Node.spec.podCIDR`
- [x] Node and Pod watches, overlay peer programming
- [x] Restart reconcile
- [x] Two-node kind Ready, CoreDNS Ready, cross-node ping after Helm install

File: [phase-06-kubernetes.md](./phase-06-kubernetes.md)  
Design: [helm-design.md](./helm-design.md)

## Phase 7 — Services

- [x] Watch Service and EndpointSlice
- [x] ClusterIP datapath, conntrack, hairpin
- [x] DNS and `kubernetes.default` with kube-proxy off

File: [phase-07-services.md](./phase-07-services.md)

## Phase 8 — NetworkPolicy (MVP complete)

- [x] Compile Kubernetes NetworkPolicy
- [x] Ingress and egress L3/L4 enforcement
- [x] Allow/deny tests; policy survives agent restart

File: [phase-08-network-policy.md](./phase-08-network-policy.md)

## Phase 9 — Observability

- [x] Health probes, Prometheus metrics, drop events
- [x] `pertiskctl` status / endpoints / maps / policy / drops
- [x] Troubleshooting doc

File: [phase-09-observability.md](./phase-09-observability.md)

## Phase 10 — Hardening

- [x] Idempotent CNI, optional STATUS/GC
- [x] Pin ABI and upgrade runbook
- [x] Leak, soak, and failure tests
- [x] Performance baseline; dual-stack implementation stays in Phase 13

File: [phase-10-hardening.md](./phase-10-hardening.md)

## Phase 11 — Later

- [ ] BGP native routing and optional BGP VIP advertisement
- [x] Masquerade and egress
- [ ] Encryption
- [ ] Operator (Helm chart already exists from Phase 6)
- [ ] IPv6 single-stack after dual-stack
- [ ] Feature CRDs for BGP and egress

File: [phase-11-later.md](./phase-11-later.md)

## Phase 12 — CRDs

- [x] Generate `kcni.pertisk.tech/v1alpha1` CRDs
- [x] Wave 1: `KcniCluster`, `KcniNode`, `KcniEndpoint`
- [x] ConfigMap fallback when `KcniCluster` is absent
- [x] Wave 2: `KcniNetworkPolicy` and `KcniClusterwideNetworkPolicy`
- [ ] Wave 3–4 only with multi-pool IPAM, BGP, LB, or egress

File: [phase-12-crds.md](./phase-12-crds.md)  
Design: [crd-design.md](./crd-design.md)

## Phase 13 — Dual-stack

- [x] IPv4 + IPv6 IPAM from `Node.spec.podCIDRs`
- [x] Dual-stack CNI addressing and routes
- [x] IPv6 maps, overlay, NDP, ClusterIP, NetworkPolicy
- [x] Dual-stack kind tests for ping, TCP, and ClusterIP

File: [phase-13-dual-stack.md](./phase-13-dual-stack.md)  
Design: [dual-stack-design.md](./dual-stack-design.md)

## Phase 14 — L2 LoadBalancer

- [x] NodePort / LoadBalancer datapath
- [x] `KcniLoadBalancerPool` VIP allocation
- [x] `KcniL2AnnouncementPolicy` plus per-VIP Lease
- [x] ARP for IPv4 VIP; NDP for IPv6 VIP after Phase 13
- [x] Leader failover and VIP release tests

File: [phase-14-l2-lb.md](./phase-14-l2-lb.md)  
Design: [l2-lb-design.md](./l2-lb-design.md)

## Phase 15 — Image and chart publish

- [x] Dockerfile builds `pertisk-agent`, `pertisk-cni`, `pertiskctl`
- [x] Push `registry.tools.thaidevops.co/pertisk-tech/pertisk-kcni:<version>`
- [x] Package Helm chart and upload to `https://charts.tools.thaidevops.co`
- [x] Install from `helm repo add pertisk https://charts.tools.thaidevops.co`
- [x] Keep registry passwords in env/CI, not in git

File: [phase-15-release.md](./phase-15-release.md)

## Phase 16 — Flow observability and admin UI

- [x] Confirm UI stack, agent↔relay transport, auth, and Kiali-compatible metrics scope
- [x] `FlowEvent` ABI, `FLOW_TRACK` map, IPv4 and IPv6 emit points (no ABI bump needed)
- [x] Agent `FlowHub`, IP → identity index, edge aggregation, `pertiskctl flows`
- [ ] Agent flow API with relay authentication (done); address in `KcniNode.status` (not yet)
- [x] `pertisk-relay`: fan-in, filters, service graph, REST + SSE, per-namespace RBAC
- [x] UI from the `designs/spanline` template as a static SPA: overview, service map, flows, traffic, nodes, Services/VIPs, drops & policy, cluster, workload health
- [ ] Call path: NAT-aware Service hops, hostNetwork identity, DNS names, HTTP request-ID read; pertisk-proxy generates `X-Request-ID`/`traceparent`; Trace view
- [ ] Helm `flows.*`, `relay.*` (off by default), RBAC, Ingress (done); Grafana dashboard (not yet)
- [ ] Kind lab for allowed, denied, IPv6, and VIP flows; throughput budget check

File: [phase-16-flow-ui.md](./phase-16-flow-ui.md)  
Design: [flow-ui-design.md](./flow-ui-design.md)
