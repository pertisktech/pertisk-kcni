# Master task list

Flat index of work to build `pertisk-kcni`. Details and extra checkboxes live in the phase files.

MVP is Phases 0–8.

## Phase 0 — Scope

- [ ] Lock MVP: IPv4, overlay, ClusterIP, NetworkPolicy, all-Rust
- [ ] Set kernel floor, CNI spec target, pin path, socket path, veth naming
- [ ] Study CNI spec, NovaNet, Sarena, Emerita, Cilium datapath
- [ ] Write crate layout and packet-path sketch
- [ ] Record out-of-scope items (BGP, encryption, L7)
- [ ] Confirm CRD API group and that MVP does not require CRDs
- [ ] Confirm dual-stack is Phase 13 and L2 LoadBalancer announcement is Phase 14
- [ ] Confirm Helm is the supported cluster install path

File: [phase-00-scope.md](./phase-00-scope.md)

## Phase 1 — Toolchain

- [ ] Cargo workspace: `pertisk-common`, `pertisk-ebpf`, `pertisk-agent`, `pertisk-cni`, `pertiskctl`
- [ ] Nightly + `rust-src` + `bpf-linker` eBPF build
- [ ] Docker eBPF build for macOS
- [ ] Skeleton binaries and CI build jobs

File: [phase-01-toolchain.md](./phase-01-toolchain.md)

## Phase 2 — CNI plumbing

- [ ] CNI VERSION / ADD / DEL / CHECK
- [ ] Netns, veth, address, route, MTU
- [ ] Node-local IPAM with disk persistence
- [ ] Agent Unix socket
- [ ] Same-node ping via temporary kernel datapath
- [ ] kind node Ready

File: [phase-02-cni-plugin.md](./phase-02-cni-plugin.md)

## Phase 3 — eBPF load and pin

- [ ] Pass-through TC programs on host veth
- [ ] Aya load, attach, pin under `/sys/fs/bpf/pertisk`
- [ ] Pins survive CNI exit and agent reload

File: [phase-03-ebpf-dataplane.md](./phase-03-ebpf-dataplane.md)

## Phase 4 — Same-node eBPF

- [ ] Endpoint map and `bpf_redirect` between local Pods
- [ ] Drop counters
- [ ] Remove kernel same-node shortcut
- [ ] Restart and DEL tests

File: [phase-04-same-node.md](./phase-04-same-node.md)

## Phase 5 — Cross-node overlay

- [ ] Geneve or VXLAN device and MTU rule
- [ ] Encap / decap programs
- [ ] Static two-node lab: ping and TCP

File: [phase-05-cross-node.md](./phase-05-cross-node.md)

## Phase 6 — Kubernetes

- [ ] Helm chart `deploy/helm/pertisk-kcni`
- [ ] DaemonSet, CNI install, conflist, RBAC
- [ ] IPAM from `Node.spec.podCIDR`
- [ ] Node and Pod watches, overlay peer programming
- [ ] Restart reconcile
- [ ] Two-node kind Ready, CoreDNS Ready, cross-node ping after Helm install

File: [phase-06-kubernetes.md](./phase-06-kubernetes.md)  
Design: [helm-design.md](./helm-design.md)

## Phase 7 — Services

- [ ] Watch Service and EndpointSlice
- [ ] ClusterIP datapath, conntrack, hairpin
- [ ] DNS and `kubernetes.default` with kube-proxy off

File: [phase-07-services.md](./phase-07-services.md)

## Phase 8 — NetworkPolicy (MVP complete)

- [ ] Compile Kubernetes NetworkPolicy
- [ ] Ingress and egress L3/L4 enforcement
- [ ] Allow/deny tests; policy survives agent restart

File: [phase-08-network-policy.md](./phase-08-network-policy.md)

## Phase 9 — Observability

- [ ] Health probes, Prometheus metrics, drop events
- [ ] `pertiskctl` status / endpoints / maps / policy / drops
- [ ] Troubleshooting doc

File: [phase-09-observability.md](./phase-09-observability.md)

## Phase 10 — Hardening

- [ ] Idempotent CNI, optional STATUS/GC
- [ ] Pin ABI and upgrade runbook
- [ ] Leak, soak, and failure tests
- [ ] Performance baseline; dual-stack implementation stays in Phase 13

File: [phase-10-hardening.md](./phase-10-hardening.md)

## Phase 11 — Later

- [ ] BGP native routing and optional BGP VIP advertisement
- [ ] Masquerade and egress
- [ ] Encryption
- [ ] Operator (Helm chart already exists from Phase 6)
- [ ] IPv6 single-stack after dual-stack
- [ ] Feature CRDs for BGP and egress

File: [phase-11-later.md](./phase-11-later.md)

## Phase 12 — CRDs

- [ ] Generate `kcni.pertisk.io/v1alpha1` CRDs
- [ ] Wave 1: `KcniCluster`, `KcniNode`, `KcniEndpoint`
- [ ] ConfigMap fallback when `KcniCluster` is absent
- [ ] Wave 2: `KcniNetworkPolicy` and `KcniClusterwideNetworkPolicy`
- [ ] Wave 3–4 only with multi-pool IPAM, BGP, LB, or egress

File: [phase-12-crds.md](./phase-12-crds.md)  
Design: [crd-design.md](./crd-design.md)

## Phase 13 — Dual-stack

- [ ] IPv4 + IPv6 IPAM from `Node.spec.podCIDRs`
- [ ] Dual-stack CNI addressing and routes
- [ ] IPv6 maps, overlay, NDP, ClusterIP, NetworkPolicy
- [ ] Dual-stack kind tests for ping, TCP, and ClusterIP

File: [phase-13-dual-stack.md](./phase-13-dual-stack.md)  
Design: [dual-stack-design.md](./dual-stack-design.md)

## Phase 14 — L2 LoadBalancer

- [ ] NodePort / LoadBalancer datapath
- [ ] `KcniLoadBalancerPool` VIP allocation
- [ ] `KcniL2AnnouncementPolicy` plus per-VIP Lease
- [ ] ARP for IPv4 VIP; NDP for IPv6 VIP after Phase 13
- [ ] Leader failover and VIP release tests

File: [phase-14-l2-lb.md](./phase-14-l2-lb.md)  
Design: [l2-lb-design.md](./l2-lb-design.md)

## Phase 15 — Image and chart publish

- [ ] Dockerfile builds `pertisk-agent`, `pertisk-cni`, `pertiskctl`
- [ ] Push `registry.tools.thaidevops.co/pertisk-kcni:<version>`
- [ ] Package Helm chart and upload to `https://charts.tools.thaidevops.co`
- [ ] Install from `helm repo add pertisk https://charts.tools.thaidevops.co`
- [ ] Keep registry passwords in env/CI, not in git

File: [phase-15-release.md](./phase-15-release.md)
