# Egress masquerade

Phase 11 starts with SNAT for Pod traffic that leaves the cluster.

## Behavior

- Enabled by default (`config.masquerade: true`, `PERTISK_MASQUERADE=1`).
- SNAT runs on host NIC egress (`to_uplink`) after the kernel has forwarded the packet off the Pod veth. SNAT source is the IPv4 address of that egress interface. After SNAT, `to_uplink` encapsulates destinations that match a remote Pod CIDR so host-to-Pod traffic uses Geneve.
- Applies to TCP, UDP, and ICMP echo when the source is inside `clusterCIDR` and the destination is outside `clusterCIDR`.
- Does not SNAT Pod-to-Pod, ClusterIP (already DNATed to a backend), overlay, multicast, loopback, host-originated traffic, traffic to the egress interface address or node gateway, or traffic destined to a cluster node InternalIP.
- Original L4 port or ICMP identifier is kept when the reverse 5-tuple is free. Otherwise TCP/UDP picks a high port. ICMP collisions fail closed.
- Reverse path: `from_uplink` on host NIC ingress for replies destined to that interface IPv4. Host NICs are every interface except `lo`, `pertisk0`, `pertisk-host`, and `ptk*` veths.

## Config

| Key | Default | Meaning |
| --- | --- | --- |
| `PERTISK_MASQUERADE` | `1` | Enable SNAT for off-cluster Pod traffic |
| `PERTISK_CLUSTER_CIDR` | `10.244.0.0/16` in Kubernetes | Destinations inside this prefix are never masqueraded |

Helm writes both keys from `config.masquerade` and `config.clusterCIDR`.

## Out of this cut

Egress gateway, per-namespace SNAT pools, and IPv6 masquerade stay later work. Overlay remains the default cross-node path.
