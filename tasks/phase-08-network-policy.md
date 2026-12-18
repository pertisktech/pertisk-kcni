# Phase 8 — NetworkPolicy

Enforce standard Kubernetes NetworkPolicy at L3/L4. This is the last MVP phase.

**Depends on:** Phase 7  
**Exit:** allow/deny tests pass for ingress and egress; unselected Pods stay reachable; policy survives agent restart.

## Model

- [x] Implement Kubernetes NetworkPolicy semantics: no policy means allow; selected Pods default-deny that direction
- [x] Ingress rules: from namespaceSelector, podSelector, ipBlock, ports
- [x] Egress rules: to selectors, ipBlock, ports
- [x] Empty podSelector selects all Pods in the namespace
- [x] Named ports resolve from the Pod spec
- [ ] Optional later: cluster-wide default deny flag; do not change default Kubernetes behavior in MVP

## Identity and compile

- [x] Assign identity from namespace + labels (or compile IP-based rules first, then identity)
- [x] Watch NetworkPolicy, Namespace, and Pod labels
- [x] Compile policies into eBPF maps; document key layout
- [x] Update maps so a partial compile cannot grant extra access; prefer double-buffer or atomic replace
- [x] On policy delete, restore allow for Pods that are no longer selected

## Datapath

- [x] Enforce on the receiving Pod for ingress and the sending Pod for egress (document hook points)
- [x] Allow established/related return traffic via conntrack or equivalent
- [x] Drop counter includes policy deny reason
- [x] DNS egress: if egress default-deny is on, tests must allow kube-dns unless the test intends to block it

## Tests

- [x] Default cluster: two Pods ping (no policies)
- [x] Ingress deny from another namespace; allow from a labeled Pod
- [x] Port-restricted allow (TCP 80 only)
- [x] ipBlock allow and except
- [x] Egress deny to a Service CIDR or Pod, then allow DNS + that destination
- [x] Agent restart; policy still enforced
- [x] Delete policy; traffic restored

## Exit checklist

- [x] Ingress and egress policy tests pass on kind
- [x] MVP matrix from [summary.md](./summary.md) is green
- [x] Known gaps (SCTP, named-port edge cases, IPv6 `ipBlock` until Phase 13) are listed

## Map keys (ABI v5)

- `POLICY_EP`: local Pod IPv4 → ingress/egress enforce flags
- `POLICY_IN` / `POLICY_EG`: `{owner, peer, port, proto}` allow; port 0 and proto 0 are wildcards
- `POLICY_CIDR_IN` / `POLICY_CIDR_EG`: LPM `{owner, addr}` with prefix `32 + CIDR length`
- `POLICY_PORT`: `{rule_id, port, proto}` for CIDR rules that restrict ports
- `POLICY_CT`: 5-tuple of allowed flows and their replies

Ingress cannot rely only on `to_container`: `bpf_redirect_peer` delivers to the destination Pod without traversing the destination host veth. Ingress is also checked on `from_container` after Service DNAT and on `from_overlay` before local redirect.

## Known gaps

- SCTP is not enforced
- Named ports that do not exist on the destination Pod match nothing
- IPv6 `ipBlock` waits for Phase 13
- Identity-based keys are deferred; MVP compiles IP rules
- Cluster-wide default deny is not enabled
