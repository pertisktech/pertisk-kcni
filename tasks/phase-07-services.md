# Phase 7 — Service load balancing

ClusterIP works with kube-proxy disabled.

**Depends on:** Phase 6  
**Exit:** with `kubeProxyMode: none`, a Pod reaches a ClusterIP Service and cluster DNS.

## Kubernetes watch

- [x] Watch Services and EndpointSlices
- [x] Ignore Services with no ClusterIP (`None` headless) or handle them as documented
- [x] Translate backends to Pod IPs + ports
- [x] Resync on agent start and periodically

Headless Services (`clusterIP: None`) are skipped. Ready IPv4 EndpointSlice addresses become backends. The agent lists on start, watches both resources, and resyncs every 15s.

## Datapath

- [x] Choose ClusterIP implementation: TC DNAT on the Pod veth, or cgroup `connect`/`sendmsg`. Record the choice
- [x] Service map: ClusterIP + port + proto → service ID
- [x] Backend map: service ID → backend list
- [x] Select a backend (maglev, random, or round-robin); keep the choice stable for a connection
- [x] Connection tracking map for reverse translation on the reply path
- [x] Hairpin: Pod accessing its own Service
- [x] Node-local backend preference is optional for MVP; document if omitted
- [x] ICMP related to DNAT flows does not black-hole in the common case

Choice: TC DNAT on the host veth (`from_container`), not cgroup connect hooks. Backend choice is a stable 5-tuple hash, then stored in `CT_FWD` so later packets keep the same backend. Replies hit `CT_REV` on `from_container`, `to_container`, or `from_overlay`. Hairpin SNATs to the node gateway so the backend can reply. Node-local preference is omitted for MVP. Pod-to-Pod ICMP is unchanged. ICMP echo to a ClusterIP is not programmed; TCP/UDP ClusterIP is the MVP bar.

Map ABI is v4.

## Cluster DNS and API

- [x] `kubernetes.default.svc` ClusterIP works from a Pod
- [x] CoreDNS ClusterIP works; Pod can resolve a Service name
- [x] Document kube-apiserver access from Pods (hostNetwork path vs ClusterIP)

Pods reach the API through the `kubernetes` ClusterIP (`10.96.0.1:443` → apiserver). The agent uses hostNetwork and, with kube-proxy off, `k8sServiceHost`/`k8sServicePort` pointed at a real API endpoint. In the kind lab that is the control-plane InternalIP and port 6443, because the node name can resolve to IPv6 first.

## kind

- [x] kind config sets kube-proxy mode to none
- [x] Install this CNI; do not install kube-proxy
- [x] Deploy a two-replica HTTP Service; curl from a client Pod hits a backend
- [x] Scale backends; new backends receive traffic after EndpointSlice update
- [x] Delete Service; ClusterIP stops working

## Deferred (record, do not block MVP)

- [ ] ExternalIPs
- [ ] Session affinity
- [ ] IPv6 Services (Phase 13)
- [ ] NodePort and LoadBalancer datapath (Phase 14)
- [ ] L2 announcement of LoadBalancer IPs (Phase 14)

## Exit checklist

- [x] ClusterIP + DNS pass with kube-proxy off
- [x] Reply path and hairpin are tested
- [x] Service maps rebuild after agent restart

Lab: `./scripts/lab-kind-helm.sh` (`lab-kind-helm: ok`).
