# CRD design

**Status:** Wave 1 and Wave 2 implemented. Remaining waves are [phase-12-crds.md](./phase-12-crds.md).  
**API group:** `kcni.pertisk.tech`  
**First version:** `v1alpha1`

Kubernetes CRDs are a supported control-plane API for `pertisk-kcni`. The datapath stays in eBPF. CRDs hold cluster intent and published status so operators can use `kubectl` instead of node-local files.

MVP (Phases 0–8) still boots from a ConfigMap, `Node.spec.podCIDR`, and standard `NetworkPolicy`. CRDs land after that path is green. Phase 0 records the API group and kind list so later watches and RBAC do not need a redesign.

## Why CRDs

| Need | Native object today | CRD role |
| --- | --- | --- |
| Cluster datapath config | ConfigMap | `KcniCluster` becomes the typed source of truth |
| Per-node health and IPAM view | logs, `pertiskctl` | `KcniNode` status |
| Per-pod IP, identity, policy state | logs, `pertiskctl` | `KcniEndpoint` status |
| L3/L4 policy | `NetworkPolicy` | Keep `NetworkPolicy`; add CRDs only for rules it cannot express |
| Extra IP pools | none in MVP | `KcniIPPool` when multi-pool IPAM is required |
| Dual-stack cluster CIDRs | ConfigMap in Phase 13 | `KcniCluster` IPv6 fields and dual-stack status |
| BGP, egress, LB pools, L2 announce | Phases 11 and 14 | Add kinds with those features |

Cilium’s catalog is the existence proof, not the copy target. NovaNet’s `NovaNetCluster` shows a small cluster CRD is enough to start. sart’s `AddressPool` shows CRD IPAM when node `podCIDR` is not the allocator.

## Design rules

1. Standard Kubernetes APIs stay primary: `Node`, `Pod`, `Service`, `EndpointSlice`, `NetworkPolicy`.
2. CRDs add typed config, status, and features those APIs cannot express.
3. Spec is user or operator intent. Status is written only by `pertisk-agent` or `pertisk-operator`.
4. Start at `v1alpha1`. Promote to `v1beta1` after field names survive one upgrade.
5. Keep the first CRD set small. Add a kind only when a feature needs it.
6. Per-pod objects are status, not the packet path. The agent must keep forwarding if the API server is briefly unreachable.
7. Validate with OpenAPI on the CRD. Add a validating webhook only for cross-field rules OpenAPI cannot express (CIDR overlap, singleton cluster object).

## Components

```
kubectl / Helm
    │
    ▼
KcniCluster, KcniNetworkPolicy, …     intent
    │
    ▼
pertisk-operator (optional at first)  install, upgrade, webhook, GC
    │
    ▼
pertisk-agent (DaemonSet)             watch CRDs + native objects
    ├── write KcniNode / KcniEndpoint status
    └── program eBPF maps
```

Until the operator exists, Helm or raw manifests install CRDs and the DaemonSet. Each agent watches `KcniCluster` and writes its own `KcniNode`. A leader-elected agent or the operator writes cluster-level status.

## Kind catalog

### Wave 1 — config and status (first CRD release)

| Kind | Scope | Short name | Writer | Purpose |
| --- | --- | --- | --- | --- |
| `KcniCluster` | Cluster | `kc` | User / Helm | Cluster-wide CNI config |
| `KcniNode` | Cluster | `kn` | Agent | Per-node datapath and IPAM status |
| `KcniEndpoint` | Namespaced | `ke` | Agent on the Pod’s node | Per-pod networking status |

Wave 1 is the minimum useful CRD support.

### Wave 2 — policy extensions

| Kind | Scope | Short name | Purpose |
| --- | --- | --- | --- |
| `KcniNetworkPolicy` | Namespaced | `knp` | Namespaced rules beyond `NetworkPolicy` |
| `KcniClusterwideNetworkPolicy` | Cluster | `kcnp` | Cluster-wide and host-facing rules |

`NetworkPolicy` remains supported. Both sources compile into the same policy maps.

### Wave 3 — IPAM pools (only if needed)

| Kind | Scope | Short name | Purpose |
| --- | --- | --- | --- |
| `KcniIPPool` | Cluster | `kip` | Named Pod CIDR pools |

MVP IPAM stays on `Node.spec.podCIDR`. Add `KcniIPPool` when namespaces or Pods must draw from different pools.

### Wave 4 — Phase 11 features

| Kind | Scope | Ships with |
| --- | --- | --- |
| `KcniBGPPeer` | Cluster | Native routing |
| `KcniBGPAdvertisement` | Cluster | Prefix advertisement |
| `KcniLoadBalancerPool` | Cluster | LoadBalancer IPAM (Phase 14) |
| `KcniL2AnnouncementPolicy` | Cluster | L2 ARP/NDP announcement of VIPs (Phase 14) |
| `KcniEgressGatewayPolicy` | Cluster | Egress gateway / SNAT |

Do not create Wave 4 CRDs before the matching datapath exists.

### Intentionally omitted at first

