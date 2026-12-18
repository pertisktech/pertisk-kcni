# Phase 8 — NetworkPolicy

Enforce standard Kubernetes NetworkPolicy at L3/L4. This is the last MVP phase.

**Depends on:** Phase 7  
**Exit:** allow/deny tests pass for ingress and egress; unselected Pods stay reachable; policy survives agent restart.

## Model

- [ ] Implement Kubernetes NetworkPolicy semantics: no policy means allow; selected Pods default-deny that direction
- [ ] Ingress rules: from namespaceSelector, podSelector, ipBlock, ports
- [ ] Egress rules: to selectors, ipBlock, ports
- [ ] Empty podSelector selects all Pods in the namespace
- [ ] Named ports resolve from the Pod spec
- [ ] Optional later: cluster-wide default deny flag; do not change default Kubernetes behavior in MVP

## Identity and compile

- [ ] Assign identity from namespace + labels (or compile IP-based rules first, then identity)
- [ ] Watch NetworkPolicy, Namespace, and Pod labels
- [ ] Compile policies into eBPF maps; document key layout
- [ ] Update maps so a partial compile cannot grant extra access; prefer double-buffer or atomic replace
- [ ] On policy delete, restore allow for Pods that are no longer selected

## Datapath

- [ ] Enforce on the receiving Pod for ingress and the sending Pod for egress (document hook points)
- [ ] Allow established/related return traffic via conntrack or equivalent
- [ ] Drop counter includes policy deny reason
- [ ] DNS egress: if egress default-deny is on, tests must allow kube-dns unless the test intends to block it

## Tests

- [ ] Default cluster: two Pods ping (no policies)
- [ ] Ingress deny from another namespace; allow from a labeled Pod
- [ ] Port-restricted allow (TCP 80 only)
- [ ] ipBlock allow and except
- [ ] Egress deny to a Service CIDR or Pod, then allow DNS + that destination
- [ ] Agent restart; policy still enforced
- [ ] Delete policy; traffic restored

## Exit checklist

- [ ] Ingress and egress policy tests pass on kind
- [ ] MVP matrix from [summary.md](./summary.md) is green
- [ ] Known gaps (SCTP, named-port edge cases, IPv6 `ipBlock` until Phase 13) are listed
