# Summary: building a new Kubernetes CNI

**Project:** `pertisk-kcni`  
**Goal:** a lightweight Kubernetes CNI with a Rust control plane and an eBPF data plane written with Aya.

## Verdict

A custom Rust + eBPF CNI is technically feasible. The CNI contract is a short-lived binary. The datapath is TC/TCX and cgroup eBPF programs. The hard work is the long-lived node agent: IPAM, veth lifecycle, map programming, Kubernetes watches, Service load balancing, NetworkPolicy, restart reconcile, and observability.

Aya is the right Rust eBPF stack. Kernel programs and the userspace loader can both be Rust. Nightly, `rust-src`, and `bpf-linker` are required to compile `no_std` programs for `bpfel-unknown-none`.

The Rust CNI ecosystem is still early. NovaNet is the closest production-shaped reference. Sarena, Emerita, sart, and cradle-rs show that a pure-Rust CNI path exists, mostly at experimental or educational maturity. Cilium remains the lower-risk choice when the only requirement is production pod networking. A custom stack is justified when the goal is control of the datapath and a Rust technology stack.

## Why Rust + eBPF

| Property | Why it matters for a CNI |
| --- | --- |
| No GC pause | Node agents and dataplane loaders stay latency-stable under watch churn |
| Low memory | DaemonSet on every node; RSS budget is a first-class constraint |
| Aya | Load, attach, map updates, ring buffers, and pin paths from Rust |
| eBPF on TC/cgroup | Packet forwarding and policy without iptables chains or a per-packet userspace hop |
| CNI binary is short-lived | kubelet starts the plugin, waits, and exits; state must live in the agent |

Published microbenchmarks comparing C+libbpf and Go+cilium/ebpf, and unofficial calico-rs vs kube-router numbers, are directional only. Measure this project on kind and a real NIC before treating any external figure as a target.

## Precedent projects

