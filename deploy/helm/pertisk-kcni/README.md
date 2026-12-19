# pertisk-kcni Helm chart

Installs the `pertisk-kcni` CNI: a node agent DaemonSet, the `pertisk-cni` binary and conflist, RBAC, config, and the `kcni.pertisk.tech` CRDs.

| | |
| --- | --- |
| Chart repo | `https://charts.tools.thaidevops.co` |
| Chart | `pertisk/pertisk-kcni` |
| Image | `registry.tools.thaidevops.co/pertisk-tech/pertisk-kcni:<appVersion>` |
| Namespace | `kube-system` |
| Release name | `pertisk-kcni` |

## Prerequisites

- Kubernetes 1.28+ with no other CNI. Remove kindnet, Flannel, or Cilium first, or create the cluster with the default CNI disabled.
- kube-controller-manager allocates node Pod CIDRs (`--allocate-node-cidrs=true`, `--cluster-cidr`).
- Linux nodes with bpffs at `/sys/fs/bpf`, BPF, veth, and Geneve.
- kube-proxy disabled when `kubeProxyReplacement=true` (the default).
- A pull secret for `registry.tools.thaidevops.co`. The registry requires pull authentication.

## Install

```bash
kubectl -n kube-system create secret docker-registry pertisk-registry \
  --docker-server=registry.tools.thaidevops.co \
  --docker-username="$REGISTRY_USER" \
  --docker-password="$REGISTRY_PASSWORD"

helm repo add pertisk https://charts.tools.thaidevops.co
helm repo update

helm upgrade --install pertisk-kcni pertisk/pertisk-kcni \
  --namespace kube-system \
  --version <version> \
  --set k8sServiceHost=<api-host> \
  --set k8sServicePort=6443 \
  --set imagePullSecrets[0].name=pertisk-registry
```

`k8sServiceHost` must be a real kube-apiserver address, not the `kubernetes` ClusterIP. The agent runs on `hostNetwork` and starts before ClusterIP works. Use an IPv4 InternalIP; a hostname can resolve to IPv6 first. On an L2 leader, `ip addr show` also lists announced VIPs, so do not script `k8sServiceHost` from every address on the NIC.

Render fails when `kubeProxyReplacement=true` and `k8sServiceHost` is empty.

Wait for nodes:

```bash
kubectl -n kube-system rollout status daemonset/pertisk-kcni
kubectl get nodes
```

## Local chart (kind)

```bash
kind create cluster --config deploy/kind/kind.yaml
docker build -t pertisk-kcni:dev .
kind load docker-image pertisk-kcni:dev --name pertisk-kcni
CP_IP="$(docker exec pertisk-kcni-control-plane hostname -I | awk '{print $1}')"
helm upgrade --install pertisk-kcni deploy/helm/pertisk-kcni \
  --namespace kube-system \
  --values deploy/helm/pertisk-kcni/values.kind.yaml \
  --set k8sServiceHost="$CP_IP" \
  --set k8sServicePort=6443
```

`values.kind.yaml` uses the local `pertisk-kcni:dev` image with `pullPolicy: Never`. `values.kind-dual.yaml` adds IPv6 for `deploy/kind/kind-dual.yaml`.

## Values

