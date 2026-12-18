# Phase 6 — Kubernetes integration

Install as a cluster CNI through Helm. Automate IPAM from node CIDR, watches, and restart reconcile.

**Depends on:** Phase 5  
**Design:** [helm-design.md](./helm-design.md)  
**Exit:** a fresh kind cluster reaches Ready with this CNI after `helm upgrade --install`; agent restart keeps existing Pods reachable; DEL from kubelet is leak-free.

## Packaging

- [ ] DaemonSet manifest: `pertisk-agent`, hostNetwork, privileged (lab), bpffs and CNI mounts
- [ ] Init or DaemonSet step installs `pertisk-cni` into `/opt/cni/bin`
- [ ] Write conflist to `/etc/cni/net.d` only when content changes (avoid kubelet sandbox churn)
- [ ] Include `loopback` in the conflist; ship or document the standard CNI plugins the node must have
- [ ] RBAC: get/list/watch Nodes, Pods; later EndpointSlice and NetworkPolicy
- [ ] ConfigMap: cluster CIDR, overlay port, MTU, log level
- [ ] Keep ConfigMap as the MVP config source; CRD `KcniCluster` replaces it in Phase 12 with ConfigMap fallback
- [ ] kind config: disable default CNI; document kube-proxy still on until Phase 7
- [ ] Image build: multi-arch if needed (`amd64`, `arm64`)
- [ ] Default published image is `registry.tools.thaidevops.co/pertisk-kcni` (Phase 15)

## Helm chart (MVP)

- [ ] Create chart at `deploy/helm/pertisk-kcni` per [helm-design.md](./helm-design.md)
- [ ] `values.yaml` defaults and `values.kind.yaml`
- [ ] Templates: DaemonSet, ConfigMap, ServiceAccount, ClusterRole, ClusterRoleBinding, NOTES.txt
- [ ] Agent image contains `pertisk-agent` and `pertisk-cni`
- [ ] Tolerate all taints; `system-node-critical`; Linux nodeSelector
- [ ] `k8sServiceHost` / `k8sServicePort` required when kube-proxy replacement is on
- [ ] `helm lint` and `helm template` in CI
- [ ] kind install path: load image, `helm upgrade --install`, wait for DaemonSet and nodes Ready
- [ ] `helm upgrade` rolls the DaemonSet without dropping existing Pod ping
- [ ] Document uninstall leftovers: CNI binary, conflist, pins, IPAM dir

## IPAM and node config

- [ ] Read local `Node.spec.podCIDR` (fail clearly if missing)
- [ ] Keep IPAM structured so Phase 13 can switch to `Node.spec.podCIDRs` for dual-stack
- [ ] Allocate Pod IPs from that CIDR
- [ ] Persist IPAM under a host path that survives agent restart
- [ ] Watch other Nodes; program overlay next hops from node InternalIP + podCIDR
- [ ] Handle node add/remove

## Pod lifecycle

- [ ] Use `K8S_POD_NAMESPACE` / `K8S_POD_NAME` from CNI_ARGS
- [ ] Watch Pods for identity/labels needed later; for now bind IP to Pod UID
- [ ] CNI CHECK verifies veth, address, and map entry
- [ ] On agent start, reconcile: live Pods keep IPs; missing Pods are cleaned up
- [ ] If a Pod was deleted while the agent was down, DEL or reconcile removes leftover veth/maps

## Cluster bring-up

- [ ] Document chicken-and-egg: agent must run on hostNetwork before Pods can be Ready
- [ ] CoreDNS becomes Ready
- [ ] `kubectl get nodes` shows Ready
- [ ] Two-node kind: cross-node Pod ping
- [ ] Agent restart: existing Pods still ping
- [ ] Node drain / Pod delete: no leaked veth

## Exit checklist

- [ ] One-command kind install path exists (`helm upgrade --install`)
- [ ] Nodes and CoreDNS Ready
- [ ] Restart reconcile keeps traffic up
- [ ] Runbook lists required mounts, capabilities, and kernel modules
