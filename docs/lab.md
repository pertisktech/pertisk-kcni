# Lab checklist

MVP matrix from the phase plan.

| Test | Phase | Status |
| --- | --- | --- |
| CNI VERSION/ADD/DEL/CHECK on a dummy netns | 2 | pass (`scripts/lab-netns.sh`) |
| Same-node Pod ping | 2, then 4 | pass for Phase 4 eBPF redirect |
| eBPF objects pinned across loader restart | 3 | pass (`scripts/lab-netns.sh`, `scripts/lab-kind.sh`) |
| Same-node TCP | 4 | pass (`scripts/lab-netns.sh`, `scripts/lab-kind.sh`) |
| Cross-node Pod ping/TCP | 5, then 6 | pass (`scripts/lab-kind-overlay.sh`, `scripts/lab-kind-helm.sh`) |
| kind nodes Ready, CoreDNS Ready | 6 | pass (`scripts/lab-kind-helm.sh`) |
| Agent restart, existing Pods still ping | 4, 6 | pass (`scripts/lab-kind-helm.sh` helm upgrade) |
| ClusterIP + DNS with kube-proxy off | 7 | pass (`scripts/lab-kind-helm.sh`) |
| Hairpin, Service scale/delete, maps after agent restart | 7 | pass (`scripts/lab-kind-helm.sh`) |
| NetworkPolicy allow/deny | 8 | pass (`scripts/lab-kind-helm.sh`) |
| NetworkPolicy survives agent restart; delete restores traffic | 8 | pass (`scripts/lab-kind-helm.sh`) |
| DEL leaves no veth/IP/map leak | 2, 6, 10 | pass (`scripts/lab-kind-helm.sh` ping Pod delete, `scripts/lab-kind-hardening.sh` soak) |
| Metrics scrape, CLI dumps, policy drop samples | 9 | pass (`scripts/lab-kind-helm.sh`) |
| CNI 1.1 STATUS/GC, idempotent ADD/DEL, socket 0660 | 10 | pass (`scripts/lab-netns.sh`, `scripts/lab-kind-helm.sh`, `scripts/lab-kind-hardening.sh`) |
| DaemonSet restart keeps nodes Ready; ABI pins present | 10 | pass (`scripts/lab-kind-hardening.sh`) |
| Create/delete soak; Service + NetworkPolicy soak | 10 | pass (`scripts/lab-kind-hardening.sh`) |
| Ping/TCP and agent RSS baseline | 10 | pass (`docs/performance.md`) |
| Pod masquerade off cluster; overlay still works | 11 | pass (`scripts/lab-netns.sh`, `scripts/lab-kind-helm.sh`) |
| Wave 1 CRDs: `kc,kn,ke`, generation observe, ConfigMap fallback | 12 | pass (`scripts/lab-kind-helm.sh`) |
| Wave 2 policy CRDs: namespaced allow/deny, clusterwide default deny, mix with NetworkPolicy | 12 | pass (`scripts/lab-kind-helm.sh`) |
| Dual-stack Pod IPs, ping/TCP, ClusterIP, IPv6 ipBlock | 13 | pass (`scripts/lab-kind-dual.sh`) |
| IPv4-only cluster still passes the MVP matrix | 13 | pass (`scripts/lab-kind-helm.sh`) |
| LoadBalancer VIP, NodePort, remote backend, L2 failover, VIP release | 14 | pass (`scripts/lab-kind-l2.sh`; dual-stack VIPs on `pertisk-kcni-dual`) |

Pinned maps live under `/sys/fs/bpf/pertisk` (`ABI`, `ENDPOINTS`, `NODECFG`, `ROUTES`, `SERVICES`, `BACKENDS`, `CT_FWD`, `CT_REV`, `POLICY_EP`, `POLICY_IN`, `POLICY_EG`, `POLICY_CIDR_IN`, `POLICY_CIDR_EG`, `POLICY_PORT`, `POLICY_CT`, `POLICY_ALLOW`, `EVENTS`, `MASQ_FWD`, `MASQ_REV`, `IFACE_ADDR`, `NODE_IP`, IPv6 maps `ENDPOINTS6`, `NODECFG6`, `ROUTES6`, `SERVICES6`, `BACKENDS6`, `CT_FWD6`, `CT_REV6`, `POLICY_EP6`, `POLICY_IN6`, `POLICY_EG6`, `POLICY_CIDR_IN6`, `POLICY_CIDR_EG6`, `POLICY_CT6`, `IFACE_ADDR6`, `NODE_IP6`, counters). Links live under `links/`, programs under `progs/`. Equivalent inspection: `bpftool map show pinned /sys/fs/bpf/pertisk/ENDPOINTS` and `pertiskctl endpoints`. Overlay peers: `pertiskctl peer add <cidr> <underlay>`. Troubleshooting: [troubleshooting.md](./troubleshooting.md).

kind is created with `kubeProxyMode: none`. The Helm lab points the agent at the control-plane InternalIP on port 6443.

The endpoint map holds 16384 entries. ADD fails if the map is full. The kind labs do not fill the map. `/readyz` fails when `/sys/fs/bpf` is not a bpf mount; the labs do not unmount bpffs on a live node. Upgrade steps are in [upgrade.md](./upgrade.md).

## Local commands

```bash
make build
make test
make build-ebpf          # Docker on macOS
make image
make image-test
make lab-netns           # Linux + root
make helm-lint
./scripts/lab-kind-helm.sh
./scripts/lab-kind-hardening.sh
./scripts/lab-kind-dual.sh
./scripts/lab-kind-l2.sh
```

CNI unit tests do not need root. Netns ADD/DEL needs Linux and `CAP_NET_ADMIN`.

On macOS, build Linux binaries in Docker, then run the privileged netns lab:

```bash
docker run --rm \
  -v "$PWD":/work -w /work \
  -e PATH="/usr/local/cargo/bin:/usr/local/bin:/usr/bin:/bin" \
  -e CARGO_TARGET_DIR=/work/target/linux \
  pertisk-kcni-builder \
  cargo build --workspace --exclude pertisk-ebpf

docker run --rm --privileged -v "$PWD":/work -w /work rust:1.88-bookworm bash -c '
  apt-get update && apt-get install -y iproute2 iputils-ping netcat-openbsd
  PERTISK_AGENT=/work/target/linux/debug/pertisk-agent \
  PERTISK_CNI=/work/target/linux/debug/pertisk-cni \
  PERTISKCTL=/work/target/linux/debug/pertiskctl \
  PERTISK_EBPF_OBJECT=/work/target/ebpf/bpfel-unknown-none/release/pertisk-ebpf \
  /work/scripts/lab-netns.sh
'
```
