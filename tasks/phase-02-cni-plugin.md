# Phase 2 — CNI plugin and local networking

Prove kubelet plumbing with kernel routing before eBPF carries packets.

**Depends on:** Phase 1  
**Exit:** CNI ADD/DEL/CHECK works; two local Pods (or netns) can ping; a kind node can become Ready with this plugin and a temporary kernel datapath.

## CNI protocol

- [ ] Parse `CNI_COMMAND`, `CNI_CONTAINERID`, `CNI_NETNS`, `CNI_IFNAME`, `CNI_ARGS`, `CNI_PATH`
- [ ] Read network config from stdin; reject unsupported `cniVersion` with a clear error
- [ ] Implement VERSION
- [ ] Implement ADD and return IPs, interfaces, routes, DNS per spec
- [ ] Implement DEL and treat missing state as success (idempotent)
- [ ] Implement CHECK
- [ ] Write errors to stderr and non-zero exit; write result JSON only to stdout
- [ ] Chain `loopback` (and `portmap` if needed) via conflist
- [ ] Reject or document plugin chaining behavior from Phase 0

## Agent socket

- [ ] Agent listens on the Unix socket from Phase 0
- [ ] CNI ADD asks the agent to allocate IP and program the endpoint
- [ ] CNI DEL asks the agent to release IP and tear down the endpoint
- [ ] Timeouts: CNI must fail if the agent is down; kubelet will retry
- [ ] Serialize concurrent ADD/DEL for the same container ID

## Network namespace and veth

- [ ] Enter the Pod netns from `CNI_NETNS`
- [ ] Create a veth pair; host end stays in the node netns
- [ ] Move the Pod end into the Pod netns and rename to `CNI_IFNAME` (usually `eth0`)
- [ ] Set MTU on both ends
- [ ] Disable `rp_filter` on the host veth if required by the datapath
- [ ] Assign MAC addresses; bring links up
- [ ] Assign the Pod IP and default route inside the netns
- [ ] Use a point-to-point gateway or on-link route; document the choice
- [ ] On DEL: delete host veth (peer disappears), release IP, ignore already-gone netns

## IPAM (lab)

- [ ] Node-local allocator from a configured CIDR
- [ ] Persist allocations to disk (`container ID` + `ifname` → IP)
- [ ] Idempotent ADD returns the same IP
- [ ] Do not allocate network, broadcast, or gateway addresses
- [ ] Unit-test allocate, release, reload from disk, exhaustion

## Temporary kernel datapath

- [ ] Same-node: host routes or proxy ARP so Pods on one node ping
- [ ] Enable IPv4 forwarding on the node
- [ ] Document that this path is replaced in Phase 4

## Lab tests

- [ ] Manual CNI ADD/DEL against `ip netns add`
- [ ] Two netns ping each other
- [ ] kind (single node) with conflist installed; a test Pod becomes Running
- [ ] Delete the Pod; veth and IPAM entry are gone
- [ ] Repeat ADD after a failed ADD does not leak a veth

## Exit checklist

- [ ] CNI VERSION/ADD/DEL/CHECK pass in the netns lab
- [ ] Same-node ping works with the temporary kernel datapath
- [ ] DEL is idempotent and leak-free in the lab