| Kind others use | Reason to wait |
| --- | --- |
| Identity CRD (`CiliumIdentity`) | Prefer a deterministic label hash so every node derives the same ID without a cluster allocator |
| EndpointSlice CRD | Add only if `KcniEndpoint` load on the API server is measured as too high |
| Envoy / L7 / Gateway class CRDs | L7 is out of scope until a proxy is an explicit goal |
| Per-node config CRD | `KcniNode.spec` can carry overrides later |

## `KcniCluster`

Singleton. Name must be `default`. A second object is rejected.

```yaml
apiVersion: kcni.pertisk.tech/v1alpha1
kind: KcniCluster
metadata:
  name: default
spec:
  clusterCIDR: "10.244.0.0/16"
  clusterCIDRv6: ""             # set in Phase 13, e.g. "fd00:244::/48"
  ipv4:
    enabled: true
  ipv6:
    enabled: false              # true in Phase 13 dual-stack
  nodeCIDRMaskSize: 24
  nodeCIDRMaskSizeIPv6: 64
  routingMode: Overlay          # Overlay | Native
  tunnel: Geneve                # Geneve | VXLAN; ignored when routingMode=Native
  mtu: 0                        # 0 = auto; otherwise 1280–9000
  kubeProxyReplacement: true
  l2Announcements: false        # true in Phase 14
  policyEnforcement: Default    # Default | Always | Never
  masquerade: true
status:
  observedGeneration: 1
  readyNodes: 2
  desiredNodes: 2
  conditions:
    - type: Ready
      status: "True"
      reason: AllAgentsReady
```

### Spec fields

| Field | Type | Default | Notes |
| --- | --- | --- | --- |
| `clusterCIDR` | CIDR | required | Must match cluster Pod CIDR in node-`podCIDR` mode |
| `clusterCIDRv6` | CIDR | empty | Required when `ipv6.enabled` is true |
| `ipv4.enabled` | bool | `true` | MVP family |
| `ipv6.enabled` | bool | `false` | Phase 13 |
| `nodeCIDRMaskSize` | int | `24` | Expected IPv4 node slice |
| `nodeCIDRMaskSizeIPv6` | int | `64` | Expected IPv6 node slice |
| `routingMode` | enum | `Overlay` | `Native` is invalid until Phase 11 |
| `tunnel` | enum | `Geneve` | Overlay only |
| `mtu` | int | `0` | `0` means auto from underlay |
| `kubeProxyReplacement` | bool | `true` | Matches Phase 7 |
| `l2Announcements` | bool | `false` | Phase 14 |
| `policyEnforcement` | enum | `Default` | `Default` = Kubernetes semantics |
| `masquerade` | bool | `true` | SNAT datapath is Phase 11; Helm already exposes the value |

### Status fields

| Field | Meaning |
| --- | --- |
| `observedGeneration` | Last spec generation the control plane applied |
| `readyNodes` / `desiredNodes` | Agents reporting datapath ready |
| `conditions` | `Ready`, `Degraded`, `ConfigAccepted` |

Agents read spec. They do not each write `KcniCluster.status`. One writer (operator or elected agent) aggregates `KcniNode` status.

## `KcniNode`

Name equals the Kubernetes node name.

```yaml
apiVersion: kcni.pertisk.tech/v1alpha1
kind: KcniNode
metadata:
  name: kind-worker
spec:
  # reserved for per-node overrides; empty in Wave 1
  mtu: null
status:
  podCIDR: "10.244.1.0/24"
  podCIDRs:
    - "10.244.1.0/24"
  internalIP: "172.18.0.3"
  internalIPs:
    - "172.18.0.3"
  overlayIP: "172.18.0.3"
  endpointCount: 12
  programsAttached: true
  conditions:
    - type: DatapathReady
      status: "True"
```

The agent creates the object if missing, owns `status`, and deletes it when the node is gone (operator GC is the backup).

## `KcniEndpoint`

Namespaced. Name equals the Pod name. Owner reference points at the Pod so deletion follows the Pod.

```yaml
apiVersion: kcni.pertisk.tech/v1alpha1
kind: KcniEndpoint
metadata:
  name: web-7d9f8c
  namespace: default
status:
  podIP: "10.244.1.17"
  podIPs:
    - "10.244.1.17"
  node: kind-worker
  mac: "0a:58:0a:f4:01:11"
  hostIfName: "ptk0123abcd"
  identity: 4217
  policy:
    ingress: Disabled    # Disabled | Enabled
    egress: Disabled
  conditions:
    - type: Ready
      status: "True"
```

`KcniEndpoint` is observational. Packet forwarding uses local maps and the IPAM store. If status writes fail, the Pod stays networked and the agent retries.

Scale note: one object per Pod is acceptable for lab and small clusters. If API QPS becomes a problem, add `KcniEndpointSlice` and stop creating per-pod objects by default.

## `KcniNetworkPolicy` and `KcniClusterwideNetworkPolicy`

Wave 2. Use these when `NetworkPolicy` is not enough:

- cluster-wide selection
- default-deny for the whole cluster
- CIDR groups reused by name (can be added as fields or a later `KcniCIDRGroup`)
- FQDN egress (needs DNS; Phase 11)

