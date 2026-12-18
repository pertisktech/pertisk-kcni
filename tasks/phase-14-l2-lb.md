# Phase 14 — LoadBalancer IPAM and L2 announcement

Make `Service` type LoadBalancer reachable on the local L2 network.

**Depends on:** Phase 7 (kube-proxy replacement), Phase 12 (CRDs). IPv6 VIPs also need Phase 13.  
**Design:** [l2-lb-design.md](./l2-lb-design.md)  
**Exit:** a LAN client reaches a LoadBalancer VIP; leader failover moves the VIP; deleting the Service frees the IP.

## NodePort / LoadBalancer datapath

- [ ] Accept NodePort traffic on the node and DNAT to backends
- [ ] Accept LoadBalancer VIP traffic on the node and DNAT to backends
- [ ] Honor Service ports and protocols already used by ClusterIP
- [ ] Program all nodes so a new L2 leader can forward immediately
- [ ] Reject or document `externalTrafficPolicy: Local` for L2 Services in v1

## Built-in VIP IPAM

- [ ] Add `KcniLoadBalancerPool` CRD
- [ ] Assign a free IPv4 VIP from a matching pool
- [ ] Write `status.loadBalancer.ingress`
- [ ] Release the VIP when the Service is deleted
- [ ] Reject overlapping pools
- [ ] Optional: honor an externally assigned LoadBalancer IP and skip built-in allocation
- [ ] Dual-stack Service: assign IPv6 VIP when Phase 13 and an IPv6 pool exist

## L2 policy and leases

- [ ] Add `KcniL2AnnouncementPolicy` CRD
- [ ] Enable with `KcniCluster.spec.l2Announcements` or ConfigMap flag
- [ ] Helm values `config.l2Announcements` and extra RBAC for Leases and Service status
- [ ] Select Services, nodes, and interfaces from the policy
- [ ] Create one Lease per announced VIP
- [ ] Only `nodeSelector` matches may hold the lease
- [ ] Lease holder answers ARP for IPv4 VIPs
- [ ] Lease holder answers NDP for IPv6 VIPs after Phase 13
- [ ] On leadership gain, send gratuitous ARP or unsolicited NA
- [ ] On leadership loss, stop answering for that VIP

## Interfaces and forwarding

- [ ] Attach the Service capture path to announced host interfaces
- [ ] Choose and document VIP catch method: local route vs eBPF on the NIC
- [ ] Agent restart restores leases, ARP/NDP responder, and datapath maps

## Tests

- [ ] LoadBalancer Service receives a VIP from `KcniLoadBalancerPool`
- [ ] Client on the same L2 segment connects to the VIP
- [ ] Two Services can use the same port on different VIPs
- [ ] Stop the leader; another node announces and traffic recovers
- [ ] Delete the Service; VIP is released and ARP/NDP stops
- [ ] Policy `nodeSelector` keeps control-plane nodes from announcing when configured
- [ ] Dual-stack VIPs work when Phase 13 is enabled

## Exit checklist

- [ ] L2 design matches CRD fields and lease names
- [ ] Failover test is green
- [ ] BGP advertisement remains optional and does not claim the same VIP in the default config
