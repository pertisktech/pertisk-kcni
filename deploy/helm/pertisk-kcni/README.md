# pertisk-kcni Helm chart

Installs the `pertisk-kcni` CNI: a node agent DaemonSet, the `pertisk-cni` binary and conflist, RBAC, config, and the `kcni.pertisk.tech` CRDs.

| | |
| --- | --- |
| Chart repo | `https://charts.tools.thaidevops.co` |
| Chart | `pertisk/pertisk-kcni` |
| Image | `registry.tools.thaidevops.co/pertisk-tech/pertisk-kcni:<appVersion>` (multi-arch: `linux/amd64`, `linux/arm64`) |
| CRD group | `kcni.pertisk.tech/v1alpha1` |
| Namespace | `kube-system` |
| Release name | `pertisk-kcni` |

Ready-to-apply files live in [`examples/`](https://github.com/pertisktech/pertisk-kcni/tree/main/examples): production values, a dual-stack VIP pool and L2 policy, and a LoadBalancer Service.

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

With a values file (dual-stack, L2, metrics):

```bash
helm upgrade --install pertisk-kcni pertisk/pertisk-kcni \
  --namespace kube-system \
  --version <version> \
  --values examples/values-production.yaml \
  --set k8sServiceHost=<api-host>
```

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
| `flows.enabled` | `false` | Per-node flow capture for the relay and UI |
| `relay.enabled` | `false` | Flow relay and admin UI; requires `flows.enabled` |
| `relay.auth` | `password` | `password` uses the auth Secret; `none` disables login |
| `relay.username` | `admin` | UI username written into the chart Secret |
| `relay.password` | `""` | Empty generates a password and keeps it on upgrade |
| `relay.existingSecret` | `""` | Use this Secret instead (`username` and `password` keys) |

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

`clusterCIDRv6` must contain every node's IPv6 `podCIDR` (`kubectl get nodes -o yaml | grep -A2 podCIDRs`).

- The underlay stays IPv4; Geneve carries both families.
- New or restarted Pods get an IPv6 address; running Pods keep IPv4 only until recreated.
- IPv6 masquerade is not implemented. Pods with a ULA address prefer IPv4 for internet destinations (RFC 6724), so outbound traffic keeps working over IPv4.
- Agents read IPv6 settings at start. After changing them, restart every agent Pod.

## L2 LoadBalancer

```bash
--set config.l2Announcements=true
```

Then create a pool and a policy ([`examples/l2-dual-stack.yaml`](https://github.com/pertisktech/pertisk-kcni/blob/main/examples/l2-dual-stack.yaml)):

```yaml
apiVersion: kcni.pertisk.tech/v1alpha1
kind: KcniLoadBalancerPool
metadata:
  name: ingress
spec:
  cidrs:
    - 10.1.1.120/32
    - 2405:9800:b901:194c::120/128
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
  externalIPs: false
```

How it works:

- **Assignment:** the IPAM leader (the alphabetically first node) gives each `type: LoadBalancer` Service without a VIP the next free address of each family in `spec.ipFamilies`. A Service that already has `status.loadBalancer` addresses keeps them. `spec.loadBalancerIP` requests one fixed address.
- **Class:** Services with no `loadBalancerClass`, or with `kcni.pertisk.tech/l2`, are handled. Other classes are left alone.
- **Announcement:** each VIP gets a Lease `kcni-l2-<namespace>-<service>-<ipv4|ipv6>` in `kube-system`. The holder adds the VIP to the first matching interface (`/32`, or `/128` with `nodad preferred_lft 0`) and sends gratuitous ARP or answers NDP. Every other matching node removes the VIP from its interfaces. An agent that shuts down releases its Leases, so another node takes over.
- **Traffic:** packets to the VIP are DNATed on the holder's uplink. A remote backend is reached over Geneve; the client source is SNATed to the holder's node IP. A `hostNetwork` backend on the holder itself (an ingress controller, for example) keeps the client source.
- `externalTrafficPolicy: Local` is treated as Cluster.

Address rules:

- IPv4 pool addresses must be in the node subnet and outside DHCP ranges.
- IPv6 pool addresses must be in the nodes' on-link `/64`. An address from another prefix is routed away and never reaches the cluster. If your ISP prefix changes, update the pool, Service status, and AAAA record together.
- IPv6 VIPs need `config.ipv6.enabled=true`.

Check the state:

```bash
kubectl get kcniloadbalancerpools,kcnil2announcementpolicies
kubectl -n kube-system get lease | grep kcni-l2
kubectl get svc -A -o wide | grep LoadBalancer
```

### hostNetwork backends and node addresses

If the kubelet discovers node addresses from the NIC instead of `--node-ip`, it can report an announced VIP as the node `InternalIP`. A `hostNetwork` Pod's endpoint then becomes the VIP itself, and the Service only works while that node holds the VIP. To avoid this:

1. Set kubelet `--node-ip=<ipv4>,<ipv6>` on every node.
2. Until then, pin the policy `nodeSelector` to the node that runs the `hostNetwork` backend.

Check for it with `kubectl get node <node> -o yaml | grep -A1 'address: '`. An address equal to a VIP means the kubelet picked it up.

### Moving from Cilium LB IPAM

Copy `CiliumLoadBalancerIPPool` `spec.blocks[].cidr` into `KcniLoadBalancerPool` `spec.cidrs`, and `CiliumL2AnnouncementPolicy` into `KcniL2AnnouncementPolicy`. Existing Service VIPs stay as they are. The full mapping is in [`examples/README.md`](https://github.com/pertisktech/pertisk-kcni/blob/main/examples/README.md).

## Upgrade

Same datapath ABI: `helm upgrade` rolls the DaemonSet and pinned eBPF programs keep forwarding. Map ABI changes need a node-by-node pin wipe and Pod recreate. See [docs/upgrade.md](https://github.com/pertisktech/pertisk-kcni/blob/main/docs/upgrade.md). The current ABI is 11.

```bash
kubectl apply -f deploy/crds/        # when the release changes CRD schemas
helm upgrade pertisk-kcni pertisk/pertisk-kcni --namespace kube-system \
  --version <version> --reuse-values
```

Some API servers and controllers need extra steps:

- **OpenAPI:** if Helm fails with `failed to download openapi`, add `--disable-openapi-validation`.
- **Pod replacement:** if `kubectl -n kube-system get pods` still shows the old image after the upgrade, delete agent Pods one at a time. Wait for each to be `1/1 Running` before the next. Start with the node that holds L2 VIPs.
- **Renamed CRD group** (`kcni.pertisk.io` to `kcni.pertisk.tech`): apply the new CRDs, upgrade, and re-create `KcniLoadBalancerPool`, `KcniL2AnnouncementPolicy`, and policy objects under the new group. Delete the old CRDs only once no controller reads them. On API servers that store custom resources by kind only, deleting an old CRD can also delete the new objects. Re-apply `KcniCluster` `default` afterwards.

## Uninstall

```bash
helm uninstall pertisk-kcni --namespace kube-system
```

Helm leaves CRDs and host state. Remove these on each node only when the CNI is gone for good:

- `/opt/cni/bin/pertisk-cni`
- `/etc/cni/net.d/05-pertisk-kcni.conflist`
- `/sys/fs/bpf/pertisk`
- `/var/lib/pertisk-kcni`