| Key | Default | Meaning |
| --- | --- | --- |
| `image.repository` | `registry.tools.thaidevops.co/pertisk-tech/pertisk-kcni` | Agent image |
| `image.tag` | `""` | Empty uses `Chart.appVersion` |
| `image.pullPolicy` | `IfNotPresent` | |
| `imagePullSecrets` | `[]` | Pull secrets for the DaemonSet |
| `k8sServiceHost` | `""` | API host for the agent; required with `kubeProxyReplacement` |
| `k8sServicePort` | `"6443"` | API port |
| `kubeProxyReplacement` | `true` | eBPF ClusterIP, NodePort, and LoadBalancer. Run without kube-proxy |
| `config.clusterCIDR` | `10.244.0.0/16` | IPv4 cluster Pod CIDR; never masqueraded |
| `config.clusterCIDRv6` | `""` | IPv6 cluster Pod CIDR; required when `config.ipv6.enabled` |
| `config.ipv4.enabled` | `true` | Must stay true; IPv6 single-stack is not supported |
| `config.ipv6.enabled` | `false` | Dual-stack Pods and Services |
| `config.routingMode` | `overlay` | Only `overlay` is supported |
| `config.tunnel` | `geneve` | Geneve VNI 42, UDP 6081 |
| `config.mtu` | `0` | `0` means underlay MTU minus 50 |
| `config.policyEnforcement` | `default` | NetworkPolicy mode written to `KcniCluster` |
| `config.masquerade` | `true` | SNAT Pod IPv4 traffic leaving `clusterCIDR` |
| `config.l2Announcements` | `false` | Enable LoadBalancer VIP announcement (ARP/NDP) |
| `config.logLevel` | `info` | Agent log level |
| `cni.exclusive` | `true` | Remove other CNI conflists from `cni.confPath` |
| `cni.binPath` | `/opt/cni/bin` | Host path for `pertisk-cni` |
| `cni.confPath` | `/etc/cni/net.d` | Host CNI config dir |
| `cni.confFile` | `05-pertisk-kcni.conflist` | Conflist name |
| `agent.priorityClassName` | `system-node-critical` | |
| `agent.updateStrategy` | RollingUpdate, `maxUnavailable: 1` | |
| `agent.tolerations` | `[{operator: Exists}]` | Run on every node |
| `agent.nodeSelector` | `kubernetes.io/os: linux` | |
| `agent.resources` | 50m/64Mi requests, 500m/128Mi limits | |
| `agent.securityContext.privileged` | `true` | Needed for netns, bpffs, and host CNI install |
| `agent.hostPaths.bpf` | `/sys/fs/bpf` | bpffs; pins live under `pertisk/` |
| `agent.hostPaths.run` | `/run/pertisk-kcni` | Agent socket dir |
| `agent.hostPaths.ipam` | `/var/lib/pertisk-kcni` | IPAM, peers, and announced VIP state |
| `rbac.create` | `true` | ClusterRole and binding |
| `serviceAccount.create` | `true` | |
| `serviceAccount.name` | `pertisk-kcni` | |
| `crds.createCluster` | `true` | Create the `KcniCluster` named `default` from `config.*` |
| `prometheus.enabled` | `false` | Metrics Service; agents serve `/metrics` on hostPort `prometheus.port` |
| `prometheus.port` | `9962` | Health and metrics port |
| `prometheus.serviceMonitor.enabled` | `false` | Requires the Prometheus Operator CRDs |
| `prometheus.serviceMonitor.interval` | `15s` | |
| `prometheus.serviceMonitor.additionalLabels` | `{}` | |

`crds.install`, `cni.install`, `operator.*`, and `cleanupOnDelete` are reserved. No template reads them in this release. CRDs come from the chart `crds/` directory; skip them with `helm install --skip-crds`.

## CRDs

The chart ships `KcniCluster`, `KcniNode`, `KcniEndpoint`, `KcniNetworkPolicy`, `KcniClusterwideNetworkPolicy`, `KcniLoadBalancerPool`, and `KcniL2AnnouncementPolicy` in `crds/`.

Helm installs `crds/` on first install only. It never upgrades or deletes them. When a release changes CRD schemas, apply them before `helm upgrade`:

```bash
kubectl apply -f deploy/crds/
```

Without CRDs the agent falls back to the ConfigMap:

```bash
helm upgrade --install pertisk-kcni pertisk/pertisk-kcni --namespace kube-system \
  --skip-crds --set crds.createCluster=false \
  --set k8sServiceHost=<api-host>
```

## Dual-stack

Create the cluster with IPv4 and IPv6 Pod and Service CIDRs, then:

```bash
--set config.ipv6.enabled=true \
--set config.clusterCIDRv6=fd00:10:244::/56
```

The underlay stays IPv4. IPv6 masquerade is not implemented.

## L2 LoadBalancer

```bash
--set config.l2Announcements=true
```

Then create a pool and a policy:

```yaml
apiVersion: kcni.pertisk.tech/v1alpha1
kind: KcniLoadBalancerPool
metadata:
  name: lan
spec:
  cidrs:
    - 192.168.1.240/29
    - fd00:1::f0/124
  autoAssign: true
---
apiVersion: kcni.pertisk.tech/v1alpha1
kind: KcniL2AnnouncementPolicy
metadata:
  name: lan
spec:
  serviceSelector: {}
  nodeSelector: {}
  interfaces:
    - "^eth[0-9]+"
  loadBalancerIPs: true
```

Each VIP gets a Lease `kcni-l2-<namespace>-<service>-<family>` in `kube-system`. The holder adds the VIP to the matching interface and answers ARP/NDP. `externalTrafficPolicy: Local` is treated as Cluster. Pool CIDRs must be on the node L2 segment and outside DHCP ranges.

## Upgrade

Same datapath ABI: `helm upgrade` rolls the DaemonSet and pinned eBPF programs keep forwarding. Map ABI changes need a node-by-node pin wipe and Pod recreate. See [docs/upgrade.md](https://github.com/pertisktech/pertisk-kcni/blob/main/docs/upgrade.md). The current ABI is 11.

## Uninstall

```bash
helm uninstall pertisk-kcni --namespace kube-system
```

Helm leaves CRDs and host state. Remove these on each node only when the CNI is gone for good:

- `/opt/cni/bin/pertisk-cni`
- `/etc/cni/net.d/05-pertisk-kcni.conflist`
- `/sys/fs/bpf/pertisk`
- `/var/lib/pertisk-kcni`
