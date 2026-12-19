# Helm install design

**Status:** MVP chart landed in Phase 6 at `deploy/helm/pertisk-kcni`. Later chart features follow Phases 9 and 12–14.  
**Chart path:** `deploy/helm/pertisk-kcni`  
**Release name:** `pertisk-kcni`  
**Default namespace:** `kube-system`

Helm is the supported install path. Raw YAML under `deploy/manifests/` is generated from the same chart (`helm template`) so lab and CI stay in sync.

## Goals

- One Helm release installs the node agent, CNI binary, conflist, RBAC, and config.
- Nodes become Ready after the chart is installed on a cluster with no other CNI.
- Upgrade rolls the DaemonSet without dropping existing Pod traffic, using pinned eBPF programs.
- Uninstall is explicit about leftover host files and CRDs.
- Values cover MVP first, then dual-stack, CRDs, metrics, and L2 LoadBalancer without a second installer.

## Prerequisites

| Requirement | Notes |
| --- | --- |
| Kubernetes | 1.28+ ; CNI enabled on kubelet |
| No other CNI | Remove Flannel/kindnet/Cilium before install, or create the cluster with the default CNI disabled |
| Node PodCIDR | kube-controller-manager `--allocate-node-cidrs=true` and `--cluster-cidr` |
| Linux | bpffs at `/sys/fs/bpf`, kernel with BPF, veth, overlay |
| Helm | 3.x |
| Images | Pull `registry.tools.thaidevops.co/pertisk-tech/pertisk-kcni`, or load a local tag into kind |
| API reachability | Agent uses `hostNetwork`. When kube-proxy is off, set `k8sServiceHost` and `k8sServicePort` to a real API endpoint, not the `kubernetes` ClusterIP |

kind MVP cluster:

```yaml
kind: Cluster
apiVersion: kind.x-k8s.io/v1alpha4
networking:
  disableDefaultCNI: true
  kubeProxyMode: none          # Phase 7+
nodes:
  - role: control-plane
  - role: worker
```

## What the chart installs

### MVP (Phase 6–8)

| Object | Role |
| --- | --- |
| DaemonSet `pertisk-kcni` | `pertisk-agent` on every Linux node |
| ConfigMap `pertisk-kcni-config` | Datapath and CNI settings |
| ServiceAccount, ClusterRole, ClusterRoleBinding | Watch Nodes, Pods, Services, EndpointSlices, and NetworkPolicies |
| Optional PriorityClass | `system-node-critical` if the cluster does not already provide it |

The DaemonSet Pod:

1. Runs as `hostNetwork`, `hostPID` only if required, privileged in lab.
2. Init or startup step copies `pertisk-cni` to `cni.binPath` (`/opt/cni/bin`).
3. Writes `/etc/cni/net.d/05-pertisk-kcni.conflist` only when content changes.
4. Mounts bpffs, CNI dirs, `/run/pertisk-kcni`, IPAM state dir, cgroup if Service LB needs it.
5. Serves health and later metrics on the host network.

One container is enough: agent and eBPF loader are the same Rust process. The CNI binary ships in the same image.

### After MVP

| Phase | Chart addition |
| --- | --- |
| 9 | Metrics port, optional ServiceMonitor |
| 12 | CRDs in chart `crds/`, default `KcniCluster`, extra RBAC |
| 12 operator | Optional Deployment `pertisk-kcni-operator` |
| 13 | Dual-stack values and IPv6 mounts/sysctls if needed |
| 14 | L2/LB RBAC (Leases, Service status), feature flags |

Operator stays off by default until Phase 12 operator work lands. The agent can run without the operator.

## Chart layout

