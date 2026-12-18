# Phase 3 — eBPF load, attach, and pin

The agent owns the datapath objects. Programs must survive CNI process exit.

**Depends on:** Phase 2  
**Exit:** TC programs attach to a host veth; maps and links pin under `/sys/fs/bpf/pertisk`; a loader restart can reattach or reuse pins safely.

## Program skeleton

- [ ] Add TC classifier programs: `from_container` (host veth ingress) and `to_container` (host veth egress)
- [ ] Parse Ethernet + IPv4 with verifier-safe bounds checks
- [ ] Pass through (`TC_ACT_OK`) until Phase 4 forwarding lands
- [ ] Add a drop/pass counter map
- [ ] Optional: `aya-log` for lab debugging; keep a release build without it

## Loader

- [ ] Agent loads the eBPF object with Aya at startup
- [ ] Create or open pin directory `/sys/fs/bpf/pertisk`
- [ ] Pin maps that must survive restart (endpoints, counters; list the rest as they appear)
- [ ] Attach programs to a given host interface
- [ ] Prefer TCX if the kernel floor allows; otherwise clsact qdisc + TC
- [ ] Record attachment by ifindex and container ID
- [ ] Detach and unpin on endpoint delete
- [ ] On agent start: adopt existing pins when the ABI version matches
- [ ] On ABI mismatch: refuse to start or follow the documented upgrade path (full upgrade is Phase 10)

## Maps

- [ ] Define endpoint map key/value in `pertisk-common` (IPv4, ifindex, MAC, flags)
- [ ] Userspace insert/delete/lookup with tests against a live map (root/lab)
- [ ] Document max entries and the behavior when the map is full

## Safety and debug

- [ ] Fail startup if bpffs is missing
- [ ] Fail attach with a readable error (verifier log if available)
- [ ] `pertiskctl` or agent log prints program names, pin path, attached ifindexes
- [ ] Confirm `bpftool prog show` / `bpftool map show` in the lab runbook

## Tests

- [ ] Load and attach to a dummy veth on Linux
- [ ] Kill the CNI binary; pins remain
- [ ] Restart the agent; existing attachment still processes packets (pass-through)
- [ ] Detach on endpoint delete; pin directory has no leftover link for that ifindex

## Exit checklist

- [ ] Pass-through TC programs run on a lab veth
- [ ] Pins survive CNI exit
- [ ] Agent restart does not require recreating the Pod to keep the veth passing traffic
