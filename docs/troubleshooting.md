# Troubleshooting

Use agent logs, HTTP health, Prometheus metrics, and `pertiskctl` on the node. The CLI talks to `/run/pertisk-kcni/agent.sock` and does not need direct bpffs access.

```bash
kubectl -n kube-system exec ds/pertisk-kcni -- pertiskctl status
kubectl -n kube-system exec ds/pertisk-kcni -- pertiskctl endpoints
kubectl -n kube-system exec ds/pertisk-kcni -- pertiskctl maps
kubectl -n kube-system exec ds/pertisk-kcni -- pertiskctl policy <pod-ip>
kubectl -n kube-system exec ds/pertisk-kcni -- pertiskctl drops
```

Scrape metrics from a node (the agent image has no curl):

```bash
# from a node shell
exec 3<>/dev/tcp/127.0.0.1/9962
printf 'GET /metrics HTTP/1.0\r\nHost: localhost\r\n\r\n' >&3
cat <&3
```

Or, with `prometheus.enabled=true`:

```yaml
scrape_configs:
  - job_name: pertisk-kcni
    kubernetes_sd_configs:
      - role: endpoints
        namespaces:
          names: [kube-system]
    relabel_configs:
      - source_labels: [__meta_kubernetes_service_name]
        regex: pertisk-kcni
        action: keep
```

Useful series: `pertisk_endpoints`, `pertisk_attach_failures_total`, `pertisk_drops_total{reason=...}`, `pertisk_policy_denies_total`, `pertisk_policy_allows_total`, `pertisk_policy_compile_failures_total`, `pertisk_service_backends`, `pertisk_overlay_peers`, `pertisk_ipam_allocated`, `pertisk_ipam_free`.

## Node NotReady

- DaemonSet pod not running: `kubectl -n kube-system get ds,pod -l app.kubernetes.io/name=pertisk-kcni`
- `/readyz` stays 503 until eBPF load, pin, and socket bind succeed, and while `/sys/fs/bpf` is not a bpf mount. In Kubernetes mode a missing eBPF object fails startup.
- CNI config missing: agent writes `/etc/cni/net.d/05-pertisk-kcni.conflist`. Check `PERTISK_CNI_*` and the node `loopback` plugin.
- ABI mismatch after an upgrade: agent logs `pinned map ABI`. Delete `/sys/fs/bpf/pertisk` and restart the agent. Map ABI is v11 (`NODE_IP` / `NODE_IP6` return remote NodePort and LoadBalancer replies over the overlay).
- Pod cannot reach an address outside the cluster CIDR: confirm `PERTISK_MASQUERADE=1`, the agent log line `attached uplink Service path`, and that the egress interface has an IPv4 address.
- kube-proxy replacement needs `k8sServiceHost` set to a reachable API address.

## Pod has no IP

- Agent ADD logs and CNI errors on the node.
- `pertiskctl status` shows `pod_cidr`, IPAM allocated/free.
- `ipam.json` under `/var/lib/pertisk-kcni`. Pool exhaustion fails ADD. A full `ENDPOINTS` map (16384) also fails ADD.
- Duplicate ADD returns the existing IP. CHECK fails if the host veth or endpoint map entry is gone.
- CNI socket is `/run/pertisk-kcni/agent.sock` mode `0660` in a `0750` directory. Non-root callers are refused.

## Same-node ping fails

- `pertiskctl endpoints` on that node: both Pod IPs, ifindex, container ID.
- Drop counters: `unknown_local` means the dest is in the node CIDR but missing from `ENDPOINTS`. `redirect` is a failed `bpf_redirect_peer`.
- `pertiskctl drops` shows recent src/dst/proto/port/reason samples (rate-limited).
- Host veth names start with `ptk`. Leftover veths are cleaned on agent start.

## Cross-node ping fails

- `pertiskctl status` lists overlay ifindexes. `pertisk_overlay_peers` should match remote nodes.
- Routes live in the `ROUTES` map. Kubernetes mode programs peers from Node InternalIP.
- `tunnel` drops: Geneve encap or overlay ifindex failed. MTU is underlay minus 50.
- If tcpdump on the destination Pod shows the request and the Pod never replies, check that `from_overlay` sets `PACKET_HOST` before `bpf_redirect_peer`. Overlay frames otherwise keep `PACKET_OTHERHOST` and `ip_rcv` drops them with drop counters still at 0.
- If the remote agent is down, pinned overlay programs keep forwarding. A missing peer fails closed.
- If a Pod can ping a remote Pod but cannot reach a remote node IP or the `kubernetes` ClusterIP, check that `to_uplink` encapsulates host replies destined to the remote Pod CIDR. Those replies follow the kernel peer route; leaving them as raw dest=Pod packets can be dropped on the underlay after the request arrived over Geneve.

## ClusterIP fails

- kube-proxy must be off. `pertiskctl maps` lists Services and backends.
- `service` drops: no backend, or conntrack miss on the reply path.
- DNS needs CoreDNS Ready and the `kubernetes` Service programmed. The agent itself uses `k8sServiceHost`, not ClusterIP, at startup.
- Hairpin uses the node gateway as the SNAT source.

## Policy drop

- `pertiskctl policy <pod-ip>` prints compiled exact-peer allows and enforce flags (`1` ingress, `2` egress).
- `pertisk_policy_denies_total` and `pertisk_drops_total{reason="policy"}` increase on deny.
- `pertiskctl drops` reason `policy` includes the 5-tuple after Service DNAT when applicable.
- Ingress is enforced on `from_container` after DNAT and on `from_overlay`, not only on dest `to_container`.
- A selected Pod with no matching allow is denied in that direction. Delete the NetworkPolicy to restore traffic.
- Named ports that are missing on the dest Pod match nothing. SCTP is not enforced.
- `pertisk_policy_compile_failures_total` increases when a policy compile or map replace fails. Last good maps stay in place.

## Agent restart

Pinned programs keep forwarding. Readiness can stay true during a watch resync because existing Pods still pass. After restart, `pertiskctl maps` should still list endpoints, Services, and policy.
