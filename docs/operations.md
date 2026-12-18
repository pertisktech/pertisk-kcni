# Operations

## Privilege and mounts

The DaemonSet is privileged with hostNetwork. Each mount exists for a reason:

| Mount | Why |
| --- | --- |
| `/sys/fs/bpf` | Pin programs, maps, and TC links across agent restart |
| `/opt/cni/bin` | Install `pertisk-cni` for kubelet |
| `/etc/cni/net.d` | Write the conflist so the node becomes Ready |
| `/run/pertisk-kcni` | Agent Unix socket for CNI and `pertiskctl` |
| `/var/lib/pertisk-kcni` | IPAM and peer state |
| `/var/run/netns`, `/run/netns` | Enter Pod netns on ADD/CHECK |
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

`config.masquerade` defaults to true. Pod TCP, UDP, and ICMP leaving `clusterCIDR` SNAT on host NIC egress to that interface IPv4. Replies reverse on the same NIC ingress. Set `PERTISK_MASQUERADE=0` to leave the Pod source address unchanged. Cluster east-west traffic stays on the overlay and is not SNATed.

An ABI bump from v6 to v7 needs the pin-wipe procedure in [upgrade.md](./upgrade.md).

## Dual-stack

The live ABI is IPv4-only. Dual-stack design is in [tasks/dual-stack-design.md](../tasks/dual-stack-design.md). Implementation and tests are Phase 13. This release does not claim IPv6 Pod networking.
