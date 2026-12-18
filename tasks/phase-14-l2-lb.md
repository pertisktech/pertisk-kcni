# Phase 14 — LoadBalancer IPAM and L2 announcement

Make `Service` type LoadBalancer reachable on the local L2 network.

**Depends on:** Phase 7 (kube-proxy replacement), Phase 12 (CRDs). IPv6 VIPs also need Phase 13.  
**Design:** [l2-lb-design.md](./l2-lb-design.md)  
**Exit:** a LAN client reaches a LoadBalancer VIP; leader failover moves the VIP; deleting the Service frees the IP.

## NodePort / LoadBalancer datapath

- [x] Accept NodePort traffic on the node and DNAT to backends
- [x] Accept LoadBalancer VIP traffic on the node and DNAT to backends
- [x] Honor Service ports and protocols already used by ClusterIP
- [x] Program all nodes so a new L2 leader can forward immediately
- [x] Reject or document `externalTrafficPolicy: Local` for L2 Services in v1

## Built-in VIP IPAM

- [x] Add `KcniLoadBalancerPool` CRD
- [x] Assign a free IPv4 VIP from a matching pool
- [x] Write `status.loadBalancer.ingress`
- [x] Release the VIP when the Service is deleted
- [x] Reject overlapping pools
- [x] Optional: honor an externally assigned LoadBalancer IP and skip built-in allocation
- [x] Dual-stack Service: assign IPv6 VIP when Phase 13 and an IPv6 pool exist

## L2 policy and leases

- [x] Add `KcniL2AnnouncementPolicy` CRD
- [x] Enable with `KcniCluster.spec.l2Announcements` or ConfigMap flag
- [x] Helm values `config.l2Announcements` and extra RBAC for Leases and Service status
- [x] Select Services, nodes, and interfaces from the policy
- [x] Create one Lease per announced VIP
- [x] Only `nodeSelector` matches may hold the lease
- [x] Lease holder answers ARP for IPv4 VIPs
- [x] Lease holder answers NDP for IPv6 VIPs after Phase 13
- [x] On leadership gain, send gratuitous ARP or unsolicited NA
- [x] On leadership loss, stop answering for that VIP

## Interfaces and forwarding

- [x] Attach the Service capture path to announced host interfaces
- [x] Choose and document VIP catch method: local route vs eBPF on the NIC
- [x] Agent restart restores leases, ARP/NDP responder, and datapath maps

## Tests

- [x] LoadBalancer Service receives a VIP from `KcniLoadBalancerPool`
- [x] Client on the same L2 segment connects to the VIP
- [x] Two Services can use the same port on different VIPs
- [x] Stop the leader; another node announces and traffic recovers
- [x] Delete the Service; VIP is released and ARP/NDP stops
- [x] Policy `nodeSelector` keeps control-plane nodes from announcing when configured
- [x] Dual-stack VIPs work when Phase 13 is enabled

## Exit checklist

- [x] L2 design matches CRD fields and lease names
- [x] Failover test is green
- [x] BGP advertisement remains optional and does not claim the same VIP in the default config
