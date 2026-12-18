# Dual-stack design

**Status:** committed post-MVP feature. Implementation is [phase-13-dual-stack.md](./phase-13-dual-stack.md).  
**MVP:** IPv4 only (Phases 0–8).  
**Target:** Kubernetes IPv4/IPv6 dual-stack for Pods and Services.

Dual-stack is supported. The CNI must allocate, forward, load-balance, and police both families. A dual-stack Kubernetes API with a single-stack CNI leaves workloads single-stack.

## Cluster contract

Kubernetes dual-stack (GA since 1.23) requires:

| Component | Setting |
| --- | --- |
| kube-apiserver | `--service-cluster-ip-range=<IPv4>,<IPv6>` |
| kube-controller-manager | `--cluster-cidr=<IPv4>,<IPv6>` and matching service CIDRs |
| Node | `spec.podCIDRs` contains one IPv4 block and one IPv6 block |
| kubelet | `--node-ip=<IPv4>,<IPv6>` on bare metal |
| CNI | dual-stack IPAM, addressing, routing, overlay, Services, policy |

Dual-stack is enabled at cluster create time. This project does not convert a live single-stack cluster in place.

Default node masks: IPv4 `/24`, IPv6 `/64`, unless the cluster sets otherwise.

## Modes

| Mode | Pod addresses | When |
| --- | --- | --- |
| IPv4 single-stack | one IPv4 | MVP default |
| Dual-stack | one IPv4 and one IPv6 | Phase 13 |
| IPv6 single-stack | one IPv6 | after dual-stack works; same datapath with IPv4 disabled |

Config keys (ConfigMap, later `KcniCluster`):

- `ipv4.enabled` (default `true`)
- `ipv6.enabled` (default `false` until Phase 13)
- `clusterCIDR` / `clusterCIDRv6`

When `ipv6.enabled` is true, the agent waits for an IPv6 entry in `Node.spec.podCIDRs` and fails readiness if it is missing.

## IPAM and CNI

- Read `Node.spec.podCIDRs`, not only legacy `podCIDR`.
- Allocate one address per enabled family from the matching node block.
- Persist both allocations under the same container ID.
- CNI ADD returns both IPs in the result (`ips` array).
- Inside the Pod netns: assign both addresses, IPv4 default route, IPv6 default route, and the IPv6 link-local address the kernel needs for NDP.
- Idempotent ADD returns the same pair.
- DEL releases both addresses.

## Datapath

Keep IPv4 and IPv6 in separate maps so the MVP ABI can stay IPv4-only and Phase 13 adds v6 maps without rewriting v4 keys.

| Function | IPv4 (MVP) | IPv6 (Phase 13) |
| --- | --- | --- |
| Parse | Ethernet + IPv4 | Ethernet + IPv6, skip extension headers or drop unsupported ones with a counter |
| Endpoint map | Pod IPv4 → ifindex, MAC | Pod IPv6 → ifindex, MAC |
| Neighbor | ARP or static neigh | Pods use IPv6 `/128` and NDP the gateway; each host veth installs a proxy NDP entry for that gateway |
| Same-node | redirect by IPv4 | redirect by IPv6 |
| Overlay | inner IPv4 | inner IPv6; underlay may stay IPv4 in the first dual-stack cut |
| MTU | underlay minus encap | same rule; IPv6 minimum MTU is 1280 |
| ICMP | echo, errors | ICMPv6 echo, Packet Too Big, NDP |

First dual-stack overlay cut: inner dual-stack over IPv4 underlay. IPv6 underlay is a later option.

IPv6 programs must handle hop-by-hop and fragment headers safely. Unknown extension headers drop and count.

## Services

kube-proxy replacement must program both families:

- Watch `spec.clusterIPs` and `spec.ipFamilies`, not only `spec.clusterIP`.
- `SingleStack`, `PreferDualStack`, and `RequireDualStack` all work on a dual-stack cluster.
- ClusterIP, later NodePort and LoadBalancer, each get per-family maps or family-tagged keys.
- Conntrack keys include family, addresses, ports, and protocol.
- CoreDNS and `kubernetes.default` must answer on both ClusterIPs when the Service is dual-stack.

## NetworkPolicy

- `ipBlock.cidr` may be IPv4 or IPv6; compile into the matching family map.
- Selectors stay identity-based and apply to both families on the endpoint.
- A dual-stack Pod is one identity with two addresses.

## CRD status

After Phase 12 and Phase 13:

- `KcniCluster.spec.clusterCIDRv6`, `ipv4.enabled`, `ipv6.enabled`
- `KcniNode.status.podCIDRs`, `internalIPs`
- `KcniEndpoint.status.podIPs`

## Tests

On a dual-stack kind (or VM) cluster:

- Node `podCIDRs` has both families
- Pod `status.podIPs` has both families
- Same-node and cross-node `ping` and `ping -6`
- Dual-stack ClusterIP reached over IPv4 and IPv6
- NetworkPolicy `ipBlock` for an IPv6 CIDR
- Agent restart keeps both families reachable

## Related docs

- [Phase 13 tasks](./phase-13-dual-stack.md)
- [L2 LoadBalancer design](./l2-lb-design.md)
- [Phase plan](./phase-plan.md)
