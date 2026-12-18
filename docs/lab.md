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
| ClusterIP + DNS with kube-proxy off | 7 | pending |
| NetworkPolicy allow/deny | 8 | pending |
| DEL leaves no veth/IP/map leak | 2, 6, 10 | pass (`scripts/lab-kind-helm.sh` ping Pod delete) |

Pinned maps live under `/sys/fs/bpf/pertisk` (`ABI`, `ENDPOINTS`, `NODECFG`, `ROUTES`, counters). Links live under `links/`, programs under `progs/`. Equivalent inspection: `bpftool map show pinned /sys/fs/bpf/pertisk/ENDPOINTS` and `pertiskctl endpoints`. Overlay peers: `pertiskctl peer add <cidr> <underlay>`.

The endpoint map holds 16384 entries. ADD fails if the map is full.

## Local commands

```bash
make build
make test
make build-ebpf          # Docker on macOS
make image
make lab-netns           # Linux + root
make helm-lint
./scripts/lab-kind-helm.sh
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
