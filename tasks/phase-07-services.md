# Phase 7 — Service load balancing

ClusterIP works with kube-proxy disabled.

**Depends on:** Phase 6  
**Exit:** with `kubeProxyMode: none`, a Pod reaches a ClusterIP Service and cluster DNS.

## Kubernetes watch

- [ ] Watch Services and EndpointSlices
- [ ] Ignore Services with no ClusterIP (`None` headless) or handle them as documented
- [ ] Translate backends to Pod IPs + ports
- [ ] Resync on agent start and periodically

## Datapath

- [ ] Choose ClusterIP implementation: TC DNAT on the Pod veth, or cgroup `connect`/`sendmsg`. Record the choice
- [ ] Service map: ClusterIP + port + proto → service ID
- [ ] Backend map: service ID → backend list
- [ ] Select a backend (maglev, random, or round-robin); keep the choice stable for a connection
- [ ] Connection tracking map for reverse translation on the reply path
- [ ] Hairpin: Pod accessing its own Service
- [ ] Node-local backend preference is optional for MVP; document if omitted
- [ ] ICMP related to DNAT flows does not black-hole in the common case

## Cluster DNS and API

- [ ] `kubernetes.default.svc` ClusterIP works from a Pod
- [ ] CoreDNS ClusterIP works; Pod can resolve a Service name
- [ ] Document kube-apiserver access from Pods (hostNetwork path vs ClusterIP)

## kind

- [ ] kind config sets kube-proxy mode to none
- [ ] Install this CNI; do not install kube-proxy
- [ ] Deploy a two-replica HTTP Service; curl from a client Pod hits a backend
- [ ] Scale backends; new backends receive traffic after EndpointSlice update
- [ ] Delete Service; ClusterIP stops working

## Deferred (record, do not block MVP)

- [ ] ExternalIPs
- [ ] Session affinity
- [ ] IPv6 Services (Phase 13)
- [ ] NodePort and LoadBalancer datapath (Phase 14)
- [ ] L2 announcement of LoadBalancer IPs (Phase 14)

## Exit checklist

- [ ] ClusterIP + DNS pass with kube-proxy off
- [ ] Reply path and hairpin are tested
- [ ] Service maps rebuild after agent restart
