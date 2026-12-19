# CRDs

Phase 12 publishes `kcni.pertisk.tech/v1alpha1`.

## Install order

1. Apply CRDs from `deploy/crds/` (Helm also installs the chart `crds/` directory on first install).
2. Create `KcniCluster/default`.
3. Install or upgrade the DaemonSet.

Helm does not upgrade files in `crds/`. When a schema changes, apply `deploy/crds/` before `helm upgrade`.

ConfigMap fallback: `helm install --skip-crds --set crds.createCluster=false`. The agent uses ConfigMap and `Node.spec.podCIDR` when `KcniCluster` is absent.

## Wave 1

| Kind | Short name | Role |
| --- | --- | --- |
| `KcniCluster` | `kc` | Cluster datapath config |
| `KcniNode` | `kn` | Per-node datapath and IPAM status |
| `KcniEndpoint` | `ke` | Per-pod IP, MAC, identity, policy mode |

Agents read `KcniCluster.spec` and write node and endpoint status. They do not edit cluster spec. One agent (the lexicographically first node name) writes `KcniCluster.status`.

Invalid spec sets `ConfigAccepted=False` and leaves the last good datapath config in place. `routingMode: Native`, VXLAN, and L2 announcements stay rejected until those datapaths ship. Dual-stack is accepted when `ipv6.enabled` is true and `clusterCIDRv6` is set. `KcniNode.status` publishes `podCIDRs` and `internalIPs`. `KcniEndpoint.status` publishes `podIPs`.

Inspect:

```bash
kubectl get kc,kn
kubectl get ke -A
```

## Wave 2

| Kind | Short name | Role |
| --- | --- | --- |
| `KcniNetworkPolicy` | `knp` | Namespaced policy compiled with `NetworkPolicy` |
| `KcniClusterwideNetworkPolicy` | `kcnp` | Cluster-wide policy compiled into the same maps |

`NetworkPolicy` stays supported. Agents watch all three and program one policy map set. A compile error keeps the last good maps.

```bash
kubectl get knp -A
kubectl get kcnp
```
