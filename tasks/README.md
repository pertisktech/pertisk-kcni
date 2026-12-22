# pertisk-kcni task index

Planning docs for a new lightweight Kubernetes CNI written in Rust, with an eBPF data plane loaded by Aya.

Start here:

1. [Summary](./summary.md) — feasibility, architecture, precedents, MVP scope
2. [Phase plan](./phase-plan.md) — ordered phases, exit criteria, dependency order
3. [Master task list](./task-list.md) — flat checklist across all phases
4. [CRD design](./crd-design.md) — `kcni.pertisk.tech` kinds, waves, and rules
5. [Dual-stack design](./dual-stack-design.md) — IPv4/IPv6 Pods and Services
6. [L2 LoadBalancer design](./l2-lb-design.md) — announce LoadBalancer IPs with ARP/NDP
7. [Helm install design](./helm-design.md) — chart layout, values, install, upgrade, uninstall
8. [Flow observability and admin UI design](./flow-ui-design.md) — Hubble/Kiali-style flows, service map, relay, UI
9. [Phase files](#phases) — executable task checklists

## How to use these files

- Work phases in order. Later phases assume the earlier exit criteria are met.
- Each phase file is a checklist. Mark items `[x]` as they land.
- Keep MVP inside Phases 0–8. Phases 9–15 are post-MVP.
- eBPF builds and packet tests must run on Linux. macOS is for editing and orchestration only.

## Phases

| Phase | File | Goal |
| --- | --- | --- |
| 0 | [phase-00-scope.md](./phase-00-scope.md) | Lock scope, kernel floor, and architecture decisions |
| 1 | [phase-01-toolchain.md](./phase-01-toolchain.md) | Cargo workspace, Aya toolchain, Linux/macOS build path |
| 2 | [phase-02-cni-plugin.md](./phase-02-cni-plugin.md) | CNI ADD/DEL/CHECK, netns, veth, local IPAM, same-node ping |
| 3 | [phase-03-ebpf-dataplane.md](./phase-03-ebpf-dataplane.md) | Load, attach, pin TC programs and endpoint maps |
| 4 | [phase-04-same-node.md](./phase-04-same-node.md) | eBPF forwarding between pods on one node |
| 5 | [phase-05-cross-node.md](./phase-05-cross-node.md) | Overlay (Geneve/VXLAN) and multi-node pod reachability |
| 6 | [phase-06-kubernetes.md](./phase-06-kubernetes.md) | Helm install, DaemonSet, node CIDR IPAM, watches, restart reconcile |
| 7 | [phase-07-services.md](./phase-07-services.md) | ClusterIP load balancing without kube-proxy |
| 8 | [phase-08-network-policy.md](./phase-08-network-policy.md) | L3/L4 Kubernetes NetworkPolicy |
| 9 | [phase-09-observability.md](./phase-09-observability.md) | Metrics, flow logs, CLI, health |
| 10 | [phase-10-hardening.md](./phase-10-hardening.md) | Upgrade, soak, failure tests |
| 11 | [phase-11-later.md](./phase-11-later.md) | BGP, encryption, operator, extra policy surfaces |
| 12 | [phase-12-crds.md](./phase-12-crds.md) | CRDs for cluster config, node status, endpoint status, later policy |
| 13 | [phase-13-dual-stack.md](./phase-13-dual-stack.md) | IPv4/IPv6 dual-stack Pods and Services |
| 14 | [phase-14-l2-lb.md](./phase-14-l2-lb.md) | LoadBalancer VIP allocation and L2 ARP/NDP announcement |
| 15 | [phase-15-release.md](./phase-15-release.md) | Docker image push and Helm chart publish |
| 16 | [phase-16-flow-ui.md](./phase-16-flow-ui.md) | Flow tracking, service map, and admin UI |

MVP is complete when Phases 0–8 exit criteria all pass on a two-node kind cluster.
