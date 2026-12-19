# pertisk-kcni architecture

Locked decisions for implementation. Task checklists live under `tasks/`.

## Goal

A lightweight Kubernetes CNI in Rust with an Aya eBPF data plane.

MVP is IPv4, Geneve overlay, ClusterIP without kube-proxy, and Kubernetes NetworkPolicy. Dual-stack IPv4/IPv6 is Phase 13 and stays off until `ipv6.enabled`. L2 LoadBalancer announcement is Phase 14: VIP `/32` or `/128` on the elected leader, uplink DNAT/SNAT, per-VIP Leases, overlay return for remote backends, plus `accept_local` and loose `rp_filter` so reverse-path replies with a local VIP source can be forwarded. CRDs are Phase 12. Helm is the install path from Phase 6.

## Crate layout

| Crate | Role |
| --- | --- |
| `pertisk-common` | Constants, `#[repr(C)]` map ABI, config, IPAM |
| `pertisk-ebpf` | `no_std` TC programs for `bpfel-unknown-none` |
| `pertisk-agent` | Node agent: Unix socket, IPAM, netlink, later Aya loader |
| `pertisk-cni` | Short-lived CNI binary |
| `pertiskctl` | CLI |
| `pertisk-api` | `kcni.pertisk.tech/v1alpha1` types and validation |

## Runtime paths

| Item | Value |
| --- | --- |
| Pin root | `/sys/fs/bpf/pertisk` |
| Agent socket | `/run/pertisk-kcni/agent.sock` |
| IPAM state | `/var/lib/pertisk-kcni/ipam.json` |
| Node dummy / gateway | `pertisk-host` (holds the node gateway IP) |
| Overlay device | `pertisk0` |
| CNI bin | `/opt/cni/bin/pertisk-cni` |
| CNI conf | `/etc/cni/net.d/05-pertisk-kcni.conflist` |

## Names

Host veth name: `ptk` plus the first 12 hex chars of `SHA-256(containerID + ":" + ifname)`. Linux interface names are at most 15 bytes. Collisions retry by extending the hash slice; a remaining collision is an error.

## Kernel and CNI

- Kernel floor: Linux 5.15 with bpffs, veth, clsact TC, overlay/geneve modules. TCX is used when the kernel supports it.
- CNI spec: 1.1. CHECK, STATUS, and GC are implemented. Helm writes a 1.1.0 conflist.
- `pertisk-cni` talks to the agent over the Unix socket. The agent owns netlink, IPAM, and later eBPF.
- The Helm conflist chains `pertisk-cni` and `loopback`. The node image must already provide `loopback`. The plugin itself does not invoke other CNI binaries.
- Cluster install is Helm. The agent DaemonSet uses hostNetwork so it can start before Pods are Ready. From Phase 7, kube-proxy is off and the agent talks to `k8sServiceHost`:`k8sServicePort`.

## Addressing (MVP)

- Cluster mode IPAM source: `Node.spec.podCIDR` and, when IPv6 is enabled, `Node.spec.podCIDRs`
- Lab IPAM source: configured CIDR, default `10.244.0.0/24`
- Reserve network, gateway (`.1`), and broadcast addresses
- Pod address uses the node CIDR prefix, with a default route via the gateway on `pertisk-host`
- Same-node Pod traffic is redirected by TC on the host veth. Host `/32` routes stay for kubelet-to-Pod delivery. Unknown destinations inside the node CIDR are dropped so kernel forwarding is not the Pod-to-Pod path. Pods ARP for the gateway on `pertisk-host`. Dual-stack Pods get an IPv6 `/128` address, a `/128` route to the IPv6 gateway, and a default route via that gateway. Each host veth proxies NDP for the IPv6 gateway.
- MTU: overlay and Pod MTU default to underlay MTU minus 50, capped by the overlay device maximum. `PERTISK_MTU` may set a smaller value. Oversized packets with DF set are dropped; the datapath does not emit ICMP Fragmentation Needed yet.

## Identity

Forwarding keys endpoints by IPv4, and by IPv6 when dual-stack is enabled. Phase 8 compiles Kubernetes NetworkPolicy to IP and port map keys. A later identity hash of namespace plus labels can replace those keys without changing the hook points. One Pod identity covers both addresses. IPv6 maps sit beside the IPv4 ABI.

## Packet paths

Same-node (Phase 4): Pod → host veth TC (`from_container`) → endpoint map → rewrite dest MAC → `bpf_redirect_peer` to the dest host veth peer (dest Pod `eth0`).

Overlay egress (Phase 5): Pod → host veth TC → remote CIDR LPM → `bpf_skb_set_tunnel_key` → redirect to Geneve `pertisk0`. Kernel Geneve encaps with VNI 42.

Overlay ingress (Phase 5): kernel Geneve decap on `pertisk0` → `from_overlay` → rewrite dest MAC, set `PACKET_HOST`, then `bpf_redirect_peer` to the local Pod. The overlay dest MAC is the source node veth, so the skb arrives as `PACKET_OTHERHOST` and the Pod IP stack would otherwise drop it.

