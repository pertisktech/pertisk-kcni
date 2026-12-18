# Phase 2 — CNI plugin and local networking

Prove kubelet plumbing with kernel routing before eBPF carries packets.

**Depends on:** Phase 1  
**Exit:** CNI ADD/DEL/CHECK works; two local Pods (or netns) can ping; a kind node can become Ready with this plugin and a temporary kernel datapath.

## CNI protocol

- [x] Parse `CNI_COMMAND`, `CNI_CONTAINERID`, `CNI_NETNS`, `CNI_IFNAME`, `CNI_ARGS`, `CNI_PATH`
- [x] Read network config from stdin; reject unsupported `cniVersion` with a clear error
- [x] Implement VERSION
- [x] Implement ADD and return IPs, interfaces, routes, DNS per spec
- [x] Implement DEL and treat missing state as success (idempotent)
- [x] Implement CHECK
- [x] Write errors to stderr and non-zero exit; write result JSON only to stdout
- [x] Chain `loopback` (and `portmap` if needed) via conflist
- [x] Reject or document plugin chaining behavior from Phase 0

## Agent socket

- [x] Agent listens on the Unix socket from Phase 0
- [x] CNI ADD asks the agent to allocate IP and program the endpoint
- [x] CNI DEL asks the agent to release IP and tear down the endpoint
- [x] Timeouts: CNI must fail if the agent is down; kubelet will retry
- [x] Serialize concurrent ADD/DEL for the same container ID

## Network namespace and veth

- [x] Enter the Pod netns from `CNI_NETNS`
- [x] Create a veth pair; host end stays in the node netns
- [x] Move the Pod end into the Pod netns and rename to `CNI_IFNAME` (usually `eth0`)
- [x] Set MTU on both ends
- [x] Disable `rp_filter` on the host veth if required by the datapath
- [x] Assign MAC addresses; bring links up
- [x] Assign the Pod IP and default route inside the netns
- [x] Use a point-to-point gateway or on-link route; document the choice
- [x] On DEL: delete host veth (peer disappears), release IP, ignore already-gone netns

## IPAM (lab)

- [x] Node-local allocator from a configured CIDR
- [x] Persist allocations to disk (`container ID` + `ifname` → IP)
- [x] Idempotent ADD returns the same IP
- [x] Do not allocate network, broadcast, or gateway addresses
- [x] Unit-test allocate, release, reload from disk, exhaustion

## Temporary kernel datapath

- [x] Same-node: host routes or proxy ARP so Pods on one node ping
- [x] Enable IPv4 forwarding on the node
- [x] Document that this path is replaced in Phase 4

## Lab tests

- [x] Manual CNI ADD/DEL against `ip netns add`
- [x] Two netns ping each other
- [x] kind (single node) with conflist installed; a test Pod becomes Running
- [x] Delete the Pod; veth and IPAM entry are gone
- [x] Repeat ADD after a failed ADD does not leak a veth

## Exit checklist

- [x] CNI VERSION/ADD/DEL/CHECK pass in the netns lab
- [x] Same-node ping works with the temporary kernel datapath
- [x] DEL is idempotent and leak-free in the lab
