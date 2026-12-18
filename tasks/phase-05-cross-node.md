# Phase 5 — Cross-node overlay

Pods on different nodes reach each other through Geneve or VXLAN.

**Depends on:** Phase 4  
**Exit:** two-node lab passes Pod-to-Pod ping and TCP; MTU is correct; overlay delete/recreate is safe.

## Node model

- [ ] Each node has a unique underlay IP and a Pod CIDR
- [ ] Static node list for this phase (Kubernetes Node watch is Phase 6)
- [ ] Create overlay device (Geneve or VXLAN per Phase 0)
- [ ] Set overlay MTU = underlay MTU − encap overhead
- [ ] Set Pod veth MTU to the overlay MTU

## Maps and programs

- [ ] Node map: remote Pod CIDR or remote Pod IP → underlay next hop
- [ ] Tunnel map / FDB equivalent so encap knows the remote VTEP
- [ ] `from_container`: dest on remote node → encap and redirect to overlay device
- [ ] Overlay ingress program: decap, lookup local endpoint, redirect to host veth
- [ ] Attach TC programs to the overlay device
- [ ] Handle overlay checksum and inner Ethernet as required by the chosen encap
- [ ] Generate or allow ICMP errors when MTU is exceeded (document current behavior)

## Control plane

- [ ] Agent creates the overlay device at startup if missing
- [ ] Agent programs local routes or eBPF-only forwarding; pick one model and stick to it
- [ ] Adding a remote node updates maps without restarting Pods
- [ ] Removing a remote node drops its CIDR from the maps

## Tests

- [ ] Two Linux netns “nodes” or two-node kind: Pod ping across nodes
- [ ] Cross-node TCP
- [ ] Ping with payload near MTU; no silent black hole
- [ ] Stop the remote agent; local node fails closed or retries as documented
- [ ] Restart local agent; cross-node ping recovers

## Exit checklist

- [ ] Cross-node ping and TCP pass
- [ ] MTU rule is documented and tested
- [ ] Overlay programs are pinned with the rest of the datapath
