# Phase 5 — Cross-node overlay

Pods on different nodes reach each other through Geneve or VXLAN.

**Depends on:** Phase 4  
**Exit:** two-node lab passes Pod-to-Pod ping and TCP; MTU is correct; overlay delete/recreate is safe.

## Node model

- [x] Each node has a unique underlay IP and a Pod CIDR
- [x] Static node list for this phase (Kubernetes Node watch is Phase 6)
- [x] Create overlay device (Geneve or VXLAN per Phase 0)
- [x] Set overlay MTU = underlay MTU − encap overhead
- [x] Set Pod veth MTU to the overlay MTU

## Maps and programs

- [x] Node map: remote Pod CIDR or remote Pod IP → underlay next hop
- [x] Tunnel map / FDB equivalent so encap knows the remote VTEP
- [x] `from_container`: dest on remote node → encap and redirect to overlay device
- [x] Overlay ingress program: decap, lookup local endpoint, redirect to host veth
- [x] Attach TC programs to the overlay device
- [x] Handle overlay checksum and inner Ethernet as required by the chosen encap
- [x] Generate or allow ICMP errors when MTU is exceeded (document current behavior)

## Control plane

- [x] Agent creates the overlay device at startup if missing
- [x] Agent programs local routes or eBPF-only forwarding; pick one model and stick to it
- [x] Adding a remote node updates maps without restarting Pods
- [x] Removing a remote node drops its CIDR from the maps

## Tests

- [x] Two Linux netns “nodes” or two-node kind: Pod ping across nodes
- [x] Cross-node TCP
- [x] Ping with payload near MTU; no silent black hole
- [x] Stop the remote agent; local node fails closed or retries as documented
- [x] Restart local agent; cross-node ping recovers

## Exit checklist

- [x] Cross-node ping and TCP pass
- [x] MTU rule is documented and tested
- [x] Overlay programs are pinned with the rest of the datapath
