# Native routing (BGP)

Status: design only. Implementation is still open in [phase-11-later.md](../tasks/phase-11-later.md).

Overlay (Geneve) stays the default and the fallback. Native mode would advertise each node Pod CIDR to the underlay so remote nodes can route without encap.

Decisions still open:

- FRR sidecar versus a Rust BGP speaker. The rest of this repo is Rust; a speaker belongs in-process or as a second binary in the same image, not a second CNI.
- Learned routes must land in the kernel FIB or in the existing `ROUTES` map. Mixing both without a single owner will blackhole.
- Session health should affect `KcniNode` / agent readiness only after Phase 12 status exists.
- LoadBalancer VIP advertisement is a separate track from L2 announcement in Phase 14. The two must not claim the same VIP by default.

Do not set `routingMode: Native` until this datapath and its tests exist.