Keep the rule shape close to `NetworkPolicy` so the compiler has one internal model:

```yaml
apiVersion: kcni.pertisk.tech/v1alpha1
kind: KcniNetworkPolicy
metadata:
  name: api-allow
  namespace: prod
spec:
  endpointSelector:
    matchLabels:
      app: api
  ingress:
    - fromEndpoints:
        - matchLabels:
            app: web
      toPorts:
        - protocol: TCP
          port: 8080
  egress:
    - toCIDR:
        - "10.0.0.0/8"
      toPorts:
        - protocol: TCP
          port: 443
```

Compilation order:

1. Collect `NetworkPolicy` + `KcniNetworkPolicy` + `KcniClusterwideNetworkPolicy`
2. Resolve selectors to identities or IPs
3. Atomically replace policy maps
4. On compile error, keep the last good maps and set a `Degraded` condition

`policyEnforcement: Default` on `KcniCluster` preserves Kubernetes behavior: no policy means allow. `Always` means default deny for selected or all endpoints, depending on the field docs written at implementation time. Do not enable `Always` in MVP.

## `KcniLoadBalancerPool` and `KcniL2AnnouncementPolicy`

Phase 14. Pool CIDRs may be IPv4, IPv6, or both. The L2 policy selects Services, nodes, and interfaces. Full examples: [l2-lb-design.md](./l2-lb-design.md).

## `KcniIPPool`

Wave 3. Example:

```yaml
apiVersion: kcni.pertisk.tech/v1alpha1
kind: KcniIPPool
metadata:
  name: default
spec:
  cidrs:
    - "10.244.0.0/16"
  autoAssign: true
  namespaceSelector: {}
```

Pods or namespaces select a non-default pool with annotation `kcni.pertisk.tech/ip-pool`. Overlapping CIDRs are rejected. Until this kind exists, `Node.spec.podCIDR` remains the only allocator.

## Identity

Wave 1 status may publish `identity` as an integer. Allocation rule for v1alpha1:

- Identity = stable hash of sorted security labels plus namespace
- Reserved IDs: `0` unknown, `1` host, `2` world, `3` cluster
- No `KcniIdentity` CRD unless hash collisions or sequential IDs become a real requirement

## Config migration

| Stage | Source of truth |
| --- | --- |
| Phases 6–8 MVP | ConfigMap + node `podCIDR` |
| Wave 1 | `KcniCluster.spec`; ConfigMap kept as fallback for one release |
| After fallback removal | `KcniCluster` only |

The agent accepts ConfigMap when `KcniCluster` is absent so kind bring-up still works before CRDs are installed.

## RBAC

| Subject | Wave 1 rights |
| --- | --- |
| `pertisk-agent` | get/list/watch `KcniCluster`; get/list/watch/create/update/patch `KcniNode`; same for `KcniEndpoint` in all namespaces; update status subresources |
| `pertisk-operator` | full control of CRDs it owns; DaemonSet/ConfigMap install; webhook config |
| Users | create/update `KcniCluster` and policy CRDs; get/list status kinds |

Agents must not update `KcniCluster.spec`.

## Validation

OpenAPI:

- CIDR and IP formats
- enum values
- `mtu` `0` or `1280–9000`
- required fields

Webhook or CEL (when operator exists):

- `KcniCluster` name is `default`
- `routingMode: Native` rejected until BGP/native path ships
- `KcniIPPool` CIDRs do not overlap
- policy ports in range; `endPort >= port`

## Versioning and compatibility

- CRD YAML is generated from Rust types (`kube-derive` / `schemars`)
- Unknown fields are rejected (`x-kubernetes-preserve-unknown-fields: false`) unless a deliberate exception is documented
- Status is a subresource
- Printer columns: `KcniCluster` Ready; `KcniNode` PodCIDR and DatapathReady; `KcniEndpoint` IP and Ready
- Conversion webhook is out of scope until a second served version exists

## Crate and manifest layout

```
crates/pertisk-api/          # Rust types for kcni.pertisk.tech/v1alpha1
deploy/crds/                 # generated CRD YAML
deploy/manifests/            # default KcniCluster
```

`pertisk-agent` depends on `pertisk-api`. `pertiskctl get endpoints` may read `KcniEndpoint` when the API is up, and fall back to the local agent socket when it is not.

## Implementation order

1. Freeze this design in Phase 0 (API group + kind list).
2. Ship MVP without requiring CRDs.
3. Wave 1 CRDs + agent watches/status.
4. Operator, webhook, Helm ownership of `KcniCluster`.
5. Wave 2 policy CRDs.
6. Wave 3–4 with the matching features.
7. Phase 13 fills dual-stack fields on Wave 1 kinds.
8. Phase 14 adds `KcniLoadBalancerPool` and `KcniL2AnnouncementPolicy`.

## Related docs

- [Phase 12 tasks](./phase-12-crds.md)
- [Dual-stack design](./dual-stack-design.md)
- [L2 LoadBalancer design](./l2-lb-design.md)
- [Phase plan](./phase-plan.md)
- [Summary](./summary.md)
