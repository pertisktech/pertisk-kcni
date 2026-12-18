# Phase 4 — Same-node eBPF forwarding

Replace kernel same-node Pod forwarding with map-driven redirect on TC.

**Depends on:** Phase 3  
**Exit:** two Pods on one node ping and open TCP through eBPF; Pod delete removes the map entry and veth.

## Datapath

- [ ] On ADD, insert endpoint: Pod IPv4 → ifindex, MAC, container ID
- [ ] `from_container`: if dest IP is a local endpoint, rewrite L2 and `bpf_redirect` to the dest host veth
- [ ] `to_container`: deliver to the Pod (redirect to Pod-side ifindex or allow stack as designed)
- [ ] Handle ARP or use a static neighbor / no-ARP point-to-point design from Phase 2; document it
- [ ] Forward ICMP echo and TCP; do not assume UDP-only tests
- [ ] Increment drop counters with a reason code (unknown dest, parse error, redirect fail)
- [ ] Leave non-local dest for Phase 5 (drop or pass to stack until overlay exists; pick one and document)

## Control plane

- [ ] Agent updates maps only after veth is up and addressed
- [ ] DEL removes map entry before or with veth delete; no stale redirect to a reused ifindex
- [ ] Reconcile: on start, rebuild attachments and maps from IPAM state + live interfaces
- [ ] Disable or remove the Phase 2 same-node kernel shortcut so tests prove eBPF is in path

## Tests

- [ ] Same-node Pod ping
- [ ] Same-node TCP (for example `nc` or a tiny HTTP server)
- [ ] Packet counters move on the expected programs
- [ ] Delete one Pod; the other cannot reach the old IP
- [ ] Recreate a Pod; it may reuse an IP only after the old endpoint is fully gone
- [ ] Agent restart; existing Pods still ping

## Exit checklist

- [ ] Same-node traffic uses eBPF redirect
- [ ] Counters and `pertiskctl`/logs show the endpoint map contents
- [ ] DEL and restart tests pass
