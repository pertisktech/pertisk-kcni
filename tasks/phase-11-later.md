# Phase 11 — Later

Post-MVP product surface. Start only after Phase 10 soak is acceptable.

**Depends on:** Phase 10  
**Exit:** each started track has its own design note and tests. Unstarted tracks stay listed here.

## Native routing

Design note: [docs/bgp.md](../docs/bgp.md).

- [ ] Design BGP (or other) advertisement of Pod CIDRs
- [ ] Decide FRR sidecar vs a Rust BGP speaker
- [ ] Install learned routes into the datapath or kernel FIB
- [ ] Health-check BGP sessions
- [x] Keep overlay as a fallback mode

## Node exposure

- [ ] NodePort datapath is implemented in Phase 14 with LoadBalancer
- [ ] L2 announcement of LoadBalancer IPs is Phase 14; design is [l2-lb-design.md](./l2-lb-design.md)
- [ ] BGP advertisement of LoadBalancer IPs (alternative to L2; do not claim the same VIP by default)
- [ ] Optional: integration notes for `pertisk-floating-lb` if that stays a separate project

## Egress

Design note: [docs/egress.md](../docs/egress.md). Tests: `scripts/lab-netns.sh`, `scripts/lab-kind-helm.sh`.

- [x] Masquerade for Pod traffic leaving the cluster
- [ ] Egress gateway (optional)
- [x] SNAT source selection

## Encryption

Design note: [docs/encryption.md](../docs/encryption.md).

- [ ] Node-to-node encryption design (WireGuard or IPsec)
- [ ] Key rotation
- [ ] MTU impact

## Policy and API

- [ ] AdminNetworkPolicy if standard NetworkPolicy plus `KcniNetworkPolicy` is not enough
- [ ] FQDN egress (needs DNS awareness); express it on the policy CRDs from [crd-design.md](./crd-design.md)
- [ ] L7 is out of scope unless a proxy is added on purpose
- [ ] BGP, LoadBalancer pool, and egress CRDs from Wave 4 of the CRD design

## Operator and UX

- [ ] Operator upgrade hooks on the existing Helm chart
- [ ] Operator owns `KcniCluster` install and webhook once Phase 12 Wave 1 works
- [ ] Chart values for BGP, encryption, and egress when those features ship
- [ ] Richer UI only after CLI and metrics are stable

## Multi-cluster and extra CNI features

- [ ] Bandwidth limits
- [ ] Host firewall / host policies
- [ ] Multi-network / Multus compatibility notes
- [ ] IPv6 single-stack after Phase 13 dual-stack
- [ ] IPv6 overlay underlay after the first dual-stack cut

## Exit checklist

- [x] Each completed track has tests and docs
- [x] Overlay MVP path still works when later features are off
