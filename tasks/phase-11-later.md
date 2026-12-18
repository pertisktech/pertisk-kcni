# Phase 11 — Later

Post-MVP product surface. Start only after Phase 10 soak is acceptable.

**Depends on:** Phase 10  
**Exit:** each started track has its own design note and tests. Unstarted tracks stay listed here.

## Native routing

- [ ] Design BGP (or other) advertisement of Pod CIDRs
- [ ] Decide FRR sidecar vs a Rust BGP speaker
- [ ] Install learned routes into the datapath or kernel FIB
- [ ] Health-check BGP sessions
- [ ] Keep overlay as a fallback mode

## Node exposure

- [ ] NodePort
- [ ] LoadBalancer / external IP integration
- [ ] Optional: integration notes for `pertisk-floating-lb` if that stays a separate project

## Egress

- [ ] Masquerade for Pod traffic leaving the cluster
- [ ] Egress gateway (optional)
- [ ] SNAT source selection

## Encryption

- [ ] Node-to-node encryption design (WireGuard or IPsec)
- [ ] Key rotation
- [ ] MTU impact

## Policy and API

- [ ] AdminNetworkPolicy if standard NetworkPolicy plus `KcniNetworkPolicy` is not enough
- [ ] FQDN egress (needs DNS awareness); express it on the policy CRDs from [crd-design.md](./crd-design.md)
- [ ] L7 is out of scope unless a proxy is added on purpose
- [ ] BGP, LoadBalancer pool, and egress CRDs from Wave 4 of the CRD design

## Operator and UX

- [ ] Operator or Helm chart with upgrade hooks
- [ ] Operator owns `KcniCluster` install and webhook once Phase 12 Wave 1 works
- [ ] Richer UI only after CLI and metrics are stable

## Multi-cluster and extra CNI features

- [ ] Bandwidth limits
- [ ] Host firewall / host policies
- [ ] Multi-network / Multus compatibility notes
- [ ] IPv6 implementation if Phase 10 deferred it

## Exit checklist

- [ ] Each completed track has tests and docs
- [ ] Overlay MVP path still works when later features are off
