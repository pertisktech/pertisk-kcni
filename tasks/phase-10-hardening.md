# Phase 10 — Hardening

Make restart, upgrade, and failure paths boring.

**Depends on:** Phase 8  
**Exit:** leak tests are clean; upgrade/restart runbooks exist. Dual-stack implementation is Phase 13.

## CNI completeness

- [ ] ADD is idempotent under kubelet retry
- [ ] DEL is idempotent when netns is already gone
- [ ] CHECK fails when the veth or map entry is missing
- [ ] CNI STATUS if the runtime asks for it
- [ ] CNI GC using the valid attachment list, if targeting spec 1.1
- [ ] Concurrent ADD of many Pods does not corrupt IPAM

## Lifecycle and upgrade

- [ ] Pin ABI version in a map or file
- [ ] Agent upgrade reuses pins when ABI is unchanged
- [ ] ABI change: documented drain or rolling procedure; never silently misinterpret maps
- [ ] DaemonSet rollout does not flap node Ready if pins keep forwarding
- [ ] Resource requests/limits from lab measurements

## Failure and soak

- [ ] Kill agent during ADD; kubelet retry succeeds
- [ ] Fill IPAM; ADD fails with a clear CNI error; release recovers
- [ ] Map full; endpoint insert fails closed
- [ ] bpffs unmounted; agent readiness fails
- [ ] Soak: create/delete Pods for a sustained period; no veth, IP, or map leak
- [ ] Two-node soak with Service traffic and a standing NetworkPolicy

## Security

- [ ] CNI socket permissions: only root/kubelet-equivalent can call
- [ ] Drop unused capabilities after attach if feasible
- [ ] No policy fail-open on compile error; keep last good maps and alert
- [ ] Image runs as needed privilege only; document why each mount exists

## Dual-stack handoff

- [ ] Confirm [dual-stack-design.md](./dual-stack-design.md) still matches the IPv4 ABI
- [ ] Do not claim dual-stack support until Phase 13 tests exist

## Performance baseline

- [ ] Record same-node and cross-node TCP throughput and ping latency on the lab NIC
- [ ] Record agent RSS at idle and with N endpoints
- [ ] Store numbers in docs; treat them as this lab’s baseline only

## Exit checklist

- [ ] Leak and soak tests pass
- [ ] Upgrade and restart runbooks are written
- [ ] Dual-stack remains scheduled for Phase 13
- [ ] Baseline performance numbers are recorded