ClusterIP (Phase 7): Pod → host veth TC DNAT from the service/backend maps → backend Pod. `CT_FWD` keeps the backend stable for a connection. The reply path looks up `CT_REV` and SNATs the source back to the ClusterIP. Hairpin (a backend Pod using its own Service) also SNATs to the node gateway. Headless Services are skipped. Node-local backend preference is omitted.

NetworkPolicy (Phase 8): after reverse NAT, `from_container` enforces egress for the sending Pod. Ingress is enforced on `from_container` after Service DNAT, on `from_overlay` before local redirect, and on `to_container` for host-to-Pod traffic. `bpf_redirect_peer` skips the destination host veth, so ingress cannot rely on `to_container` alone. A Pod with no matching policy stays allowed. A selected Pod defaults to deny in that direction. Allows are exact Pod IP keys plus LPM entries for `ipBlock` after `except` subtraction. Named ports resolve from the destination Pod spec. Egress to a ClusterIP is allowed when a rule allows a backend Pod of that Service, using the Service port. Established replies match `POLICY_CT`. Map replace is fail-closed: enforce selected Pods, insert new allows, then delete stale allows and unselect. Map ABI is v11 (`SERVICES`, `BACKENDS`, `CT_FWD`, `CT_REV`, policy maps, `POLICY_ALLOW`, `EVENTS`, `MASQ_FWD`, `MASQ_REV`, `IFACE_ADDR`, `IFACE_ADDR6`, `NODE_IP`, `NODE_IP6`, plus IPv6 maps).

Observability (Phase 9): the agent serves `/healthz`, `/readyz`, and Prometheus `/metrics` on port 9962. Drop samples go to the `EVENTS` ring buffer; userspace keeps the last 128 events and accepts at most 50 per second. `pertiskctl` dumps status, endpoints, maps, policy, and drops over the Unix socket.

Pods reach kube-apiserver through the `kubernetes` ClusterIP. The agent cannot use that ClusterIP at startup, so Helm sets `KUBERNETES_SERVICE_HOST`/`PORT` to a real API endpoint when kube-proxy replacement is on.

Forwarding is eBPF-only: same-node redirect, overlay encap for remote CIDRs, drop for unknown local dests. Destinations outside the cluster CIDR pass to the stack. With masquerade on (the default), `to_uplink` on host NIC egress SNATs those packets to that interface IPv4 and records the flow in `MASQ_FWD`/`MASQ_REV`. `from_uplink` on host NIC ingress reverses the mapping so replies return to the Pod. Cluster Pod, Service, overlay, and node InternalIP traffic is not masqueraded. NodePort and LoadBalancer traffic is DNATed on uplink ingress, then SNATed to the node IP so backends reply to the receiving node. Remote backends encapsulate that reply to the receiving node InternalIP; overlay ingress reverse-NATs it and passes the client destination to the stack. Reverse NAT restores the VIP or NodePort and the original client address. Map ABI is v11 (`IFACE_ADDR`, `IFACE_ADDR6`, `NODE_IP`, `NODE_IP6`, `MASQ_FWD`, `MASQ_REV`, IPv6 maps). Remote peers are programmed from Node watches in Kubernetes mode, or with `pertiskctl peer add` in the lab, and stored in `peers.json`. The agent also installs a kernel route for each remote Pod CIDR via the peer InternalIP so host traffic is steered onto the NIC. `to_uplink` then encapsulates destinations in a remote Pod CIDR over Geneve, including host replies to Pods that reached this node through the overlay. ADD fails if the endpoint map (16384 entries) is full. If the remote agent is down, pinned overlay programs keep forwarding. Removing a peer makes that CIDR fail closed.

## Failure behavior

| Event | Behavior |
| --- | --- |
| Agent down during ADD | CNI fails; kubelet retries |
| Duplicate ADD | Return the existing IP; do not create a second veth |
| DEL of unknown container | Success (idempotent) |
| DEL with netns already gone | Success; still release IP and host veth if present |
| IPAM exhausted | ADD fails with a clear CNI error |

## Capabilities (lab)

DaemonSet runs privileged with hostNetwork. Required mounts: `/sys/fs/bpf`, `/opt/cni/bin`, `/etc/cni/net.d`, `/run/pertisk-kcni`, `/var/lib/pertisk-kcni`, `/var/run/netns`, and `/lib/modules`. The agent mounts bpffs if `/sys/fs/bpf` is not already a bpf filesystem. Kernel modules: `veth`, `geneve`, BPF. Later least-privilege target: `CAP_BPF`, `CAP_NET_ADMIN`, `CAP_SYS_ADMIN` only if netns setns requires it, plus bpffs and CNI mounts.

## Registries

- Image: `registry.tools.thaidevops.co/pertisk-tech/pertisk-kcni`
- Chart repo: `https://charts.tools.thaidevops.co`

## Out of scope for MVP

BGP, encryption, L7, Gateway API, Windows, Multus.