| Project | Role | Notes for this repo |
| --- | --- | --- |
| [NovaNet](https://github.com/azrtydxb/novanet) | Closest production-shaped eBPF CNI | Rust/Aya dataplane, Go agent/CNI. Study pin paths, Geneve identity TLV, L4 LB, restart survival |
| [Sarena](https://github.com/erwin-kok/sarena) | Pure Rust educational dataplane + CNI | Aya, rscni-plugin, daemon + CNI split, kind install flow |
| [Emerita](https://github.com/redhat-et/emerita) | Lightweight experimental CNI | Aya `sock_ops`/`sk_msg` local redirect; not a production design |
| [sart](https://github.com/terassyi/sart) | Experimental Rust CNI + BGP LB | IPAM and AddressPool ideas; BGP-first |
| [cradle-rs](https://github.com/cradle-rs/cradle-rs) | Rust CNI with routing-oriented dataplane | CNI 1.1, node-local IPAM, kube-proxy-free kind e2e |
| [rscni](https://github.com/terassyi/rscni) | CNI plugin library | Trait-based CNI protocol plumbing |
| Cilium | Production reference datapath | Study maps, identity, policy compilation; do not fork |

## Recommended architecture

Follow a three-layer split. Keep every layer in Rust so map types, the agent, and the CNI binary share one workspace.

```
kubelet
  └── CNI binary (pertisk-cni)          short-lived ADD/DEL/CHECK
        └── Unix socket → node agent (pertisk-agent)
              ├── IPAM, identity, policy compile, K8s watches
              └── eBPF loader (Aya)
                    ├── pin maps/programs under /sys/fs/bpf/pertisk
                    └── TC/TCX on pod veth + tunnel iface; cgroup for Services
```

| Component | Binary / crate | Responsibility |
| --- | --- | --- |
| CNI plugin | `pertisk-cni` | CNI spec 1.1, netns enter, veth create, IP/route, call agent |
| Node agent | `pertisk-agent` | DaemonSet, IPAM, watch, policy, Service, reconcile, metrics, CRD status |
| eBPF programs | `pertisk-ebpf` | `no_std` TC classifiers, later cgroup connect/sendmsg |
| Shared ABI | `pertisk-common` | `#[repr(C)]` map keys/values used by kernel and userspace |
| API types | `pertisk-api` | `kcni.pertisk.tech/v1alpha1` CRD types |
| CLI | `pertiskctl` | endpoints, maps, flows, policy, health |

MVP datapath:

1. Same-node pod-to-pod forwarding in eBPF
2. Cross-node overlay with Geneve or VXLAN
3. ClusterIP without kube-proxy
4. Standard Kubernetes NetworkPolicy (ingress/egress, L3/L4)

Out of MVP: BGP/OSPF, encryption, Gateway API, L7, Hubble-class UI, operator lifecycle.

Cluster install from Phase 6 uses Helm chart `deploy/helm/pertisk-kcni`. Design: [helm-design.md](./helm-design.md).

Published artifacts (Phase 15):

- Image: `registry.tools.thaidevops.co/pertisk-tech/pertisk-kcni`
- Chart: [https://charts.tools.thaidevops.co](https://charts.tools.thaidevops.co) (`pertisk/pertisk-kcni`)

Committed after MVP:

- Dual-stack IPv4/IPv6 for Pods and Services — [dual-stack-design.md](./dual-stack-design.md)
- LoadBalancer VIPs announced on L2 (ARP/NDP) — [l2-lb-design.md](./l2-lb-design.md)
- CRDs at `kcni.pertisk.tech` — [crd-design.md](./crd-design.md)

MVP still boots IPv4-only from ConfigMap, node `podCIDR`, and standard NetworkPolicy.

## Must-have toolchain

- Rust stable for userspace, nightly + `rust-src` for eBPF
- `bpf-linker`
- Linux build (native or Docker). macOS cannot load eBPF
- `CAP_BPF` / `CAP_NET_ADMIN` (or equivalent privileged DaemonSet in lab)
- bpffs mounted at `/sys/fs/bpf`
- kind (or a Linux VM) for cluster tests
- `kube-rs`, netlink crates, `rtnetlink`/`neli`, `nix`
- CRD types generated into `deploy/crds/` after MVP

## Hard engineering problems

These consume more time than writing the first TC program:

1. **Pin and lifecycle.** Programs and maps under `/sys/fs/bpf/pertisk` must survive CNI process exit and agent restart. Existing pods must keep forwarding while the agent reloads.
2. **Kubernetes reconcile.** Node `podCIDR`, Pod/EndpointSlice/NetworkPolicy watches, and CNI GC must converge after crashes and missed events.
3. **Service datapath.** ClusterIP needs DNAT (or socket-level redirect), reverse NAT, and hairpin. This is a second datapath, not a small add-on.
4. **Policy compile.** Labels become identities; identities become map keys. Updates must be atomic enough that a partial write cannot open a hole or drop a valid flow.
5. **Debug story.** Aya logging, verifier errors, and map dumps are weaker than the Cilium/libbpf tool surface. Invest in `pertiskctl` early.
6. **MTU, checksums, GSO, ICMP errors.** Overlay and redirect paths fail in subtle ways if the first eBPF programs ignore these.

## MVP definition

Done when a two-node kind cluster with this CNI and `kubeProxyMode: none` shows:

- Nodes Ready, CoreDNS Ready
- Same-node and cross-node Pod ping and TCP
- ClusterIP Service reachable from a Pod
- NetworkPolicy deny/allow for a simple ingress rule
- Agent restart leaves existing Pods reachable
- CNI DEL leaves no leaked veth, IP, or pinned endpoint

## Risk posture

| Choice | Consequence |
| --- | --- |
| Build custom | Full control, long path, must own lifecycle and e2e |
| Study NovaNet/Sarena/Cilium | Faster datapath design; still write original code |
| Ship Cilium instead | Production networking sooner; no custom Rust CNI |

This repo proceeds with the custom Rust stack. Keep the first cluster lab single-stack IPv4, overlay, and ClusterIP-only until Phase 8 is green. Dual-stack and L2 LoadBalancer announcement follow in Phases 13 and 14. Install the cluster CNI with Helm.

## Related docs

- [Phase plan](./phase-plan.md)
- [CRD design](./crd-design.md)
- [Dual-stack design](./dual-stack-design.md)
- [L2 LoadBalancer design](./l2-lb-design.md)
- [Helm install design](./helm-design.md)
- [Phase 15 release](./phase-15-release.md)
- [Task index](./README.md)
