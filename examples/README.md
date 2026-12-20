# Examples

| File | Use |
| --- | --- |
| [`values-production.yaml`](values-production.yaml) | Helm values: dual-stack, kube-proxy replacement, L2 VIPs, metrics |
| [`l2-dual-stack.yaml`](l2-dual-stack.yaml) | `KcniLoadBalancerPool` and `KcniL2AnnouncementPolicy` for IPv4 + IPv6 VIPs |
| [`loadbalancer-service.yaml`](loadbalancer-service.yaml) | Dual-stack `type: LoadBalancer` Service |
| [`vms-old-cilium.yaml`](vms-old-cilium.yaml) | The Cilium pool this setup replaced |

```bash
helm upgrade --install pertisk-kcni pertisk/pertisk-kcni \
  --namespace kube-system --version <version> \
  --values examples/values-production.yaml \
  --set k8sServiceHost=<control-plane-ipv4>
kubectl apply -f examples/l2-dual-stack.yaml
kubectl apply -f examples/loadbalancer-service.yaml
```

## Moving from Cilium LB IPAM

| Cilium | pertisk-kcni |
| --- | --- |
| `CiliumLoadBalancerIPPool` `spec.blocks[].cidr` | `KcniLoadBalancerPool` `spec.cidrs[]` |
| `CiliumLoadBalancerIPPool` `spec.serviceSelector` | `KcniLoadBalancerPool` `spec.serviceSelector` |
| `CiliumLoadBalancerIPPool` `spec.disabled: true` | Delete the pool, or set `autoAssign: false` |
| `CiliumL2AnnouncementPolicy` | `KcniL2AnnouncementPolicy` (same `nodeSelector`, `serviceSelector`, `interfaces`, `loadBalancerIPs`, `externalIPs`) |
| `io.cilium/lb-ipam-ips` annotation | `spec.loadBalancerIP` (one address) |
| `l2announcements.enabled=true` | `config.l2Announcements=true` |

Services keep their current `status.loadBalancer` addresses. The agent assigns only to Services that have no VIP yet. Keep the old addresses in a pool so they are not handed out twice.
