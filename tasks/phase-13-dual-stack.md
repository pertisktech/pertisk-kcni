# Phase 13 — Dual-stack

IPv4/IPv6 Pod and Service networking.

**Depends on:** Phase 8 (IPv4 datapath, ClusterIP, policy). Phase 12 CRDs if status should publish both families.  
**Design:** [dual-stack-design.md](./dual-stack-design.md)  
**Exit:** dual-stack kind cluster; Pods have both addresses; ping/TCP works for both families on one node and across nodes; dual-stack ClusterIP works.

## Config and cluster

- [x] Add `ipv4.enabled` and `ipv6.enabled` (ConfigMap, later `KcniCluster`)
- [x] Expose the same flags in Helm values and `values.kind.yaml` dual-stack overlay
- [x] Document kind/kubeadm dual-stack CIDRs and `--node-ip`
- [x] Agent readiness fails when IPv6 is enabled and `Node.spec.podCIDRs` has no IPv6 block
- [x] Keep IPv4-only as the default until this phase is enabled

## IPAM and CNI

- [x] Read `Node.spec.podCIDRs`
- [x] Allocate IPv4 and IPv6 from the matching node blocks
- [x] Persist both addresses; idempotent ADD returns the same pair
- [x] Configure both addresses and default routes in the Pod netns
- [x] Ensure IPv6 link-local exists for NDP
- [x] CNI result includes both IPs
- [x] DEL releases both addresses

## eBPF maps and programs

- [x] Add IPv6 endpoint, service, backend, conntrack, and policy maps
- [x] Parse IPv6 and ICMPv6 with verifier-safe bounds checks
- [x] Same-node redirect by IPv6
- [x] Overlay carries inner IPv6; first cut uses IPv4 underlay
- [x] Enforce MTU ≥ 1280 on the IPv6 path
- [x] Count drops for unsupported extension headers

## Neighbor discovery

- [x] NDP for IPv6 neighbors required by the chosen gateway model
- [x] IPv4 ARP/static neigh path still works
- [x] Document ptp vs L2 neighbor behavior for both families

## Services and policy

- [x] Program ClusterIP from `spec.clusterIPs` / `ipFamilies`
- [x] Dual-stack Service reachable on both ClusterIPs
- [x] Conntrack keys include address family
- [x] NetworkPolicy `ipBlock` compiles IPv6 CIDRs
- [x] One identity covers both addresses of a Pod

## CRD status (if Phase 12 is done)

- [x] `KcniCluster` accepts `clusterCIDRv6` and family flags
- [x] `KcniNode` publishes `podCIDRs` and `internalIPs`
- [x] `KcniEndpoint` publishes `podIPs`

## Tests

- [x] Pod `status.podIPs` lists IPv4 and IPv6
- [x] Same-node `ping` and `ping -6`
- [x] Cross-node `ping` and `ping -6`
- [x] Cross-node TCP over IPv6
- [x] Dual-stack ClusterIP over IPv4 and IPv6
- [x] IPv6 NetworkPolicy `ipBlock` allow/deny
- [x] Agent restart; both families still work
- [x] IPv4-only cluster still passes the MVP matrix

## Exit checklist

- [x] Dual-stack design matches the implemented config keys
- [x] Dual-stack test list is green
- [x] IPv6 single-stack is either implemented or listed as a follow-up
