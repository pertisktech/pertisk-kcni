# Phase 13 — Dual-stack

IPv4/IPv6 Pod and Service networking.

**Depends on:** Phase 8 (IPv4 datapath, ClusterIP, policy). Phase 12 CRDs if status should publish both families.  
**Design:** [dual-stack-design.md](./dual-stack-design.md)  
**Exit:** dual-stack kind cluster; Pods have both addresses; ping/TCP works for both families on one node and across nodes; dual-stack ClusterIP works.

## Config and cluster

- [ ] Add `ipv4.enabled` and `ipv6.enabled` (ConfigMap, later `KcniCluster`)
- [ ] Expose the same flags in Helm values and `values.kind.yaml` dual-stack overlay
- [ ] Document kind/kubeadm dual-stack CIDRs and `--node-ip`
- [ ] Agent readiness fails when IPv6 is enabled and `Node.spec.podCIDRs` has no IPv6 block
- [ ] Keep IPv4-only as the default until this phase is enabled

## IPAM and CNI

- [ ] Read `Node.spec.podCIDRs`
- [ ] Allocate IPv4 and IPv6 from the matching node blocks
- [ ] Persist both addresses; idempotent ADD returns the same pair
- [ ] Configure both addresses and default routes in the Pod netns
- [ ] Ensure IPv6 link-local exists for NDP
- [ ] CNI result includes both IPs
- [ ] DEL releases both addresses

## eBPF maps and programs

- [ ] Add IPv6 endpoint, service, backend, conntrack, and policy maps
- [ ] Parse IPv6 and ICMPv6 with verifier-safe bounds checks
- [ ] Same-node redirect by IPv6
- [ ] Overlay carries inner IPv6; first cut uses IPv4 underlay
- [ ] Enforce MTU ≥ 1280 on the IPv6 path
- [ ] Count drops for unsupported extension headers

## Neighbor discovery

- [ ] NDP for IPv6 neighbors required by the chosen gateway model
- [ ] IPv4 ARP/static neigh path still works
- [ ] Document ptp vs L2 neighbor behavior for both families

## Services and policy

- [ ] Program ClusterIP from `spec.clusterIPs` / `ipFamilies`
- [ ] Dual-stack Service reachable on both ClusterIPs
- [ ] Conntrack keys include address family
- [ ] NetworkPolicy `ipBlock` compiles IPv6 CIDRs
- [ ] One identity covers both addresses of a Pod

## CRD status (if Phase 12 is done)

- [ ] `KcniCluster` accepts `clusterCIDRv6` and family flags
- [ ] `KcniNode` publishes `podCIDRs` and `internalIPs`
- [ ] `KcniEndpoint` publishes `podIPs`

## Tests

- [ ] Pod `status.podIPs` lists IPv4 and IPv6
- [ ] Same-node `ping` and `ping -6`
- [ ] Cross-node `ping` and `ping -6`
- [ ] Cross-node TCP over IPv6
- [ ] Dual-stack ClusterIP over IPv4 and IPv6
- [ ] IPv6 NetworkPolicy `ipBlock` allow/deny
- [ ] Agent restart; both families still work
- [ ] IPv4-only cluster still passes the MVP matrix

## Exit checklist

- [ ] Dual-stack design matches the implemented config keys
- [ ] Dual-stack test list is green
- [ ] IPv6 single-stack is either implemented or listed as a follow-up