```
deploy/helm/pertisk-kcni/
  Chart.yaml
  values.yaml
  values.kind.yaml
  values.schema.json          # optional, recommended
  crds/                       # empty until Phase 12; Helm installs, does not upgrade
  templates/
    _helpers.tpl
    daemonset.yaml
    configmap.yaml
    serviceaccount.yaml
    clusterrole.yaml
    clusterrolebinding.yaml
    kcncluster.yaml           # Phase 12, from values
    operator-deployment.yaml  # when operator.enabled
    servicemonitor.yaml       # when prometheus.serviceMonitor.enabled
    NOTES.txt
```

`Chart.yaml` uses `type: application`. `appVersion` tracks the agent image tag.

## Values

Defaults for the IPv4 MVP:

```yaml
image:
  repository: registry.tools.thaidevops.co/pertisk-tech/pertisk-kcni
  tag: ""                     # defaults to chart appVersion
  pullPolicy: IfNotPresent

k8sServiceHost: ""            # required when kubeProxyReplacement=true
k8sServicePort: "6443"

kubeProxyReplacement: true    # Phase 7+; set false only for early Phase 6 labs

config:
  clusterCIDR: "10.244.0.0/16"
  clusterCIDRv6: ""
  ipv4:
    enabled: true
  ipv6:
    enabled: false
  routingMode: overlay        # overlay | native
  tunnel: geneve              # geneve | vxlan
  mtu: 0                      # 0 = auto
  policyEnforcement: default
  masquerade: true
  l2Announcements: false
  logLevel: info

cni:
  install: true
  exclusive: true
  binPath: /opt/cni/bin
  confPath: /etc/cni/net.d
  confFile: 05-pertisk-kcni.conflist

agent:
  priorityClassName: system-node-critical
  updateStrategy:
    type: RollingUpdate
    rollingUpdate:
      maxUnavailable: 1
  tolerations:
    - operator: Exists
  nodeSelector:
    kubernetes.io/os: linux
  resources:
    requests:
      cpu: 50m
      memory: 64Mi
    limits:
      cpu: 500m
      memory: 128Mi
  securityContext:
    privileged: true          # ADD still needs netlink, netns, and bpffs
  hostPaths:
    bpf: /sys/fs/bpf
    run: /run/pertisk-kcni
    ipam: /var/lib/pertisk-kcni

rbac:
  create: true

serviceAccount:
  create: true
  name: pertisk-kcni

crds:
  install: false              # true from Phase 12
  createCluster: true         # render KcniCluster/default from values

operator:
  enabled: false
  replicas: 1

prometheus:
  enabled: false
  port: 9962
  serviceMonitor:
    enabled: false

cleanupOnDelete: false        # if true, pre-delete hook removes host CNI files
```

`values.kind.yaml` overrides image pull policy, resource sizes, and `k8sServiceHost` for the kind control-plane node name or IP.

## Config flow

```
values.yaml
    │
    ├─ MVP: ConfigMap  → agent
    └─ Phase 12: KcniCluster/default from the same values
                 agent prefers KcniCluster, falls back to ConfigMap
```

Helm values are the install-time source. After Phase 12, changing datapath config can be done with `helm upgrade` (rewrites `KcniCluster`) or by editing `KcniCluster` directly. Document that the next `helm upgrade` will re-apply values onto `KcniCluster`.

## CNI conflist

Rendered into the ConfigMap and written by the agent:

```json
{
  "cniVersion": "1.0.0",
  "name": "pertisk-kcni",
  "plugins": [
    {
      "type": "pertisk-cni",
      "mtu": 0
    },
    {
      "type": "loopback"
    }
  ]
}
```

`portmap` is added only if that plugin is present and the value enables it. The chart does not install the standard CNI plugins; the node image must already provide `loopback`.

If `cni.exclusive` is true, the agent refuses to start when another CNI conflist is present, and logs the filename.

## DaemonSet scheduling

- Tolerate all taints so control-plane and NotReady nodes can get networking.
- `system-node-critical` so the agent is not evicted under pressure.
- `hostNetwork: true`, `dnsPolicy: ClusterFirstWithHostNet`.
- Rolling update `maxUnavailable: 1`.
- Readiness: datapath attached, IPAM loaded, CNI conf written.
- Liveness: agent process and health endpoint.

