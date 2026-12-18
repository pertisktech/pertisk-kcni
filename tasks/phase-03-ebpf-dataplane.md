# Phase 3 — eBPF load, attach, and pin

The agent owns the datapath objects. Programs must survive CNI process exit.

**Depends on:** Phase 2  
**Exit:** TC programs attach to a host veth; maps and links pin under `/sys/fs/bpf/pertisk`; a loader restart can reattach or reuse pins safely.

## Program skeleton

- [x] Add TC classifier programs: `from_container` (host veth ingress) and `to_container` (host veth egress)
- [x] Parse Ethernet + IPv4 with verifier-safe bounds checks
- [x] Pass through (`TC_ACT_OK`) until Phase 4 forwarding lands
- [x] Add a drop/pass counter map
- [ ] Optional: `aya-log` for lab debugging; keep a release build without it

## Loader

- [x] Agent loads the eBPF object with Aya at startup
- [x] Create or open pin directory `/sys/fs/bpf/pertisk`
- [x] Pin maps that must survive restart (endpoints, counters; list the rest as they appear)
- [x] Attach programs to a given host interface
- [x] Prefer TCX if the kernel floor allows; otherwise clsact qdisc + TC
- [x] Record attachment by ifindex and container ID
- [x] Detach and unpin on endpoint delete
- [x] On agent start: adopt existing pins when the ABI version matches
- [x] On ABI mismatch: refuse to start or follow the documented upgrade path (full upgrade is Phase 10)

## Maps

- [x] Define endpoint map key/value in `pertisk-common` (IPv4, ifindex, MAC, flags)
- [x] Userspace insert/delete/lookup with tests against a live map (root/lab)
- [x] Document max entries and the behavior when the map is full

## Safety and debug

- [x] Fail startup if bpffs is missing
- [x] Fail attach with a readable error (verifier log if available)
- [x] `pertiskctl` or agent log prints program names, pin path, attached ifindexes
- [x] Confirm `bpftool prog show` / `bpftool map show` in the lab runbook

## Tests

- [x] Load and attach to a dummy veth on Linux
- [x] Kill the CNI binary; pins remain
- [x] Restart the agent; existing attachment still processes packets (pass-through)
- [x] Detach on endpoint delete; pin directory has no leftover link for that ifindex

## Exit checklist

- [x] Pass-through TC programs run on a lab veth
- [x] Pins survive CNI exit
- [x] Agent restart does not require recreating the Pod to keep the veth passing traffic
