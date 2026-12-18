# Phase 0 — Scope and design

Lock product shape, constraints, and crate layout before implementation.

**Depends on:** none  
**Exit:** architecture, kernel floor, overlay choice, MVP matrix, and crate list are written and agreed.

## Decisions to record

- [ ] Confirm goal: custom lightweight Rust + eBPF Kubernetes CNI for this repo
- [ ] Confirm MVP is IPv4 only
- [ ] Confirm overlay (Geneve or VXLAN) is the first cross-node mode; BGP native routing is Phase 11
- [ ] Confirm ClusterIP is the first Service type; NodePort/LoadBalancer wait until after MVP
- [ ] Confirm all layers are Rust (CNI, agent, eBPF, CLI)
- [ ] Confirm kube-proxy replacement is in MVP (Phase 7)
- [ ] Confirm Kubernetes NetworkPolicy L3/L4 is in MVP (Phase 8)
- [ ] Set kernel floor (document the minimum; target current kind/Linux LTS, require bpffs, veth, clsact or TCX)
- [ ] Set CNI spec target (1.0 minimum; 1.1 CHECK/STATUS/GC planned in Phase 10 if not done earlier)
- [ ] Choose pin root: `/sys/fs/bpf/pertisk`
- [ ] Choose host veth naming scheme and document collision rules
- [ ] Choose agent socket path, for example `/run/pertisk-kcni/agent.sock`
- [ ] Choose overlay device name and MTU rule (underlay MTU minus encap overhead)
- [ ] Choose IPAM source of truth: node `podCIDR` in cluster mode; static pool in the Phase 2 lab
- [ ] Decide whether `pertisk-cni` talks to the agent over Unix socket (recommended) or does netlink itself
- [ ] Confirm CRD API group `kcni.pertisk.io` and Wave 1 kinds from [crd-design.md](./crd-design.md)
- [ ] Confirm MVP boots without CRDs (ConfigMap + node `podCIDR` + NetworkPolicy)

## Study tasks

- [ ] Read CNI spec ADD/DEL/CHECK/VERSION result JSON
- [ ] Read NovaNet architecture: agent vs dataplane vs CNI, pin paths, Geneve identity TLV
- [ ] Read Sarena CNI write-up: short-lived plugin + daemon, veth, IPAM HTTP
- [ ] Read Emerita workspace layout: userspace CNI, `no_std` eBPF, shared ABI crate
- [ ] Read Cilium datapath notes for endpoint maps and policy keys (design reference)
- [ ] List Linux capabilities the DaemonSet will need in lab vs later least-privilege

## Architecture tasks

- [ ] Write crate layout:
  - `pertisk-common` — map ABI, shared constants
  - `pertisk-ebpf` — kernel programs
  - `pertisk-agent` — node agent and Aya loader
  - `pertisk-cni` — CNI binary
  - `pertisk-api` — CRD types (implemented in Phase 12)
  - `pertiskctl` — CLI
- [ ] Draw packet path for same-node, overlay ingress, overlay egress, ClusterIP
- [ ] List eBPF maps for MVP: endpoints, node/tunnel, services, backends, policy, drop counters
- [ ] Define identity model for MVP (IP-based first, or label identity from the start)
- [ ] Define failure behavior: agent down during ADD, DEL of unknown container, duplicate ADD
- [ ] Write the MVP test matrix from [phase-plan.md](./phase-plan.md) into a lab checklist

## Out of scope (record explicitly)

- [ ] Dual-stack / IPv6 deferred to Phase 10 spike
- [ ] BGP, encryption, L7 policy, Gateway API deferred to Phase 11
- [ ] CRD implementation deferred to Phase 12; design is [crd-design.md](./crd-design.md)
- [ ] Windows nodes out of scope
- [ ] Multi-network / Multus out of scope for MVP

## Exit checklist

- [ ] Phase 0 decisions are written in this file or a short `docs/architecture.md`
- [ ] No open question blocks Phase 1
