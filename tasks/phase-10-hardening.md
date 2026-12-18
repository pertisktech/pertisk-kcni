# Phase 10 — Hardening

Make restart, upgrade, and failure paths boring.

**Depends on:** Phase 8  
**Exit:** leak tests are clean; upgrade/restart runbooks exist. Dual-stack implementation is Phase 13.

## CNI completeness

- [x] ADD is idempotent under kubelet retry
- [x] DEL is idempotent when netns is already gone
- [x] CHECK fails when the veth or map entry is missing
- [x] CNI STATUS if the runtime asks for it
- [x] CNI GC using the valid attachment list, if targeting spec 1.1
- [x] Concurrent ADD of many Pods does not corrupt IPAM

## Lifecycle and upgrade

- [x] Pin ABI version in a map or file
- [x] Agent upgrade reuses pins when ABI is unchanged
- [x] ABI change: documented drain or rolling procedure; never silently misinterpret maps
- [x] DaemonSet rollout does not flap node Ready if pins keep forwarding
- [x] Resource requests/limits from lab measurements

## Failure and soak

- [x] Kill agent during ADD; kubelet retry succeeds
- [x] Fill IPAM; ADD fails with a clear CNI error; release recovers
- [x] Map full; endpoint insert fails closed
- [x] bpffs unmounted; agent readiness fails
- [x] Soak: create/delete Pods for a sustained period; no veth, IP, or map leak
- [x] Two-node soak with Service traffic and a standing NetworkPolicy

Map-full is fail-closed in code at 16384 entries (`endpoint map full`). The kind lab does not fill the map. bpffs readiness is `/readyz` checking that `/sys/fs/bpf` is a bpf mount; the lab does not unmount bpffs on a live node.

## Security

- [x] CNI socket permissions: only root/kubelet-equivalent can call
- [x] Drop unused capabilities after attach if feasible
- [x] No policy fail-open on compile error; keep last good maps and alert
- [x] Image runs as needed privilege only; document why each mount exists

Capabilities stay privileged: ADD still needs netlink, netns, and bpffs after attach. [docs/operations.md](../docs/operations.md) documents each mount.

## Dual-stack handoff

- [x] Confirm [dual-stack-design.md](./dual-stack-design.md) still matches the IPv4 ABI
- [x] Do not claim dual-stack support until Phase 13 tests exist

## Performance baseline

- [x] Record same-node and cross-node TCP throughput and ping latency on the lab NIC
- [x] Record agent RSS at idle and with N endpoints
- [x] Store numbers in docs; treat them as this lab’s baseline only

## Exit checklist

- [x] Leak and soak tests pass
- [x] Upgrade and restart runbooks are written
- [x] Dual-stack remains scheduled for Phase 13
- [x] Baseline performance numbers are recorded
