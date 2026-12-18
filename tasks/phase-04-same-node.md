# Phase 4 — Same-node eBPF forwarding

Replace kernel same-node Pod forwarding with map-driven redirect on TC.

**Depends on:** Phase 3  
**Exit:** two Pods on one node ping and open TCP through eBPF; Pod delete removes the map entry and veth.

## Datapath

- [x] On ADD, insert endpoint: Pod IPv4 → ifindex, MAC, container ID
- [x] `from_container`: if dest IP is a local endpoint, rewrite L2 and `bpf_redirect` to the dest host veth
- [x] `to_container`: deliver to the Pod (redirect to Pod-side ifindex or allow stack as designed)
- [x] Handle ARP or use a static neighbor / no-ARP point-to-point design from Phase 2; document it
- [x] Forward ICMP echo and TCP; do not assume UDP-only tests
- [x] Increment drop counters with a reason code (unknown dest, parse error, redirect fail)
- [x] Leave non-local dest for Phase 5 (drop or pass to stack until overlay exists; pick one and document)

## Control plane

- [x] Agent updates maps only after veth is up and addressed
- [x] DEL removes map entry before or with veth delete; no stale redirect to a reused ifindex
- [x] Reconcile: on start, rebuild attachments and maps from IPAM state + live interfaces
- [x] Disable or remove the Phase 2 same-node kernel shortcut so tests prove eBPF is in path

## Tests

- [x] Same-node Pod ping
- [x] Same-node TCP (for example `nc` or a tiny HTTP server)
- [x] Packet counters move on the expected programs
- [x] Delete one Pod; the other cannot reach the old IP
- [x] Recreate a Pod; it may reuse an IP only after the old endpoint is fully gone
- [x] Agent restart; existing Pods still ping

## Exit checklist

- [x] Same-node traffic uses eBPF redirect
- [x] Counters and `pertiskctl`/logs show the endpoint map contents
- [x] DEL and restart tests pass
