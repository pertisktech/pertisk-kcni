# Operations

## Privilege and mounts

The DaemonSet is privileged with hostNetwork and runs as root. The agent needs host netns, bpffs, and the node CNI paths. Each mount exists for a reason:

| Mount | Why |
| --- | --- |
| `/sys/fs/bpf` | Pin programs, maps, and TC links across agent restart |
| `/opt/cni/bin` | Install `pertisk-cni` for kubelet |
| `/etc/cni/net.d` | Write the conflist so the node becomes Ready |
| `/run/pertisk-kcni` | Agent Unix socket for CNI and `pertiskctl` |
| `/var/lib/pertisk-kcni` | IPAM and peer state |
| `/var/run/netns`, `/run/netns` | Enter Pod netns on ADD/CHECK. `pertisk-cni` also passes the netns fd over the agent socket so ADD works when the runtime bind-mounts netns as `rprivate` |
| `/lib/modules` | Load `veth` / `geneve` if the node has not already |

Capabilities stay privileged for this lab. ADD still needs netlink, netns, and bpffs after attach, so the agent does not drop capabilities later. Least privilege (`CAP_BPF`, `CAP_NET_ADMIN`, maybe `CAP_SYS_ADMIN`) is a later tightening.

The agent socket is mode `0660` in a `0750` directory. Only root (kubelet and the DaemonSet) can call it.

## CNI

Supported spec versions: 0.3.1, 0.4.0, 1.0.0, 1.1.0. Helm writes a 1.1.0 conflist so kubelet can call STATUS and GC.

- ADD is idempotent: retry returns the same IP and reuses the veth.
- DEL is idempotent, including when the netns is already gone.
- CHECK fails if the host veth or endpoint map entry is missing.
- STATUS fails if the agent is not ready.
- GC deletes allocations that are not in `cni.dev/valid-attachments`.

## Policy compile errors

If a NetworkPolicy list/watch or map replace fails, the agent keeps the last good maps and increments `pertisk_policy_compile_failures_total`. It does not fail open to allow-all.

The endpoint map holds 16384 entries. ADD fails closed when the map is full. `/readyz` returns 503 when `/sys/fs/bpf` is not mounted as bpf.

## Masquerade

`config.masquerade` defaults to true. Pod TCP, UDP, and ICMP leaving `clusterCIDR` SNAT on host NIC egress to that interface IPv4. Replies reverse on the same NIC ingress. Set `PERTISK_MASQUERADE=0` to leave the Pod source address unchanged. Cluster east-west traffic stays on the overlay and is not SNATed. Destinations that are cluster node InternalIPs are also left unchanged, so NodePort and LoadBalancer replies keep the backend Pod address for reverse NAT. Host traffic and host replies destined to a remote Pod CIDR are encapsulated on that same NIC egress.

An ABI bump from v10 to v11 needs the pin-wipe procedure in [upgrade.md](./upgrade.md).

## Dual-stack

`config.ipv6.enabled` defaults to false. Enable it together with `config.clusterCIDRv6` on a cluster created with dual-stack Pod and Service CIDRs. The agent reads `Node.spec.podCIDRs`, allocates one IPv4 and one IPv6 address per Pod, and programs separate IPv6 maps. Pods get an IPv6 `/128` address and NDP the gateway; each host veth proxies that gateway. Overlay underlay stays IPv4. IPv6 masquerade and IPv6 single-stack are follow-ups. See [tasks/dual-stack-design.md](../tasks/dual-stack-design.md). Dual-stack lab: `./scripts/lab-kind-dual.sh`.

## LoadBalancer and L2 announcement

NodePort and LoadBalancer traffic is accepted on host NIC ingress. The datapath DNATs to a backend, SNATs the client source to the receiving node IP, and reverse-NATs the reply so the client still sees the VIP or NodePort. Remote backends return those replies over Geneve to the receiving node, because a raw overlay-source TCP SYN-ACK is not a reliable underlay path. `externalTrafficPolicy: Local` is ignored in this release and treated as Cluster.

`KcniLoadBalancerPool` supplies built-in VIPs. An already assigned `status.loadBalancer.ingress` IP is left unchanged. Overlapping pools are skipped. `config.l2Announcements` / `KcniCluster.spec.l2Announcements` enables ARP/NDP. One Lease per VIP (`kcni-l2-<namespace>-<service>-<family>` in `kube-system`) elects a leader. Only the current holder deletes a Lease that is no longer wanted, so a node excluded by `nodeSelector` cannot remove another node's VIP Lease. The leader adds the VIP as a local `/32` or `/128` on the announced interface so the kernel answers ARP/NDP, then sends gratuitous ARP or unsolicited NA. Reverse-path replies use that local VIP or the NodePort address as the source, so the agent enables `net.ipv4.conf.all.accept_local` and disables strict `rp_filter`. Overlay ingress and overlay-delivered host replies set `rp_filter=0` on `pertisk0`. Agent restart reacquires leases and restores those addresses. L2 lab: `./scripts/lab-kind-l2.sh`.
