# Phase 6 — Kubernetes integration

Install as a cluster CNI through Helm. Automate IPAM from node CIDR, watches, and restart reconcile.

**Depends on:** Phase 5  
**Design:** [helm-design.md](./helm-design.md)  
**Exit:** a fresh kind cluster reaches Ready with this CNI after `helm upgrade --install`; agent restart keeps existing Pods reachable; DEL from kubelet is leak-free.

## Packaging

- [x] DaemonSet manifest: `pertisk-agent`, hostNetwork, privileged (lab), bpffs and CNI mounts
- [x] Init or DaemonSet step installs `pertisk-cni` into `/opt/cni/bin`
- [x] Write conflist to `/etc/cni/net.d` only when content changes (avoid kubelet sandbox churn)
- [x] Include `loopback` in the conflist; ship or document the standard CNI plugins the node must have
- [x] RBAC: get/list/watch Nodes, Pods; later EndpointSlice and NetworkPolicy
- [x] ConfigMap: cluster CIDR, overlay port, MTU, log level
- [x] Keep ConfigMap as the MVP config source; CRD `KcniCluster` replaces it in Phase 12 with ConfigMap fallback
- [x] kind config: disable default CNI; document kube-proxy still on until Phase 7
- [x] Image build: multi-arch if needed (`amd64`, `arm64`)
- [x] Default published image is `registry.tools.thaidevops.co/pertisk-tech/pertisk-kcni` (Phase 15)

## Helm chart (MVP)

- [x] Create chart at `deploy/helm/pertisk-kcni` per [helm-design.md](./helm-design.md)
- [x] `values.yaml` defaults and `values.kind.yaml`
- [x] Templates: DaemonSet, ConfigMap, ServiceAccount, ClusterRole, ClusterRoleBinding, NOTES.txt
- [x] Agent image contains `pertisk-agent` and `pertisk-cni`
- [x] Tolerate all taints; `system-node-critical`; Linux nodeSelector
- [x] `k8sServiceHost` / `k8sServicePort` required when kube-proxy replacement is on
- [x] `helm lint` and `helm template` in CI
- [x] kind install path: load image, `helm upgrade --install`, wait for DaemonSet and nodes Ready
- [x] `helm upgrade` rolls the DaemonSet without dropping existing Pod ping
- [x] Document uninstall leftovers: CNI binary, conflist, pins, IPAM dir

## IPAM and node config

- [x] Read local `Node.spec.podCIDR` (fail clearly if missing)
- [x] Keep IPAM structured so Phase 13 can switch to `Node.spec.podCIDRs` for dual-stack
- [x] Allocate Pod IPs from that CIDR
- [x] Persist IPAM under a host path that survives agent restart
- [x] Watch other Nodes; program overlay next hops from node InternalIP + podCIDR
- [x] Handle node add/remove

## Pod lifecycle

- [x] Use `K8S_POD_NAMESPACE` / `K8S_POD_NAME` from CNI_ARGS
- [x] Watch Pods for identity/labels needed later; for now bind IP to Pod UID
- [x] CNI CHECK verifies veth, address, and map entry
- [x] On agent start, reconcile: live Pods keep IPs; missing Pods are cleaned up
- [x] If a Pod was deleted while the agent was down, DEL or reconcile removes leftover veth/maps

## Cluster bring-up

- [x] Document chicken-and-egg: agent must run on hostNetwork before Pods can be Ready
- [x] CoreDNS becomes Ready
- [x] `kubectl get nodes` shows Ready
- [x] Two-node kind: cross-node Pod ping
- [x] Agent restart: existing Pods still ping
- [x] Node drain / Pod delete: no leaked veth

## Exit checklist

- [x] One-command kind install path exists (`helm upgrade --install`)
- [x] Nodes and CoreDNS Ready
- [x] Restart reconcile keeps traffic up
- [x] Runbook lists required mounts, capabilities, and kernel modules
