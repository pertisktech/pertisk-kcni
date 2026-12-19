# L2 announcement for LoadBalancer IPs

**Status:** committed post-MVP feature. Implementation is [phase-14-l2-lb.md](./phase-14-l2-lb.md).  
**Depends on:** kube-proxy replacement (Phase 7), CRDs (Phase 12). Dual-stack LoadBalancer IPs also need Phase 13.

Yes: `pertisk-kcni` announces LoadBalancer IPs on the local L2 network. One elected node answers ARP (IPv4) or NDP (IPv6) for each VIP. That node then load-balances to Service backends. This is the bare-metal / lab path when the LAN has no BGP.

BGP advertisement of LoadBalancer IPs stays a separate Phase 11 track. L2 and BGP can coexist later; they must not both claim the same VIP.

## Why L2

| Method | Client view | Failover |
| --- | --- | --- |
| NodePort | node IP + high port | client must pick another node |
| LoadBalancer + L2 | unique VIP per Service, any port | VIP moves to another node; clients keep the same IP |
| LoadBalancer + BGP | unique VIP, routed | better at scale; needs a BGP fabric |

L2 fits office, lab, and on-prem L2 segments. One node receives all traffic for a given VIP, so north-south scale is per-VIP, not per-cluster.

## Prerequisites

- `kubeProxyReplacement: true`
- Service datapath can accept traffic destined to the VIP on the node (NodePort/LoadBalancer hook from Phase 14)
- Nodes share an L2 segment on the announced interfaces
- Feature flag `l2Announcements.enabled`

`externalTrafficPolicy: Local` is rejected or ignored for L2-announced Services in v1, because the elected node may have no local backend.

## Address allocation

Two supported sources for `status.loadBalancer.ingress`:

1. **Built-in IPAM** from `KcniLoadBalancerPool` (default for this project)
2. **External allocator** (MetalLB or another controller) that only writes the Service status; this CNI still announces and forwards

Built-in pool example:

```yaml
apiVersion: kcni.pertisk.tech/v1alpha1
kind: KcniLoadBalancerPool
metadata:
  name: lan
spec:
  cidrs:
    - "192.168.10.200/29"
    - "fd00:10::200/120"
  serviceSelector: {}
  autoAssign: true
```

The operator or a leader-elected agent assigns a free IP from a matching pool, writes Service status, and releases the IP when the Service is deleted. Dual-stack Services may receive one VIP per family.

Optional integration with `pertisk-floating-lb` stays a later note if that project remains a separate allocator.

## Announcement policy

```yaml
apiVersion: kcni.pertisk.tech/v1alpha1
kind: KcniL2AnnouncementPolicy
metadata:
  name: lan
spec:
  serviceSelector: {}
  nodeSelector:
    matchExpressions:
      - key: node-role.kubernetes.io/control-plane
        operator: DoesNotExist
  interfaces:
    - "^eth[0-9]+"
  loadBalancerIPs: true
  externalIPs: false
```

| Field | Meaning |
| --- | --- |
| `serviceSelector` | Services to announce; empty selects all |
| `nodeSelector` | Nodes allowed to answer ARP/NDP |
| `interfaces` | Regex list of node interfaces; empty means all eligible host interfaces |
| `loadBalancerIPs` | Announce `status.loadBalancer.ingress` |
| `externalIPs` | Announce `spec.externalIPs` |

A Service is announced only when a policy selects it and `spec.loadBalancerClass` is empty or `kcni.pertisk.tech/l2`.

## Leader election

- One Kubernetes Lease per announced IP (or per Service IP family).
- Lease name pattern: `kcni-l2-<namespace>-<service>-<family>`
- Only nodes matching `nodeSelector` may hold the lease. A node that does not match must not delete another node's Lease.
- Lease holder answers ARP/NDP for that VIP with the chosen interface MAC.
- On acquire: send gratuitous ARP (IPv4) or unsolicited Neighbor Advertisement (IPv6).
- On node failure: lease expires, another node takes over and announces again.

All selected nodes still program the Service in eBPF so the new leader can forward immediately.

## Packet path

```
LAN client
  ARP/NDP who-has VIP?
    ← leader node MAC
  packet dst=VIP
    → leader node NIC
      → eBPF Service LB
        → backend Pod (same node or overlay)
```

The VIP is not assigned as a primary address on every node. Implementation assigns the VIP as a local `/32` (IPv4) or `/128` (IPv6) on the leader's announced interface. The kernel then answers ARP/NDP, and TC ingress on that NIC DNATs the VIP to a backend. Agent restart restores the address while the Lease is held.

Return traffic from backends uses the existing Service reverse path. After reverse NAT the reply source is the VIP or NodePort address, which is local on the node. The agent sets `net.ipv4.conf.all.accept_local=1` and `net.ipv4.conf.all.rp_filter=0` so the kernel forwards those replies. Masquerade does not rewrite replies destined to another node's InternalIP, because NodePort/LB SNAT makes remote backends answer that address. Those remote replies are encapsulated to the receiving node over Geneve so reverse NAT runs on the node that owns the client flow. Host replies destined to a remote Pod CIDR are also encapsulated on NIC egress, so ClusterIP and node-IP traffic that arrived over Geneve can return. Direct Server Return is out of scope for v1. IPv6 VIPs are added with `nodad` so the leader can answer NDP immediately.

## Dual-stack

When Phase 13 is done:

- IPv4 VIP → ARP
- IPv6 VIP → NDP
- A dual-stack LoadBalancer Service elects leaders per family (they may land on different nodes)

## Failure and limits

- One VIP maps to one Service in v1. Shared IPs are rejected.
- No ECMP across nodes on L2; failover is active/standby per VIP.
- If no node matches the policy, the Service stays pending announcement and a condition is set.
- Gratuitous ARP/NA is best-effort; clients with stale caches recover when the entry expires.

## CRDs (Wave 4, with this feature)

| Kind | Purpose |
| --- | --- |
| `KcniLoadBalancerPool` | VIP ranges for built-in IPAM |
| `KcniL2AnnouncementPolicy` | Which Services, nodes, and interfaces announce |

`KcniCluster.spec.l2Announcements` enables the feature.

## Tests

- Create a pool and L2 policy on a two-node lab LAN
- `Service` type LoadBalancer gets a VIP from the pool
- A client on the same L2 segment reaches the VIP
- Cordon or stop the leader agent/node; VIP moves and traffic recovers
- Dual-stack: IPv4 and IPv6 VIPs both answer when Phase 13 is enabled
- Delete the Service; ARP/NDP for that VIP stops and the pool IP is free

## Related docs

- [Phase 14 tasks](./phase-14-l2-lb.md)
- [Dual-stack design](./dual-stack-design.md)
- [CRD design](./crd-design.md)
