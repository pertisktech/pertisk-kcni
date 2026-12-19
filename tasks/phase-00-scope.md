# Phase 0 — Scope and design

Lock product shape, constraints, and crate layout before implementation.

**Depends on:** none  
**Exit:** architecture, kernel floor, overlay choice, MVP matrix, and crate list are written and agreed.

## Decisions to record

- [x] Confirm goal: custom lightweight Rust + eBPF Kubernetes CNI for this repo
- [x] Confirm MVP is IPv4 only
- [x] Confirm dual-stack is a committed Phase 13 feature; design is [dual-stack-design.md](./dual-stack-design.md)
- [x] Confirm L2 announcement of LoadBalancer IPs is a committed Phase 14 feature; design is [l2-lb-design.md](./l2-lb-design.md)
- [x] Reserve IPv6 map layouts so Phase 13 can add v6 maps beside the IPv4 ABI
- [x] Confirm overlay (Geneve or VXLAN) is the first cross-node mode; BGP native routing is Phase 11
- [x] Confirm ClusterIP is the first Service type; NodePort/LoadBalancer wait until after MVP
- [x] Confirm all layers are Rust (CNI, agent, eBPF, CLI)
- [x] Confirm kube-proxy replacement is in MVP (Phase 7)
- [x] Confirm Kubernetes NetworkPolicy L3/L4 is in MVP (Phase 8)
- [x] Set kernel floor (document the minimum; target current kind/Linux LTS, require bpffs, veth, clsact or TCX)
- [x] Set CNI spec target (1.0 minimum; 1.1 CHECK/STATUS/GC planned in Phase 10 if not done earlier)
- [x] Choose pin root: `/sys/fs/bpf/pertisk`
- [x] Choose host veth naming scheme and document collision rules
- [x] Choose agent socket path, for example `/run/pertisk-kcni/agent.sock`
- [x] Choose overlay device name and MTU rule (underlay MTU minus encap overhead)
- [x] Choose IPAM source of truth: node `podCIDR` in cluster mode; static pool in the Phase 2 lab
- [x] Decide whether `pertisk-cni` talks to the agent over Unix socket (recommended) or does netlink itself
- [x] Confirm CRD API group `kcni.pertisk.tech` and Wave 1 kinds from [crd-design.md](./crd-design.md)
- [x] Confirm MVP boots without CRDs (ConfigMap + node `podCIDR` + NetworkPolicy)
- [x] Confirm Helm is the supported install path; design is [helm-design.md](./helm-design.md)
- [x] Confirm image registry `registry.tools.thaidevops.co/pertisk-tech/pertisk-kcni`
- [x] Confirm Helm chart repo `https://charts.tools.thaidevops.co`

## Study tasks

- [x] Read CNI spec ADD/DEL/CHECK/VERSION result JSON
- [x] Read NovaNet architecture: agent vs dataplane vs CNI, pin paths, Geneve identity TLV
- [x] Read Sarena CNI write-up: short-lived plugin + daemon, veth, IPAM HTTP
- [x] Read Emerita workspace layout: userspace CNI, `no_std` eBPF, shared ABI crate
- [x] Read Cilium datapath notes for endpoint maps and policy keys (design reference)
- [x] List Linux capabilities the DaemonSet will need in lab vs later least-privilege

## Architecture tasks

- [x] Write crate layout:
  - `pertisk-common` — map ABI, shared constants
  - `pertisk-ebpf` — kernel programs
  - `pertisk-agent` — node agent and Aya loader
  - `pertisk-cni` — CNI binary
  - `pertisk-api` — CRD types (implemented in Phase 12)
  - `pertiskctl` — CLI
- [x] Draw packet path for same-node, overlay ingress, overlay egress, ClusterIP
- [x] List eBPF maps for MVP: endpoints, node/tunnel, services, backends, policy, drop counters
- [x] Define identity model for MVP (IP-based first, or label identity from the start)
- [x] Define failure behavior: agent down during ADD, DEL of unknown container, duplicate ADD
- [x] Write the MVP test matrix from [phase-plan.md](./phase-plan.md) into a lab checklist

## Out of scope (record explicitly)

- [x] Dual-stack implementation deferred to Phase 13; MVP stays IPv4
- [x] L2 LoadBalancer announcement deferred to Phase 14
- [x] BGP, encryption, L7 policy, Gateway API deferred to Phase 11
- [x] CRD implementation deferred to Phase 12; design is [crd-design.md](./crd-design.md)
- [x] Helm chart implementation starts in Phase 6; design is [helm-design.md](./helm-design.md)
- [x] Windows nodes out of scope
- [x] Multi-network / Multus out of scope for MVP

## Exit checklist

- [x] Phase 0 decisions are written in this file or a short `docs/architecture.md`
- [x] No open question blocks Phase 1