When `kubeProxyReplacement` is true, inject:

```
KUBERNETES_SERVICE_HOST=<k8sServiceHost>
KUBERNETES_SERVICE_PORT=<k8sServicePort>
```

Empty `k8sServiceHost` with kube-proxy replacement fails Helm render (`required`).

## RBAC

MVP ClusterRole:

- get/list/watch Nodes, Pods, Namespaces
- Phase 7: Services, EndpointSlices
- Phase 8: NetworkPolicies
- Phase 12: `kcni.pertisk.tech` status kinds
- Phase 14: Leases, Service status updates for LoadBalancer IPAM

The agent ServiceAccount is bound cluster-wide. The operator gets a separate ServiceAccount when enabled.

## Install commands

Local chart, kind lab:

```bash
kind create cluster --config deploy/kind/kind.yaml
docker build -t pertisk-kcni:dev .
kind load docker-image pertisk-kcni:dev

helm upgrade --install pertisk-kcni deploy/helm/pertisk-kcni \
  --namespace kube-system \
  --values deploy/helm/pertisk-kcni/values.kind.yaml \
  --set image.repository=pertisk-kcni \
  --set image.tag=dev \
  --set image.pullPolicy=Never \
  --set k8sServiceHost=pertisk-kcni-control-plane \
  --set k8sServicePort=6443
```

Published chart from [charts.tools.thaidevops.co](https://charts.tools.thaidevops.co):

```bash
helm repo add pertisk https://charts.tools.thaidevops.co
helm repo update

helm upgrade --install pertisk-kcni pertisk/pertisk-kcni \
  --namespace kube-system \
  --version <chart-version> \
  --values my-values.yaml
```

The published chart pulls `registry.tools.thaidevops.co/pertisk-tech/pertisk-kcni`. If the registry requires pull auth, set `imagePullSecrets`. Image and chart publish steps are in [docs/release.md](../docs/release.md) and [phase-15-release.md](./phase-15-release.md).

Wait for rollout:

```bash
kubectl -n kube-system rollout status daemonset/pertisk-kcni
kubectl get nodes
```

## Upgrade

1. `helm upgrade` with the new chart and image tag.
2. DaemonSet rolls one node at a time by default.
3. Pinned programs under `/sys/fs/bpf/pertisk` keep existing Pods forwarding.
4. Agent reuses IPAM state on the host path.
5. CRDs in `crds/` are **not** upgraded by Helm. Chart docs must say: apply CRD YAML before upgrading the release when CRD schemas change.

`helm upgrade` must not rewrite the conflist unless the rendered content changed.

## Uninstall

```bash
helm uninstall pertisk-kcni --namespace kube-system
```

Default behavior:

- Removes chart objects (DaemonSet, RBAC, ConfigMap).
- Leaves `/opt/cni/bin/pertisk-cni`, the conflist, bpffs pins, and IPAM state so a reinstall can recover.
- Leaves CRDs and `KcniCluster` in place (Helm does not delete `crds/`).

Optional `cleanupOnDelete: true` runs a pre-delete hook DaemonSet that removes the CNI binary, conflist, pins, and IPAM dir. Document that this drops node networking.

## NOTES.txt

After install, print:

- rollout status command
- reminder that nodes stay NotReady until the agent writes the conflist
- reminder to disable kube-proxy when `kubeProxyReplacement=true`
- `kubectl get kc,kn` after Phase 12

## CI

- `helm lint`
- `helm template` with default and kind values
- Fail template if `kubeProxyReplacement=true` and `k8sServiceHost` is empty
- kind e2e: create cluster, helm install, wait for nodes Ready, run the Phase 6–8 smoke tests

## Related docs

- [Phase 6 tasks](./phase-06-kubernetes.md)
- [Phase 15 release](./phase-15-release.md)
- [CRD design](./crd-design.md)
- [Phase plan](./phase-plan.md)
