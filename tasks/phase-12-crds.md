# Phase 12 — CRD support

Typed Kubernetes API for config, status, and later policy or IPAM extensions.

**Depends on:** Phase 8 for a working CNI. Wave 1 can start after Phase 6 if status-only CRDs are useful earlier; policy CRDs wait until Phase 8.  
**Design:** [crd-design.md](./crd-design.md)  
**Exit:** `kubectl get kc,kn,ke` shows live cluster, node, and endpoint state; agents apply `KcniCluster.spec`; MVP ConfigMap fallback still works.

## API crate and manifests

- [x] Add `pertisk-api` crate with `v1alpha1` types for Wave 1 kinds
- [x] Derive CRD schemas from those types
- [x] Generate YAML into `deploy/crds/`
- [x] Add printer columns and status subresources
- [x] Check in a default `KcniCluster` named `default`
- [x] Document install order: CRDs, then `KcniCluster`, then DaemonSet

## Wave 1 — `KcniCluster`

- [x] Agent watches `KcniCluster`
- [x] Apply `routingMode`, `tunnel`, `mtu`, `kubeProxyReplacement`, `policyEnforcement`, `masquerade`
- [x] Reject or ignore `routingMode: Native` until Phase 11
- [x] If `KcniCluster` is missing, fall back to the MVP ConfigMap
- [x] Single writer updates `KcniCluster.status` from `KcniNode` objects
- [x] Condition `ConfigAccepted` goes false on invalid spec; datapath keeps last good config

## Wave 1 — `KcniNode`

- [x] Agent creates or updates `KcniNode` named after the local node
- [x] Publish `podCIDR`, `internalIP`, overlay IP, endpoint count, attach state
- [x] Keep status able to grow `podCIDRs` / `internalIPs` in Phase 13
- [x] Set `DatapathReady` only when programs are attached and IPAM is loaded
- [x] On shutdown, mark not ready; GC deletes the object when the Node is gone

## Wave 1 — `KcniEndpoint`

- [x] On successful CNI ADD, create or update namespaced `KcniEndpoint` named after the Pod
- [x] Set owner reference to the Pod
- [x] Publish IP, node, MAC, host ifname, identity, policy mode
- [x] Keep status able to grow `podIPs` in Phase 13
- [x] On DEL or Pod delete, remove the endpoint object
- [x] Status write failure does not fail CNI ADD; retry in the background
- [ ] Measure API QPS on a lab with many Pods; record whether EndpointSlice is needed

## RBAC and safety

- [x] Agent ClusterRole for Wave 1 watches and status writes
- [x] Agent cannot edit `KcniCluster.spec`
- [x] Users can read status kinds
- [ ] Packet forwarding continues during a short API outage

## Validation

- [x] OpenAPI rejects bad CIDRs, enums, and MTU values
- [ ] Reject a second `KcniCluster` or a name other than `default`
- [ ] Add webhook or CEL when OpenAPI is not enough

## Operator (after Wave 1 works without it)

- [ ] `pertisk-operator` installs or upgrades DaemonSet from `KcniCluster`
- [ ] Operator owns cluster status aggregation and node/endpoint GC
- [ ] Extend the Phase 6 Helm chart: `crds/`, default `KcniCluster` from values, operator flag, extra RBAC
- [ ] Document that Helm does not upgrade files in `crds/`; apply CRD YAML before chart upgrade when schemas change

## Wave 2 — policy CRDs

- [x] Add `KcniNetworkPolicy` and `KcniClusterwideNetworkPolicy` types and CRDs
- [x] Watch them beside `NetworkPolicy`
- [x] Compile all three into one policy map set
- [x] Keep last good maps on compile error
- [x] Tests: namespaced CRD allow/deny; clusterwide default deny; mix with `NetworkPolicy`

## Wave 3 — IP pools (optional)

- [ ] Add `KcniIPPool` only if multi-pool IPAM is required
- [ ] Annotation `kcni.pertisk.tech/ip-pool` on Pod or Namespace
- [ ] Reject overlapping pool CIDRs
- [ ] Default pool still works with no annotation

## Wave 4 — later features

- [ ] Add BGP and egress gateway CRDs only with those datapaths
- [x] Add `KcniLoadBalancerPool` and `KcniL2AnnouncementPolicy` in Phase 14
- [ ] Keep overlay MVP working when those kinds are absent

## Tests

- [x] Install CRDs on kind; default `KcniCluster` accepted
- [x] Change `mtu` or `tunnel` in spec; agents observe the new generation
- [x] `kubectl get kn` shows both nodes Ready after CNI install
- [x] Create a Pod; matching `KcniEndpoint` appears with the Pod IP
- [x] Delete the Pod; `KcniEndpoint` disappears
- [x] Delete CRDs is not required for MVP fallback: ConfigMap-only install still forms a cluster
- [x] Agent restart republishes `KcniNode` and `KcniEndpoint` status

## Exit checklist

- [x] Wave 1 kinds are served at `kcni.pertisk.tech/v1alpha1`
- [x] Design doc matches the implemented fields
- [x] `pertiskctl` or kubectl can answer “is this node’s datapath ready?” and “what IP did this Pod get?”
