# pertisk-kcni

Lightweight Kubernetes CNI in Rust with an Aya eBPF data plane.

## Status

Phases 0–10 are in place: CNI plumbing, pinned eBPF maps, same-node redirect, Geneve overlay forwarding, Helm install on a two-node kind cluster, ClusterIP without kube-proxy, Kubernetes NetworkPolicy, observability (`/metrics`, drop samples, `pertiskctl`), and hardening (CNI 1.1 STATUS/GC, upgrade runbook, leak/soak, performance baseline). Phase 11 starts with Pod egress masquerade. Phase 12 Wave 1 publishes `KcniCluster`, `KcniNode`, and `KcniEndpoint`, with ConfigMap fallback when the cluster CRD is absent. Wave 2 adds `KcniNetworkPolicy` and `KcniClusterwideNetworkPolicy`. Phase 13 adds dual-stack Pod and Service networking when `ipv6.enabled` is set. Phase 14 allocates LoadBalancer VIPs and announces them on L2.

See [tasks/README.md](tasks/README.md), [docs/architecture.md](docs/architecture.md), [docs/crds.md](docs/crds.md), [docs/egress.md](docs/egress.md), [docs/troubleshooting.md](docs/troubleshooting.md), [docs/upgrade.md](docs/upgrade.md), [docs/operations.md](docs/operations.md), [docs/performance.md](docs/performance.md), and [docs/release.md](docs/release.md).

## Prerequisites

Userspace:

- Rust stable
- Linux for the agent datapath (`iproute2` for the netns lab)

eBPF:

- Rust nightly + `rust-src`
- `bpf-linker` (prebuilt release from https://github.com/aya-rs/bpf-linker/releases, or `cargo binstall bpf-linker`)
- Linux, or Docker on macOS (`make build-ebpf`)
- Prebuilt `bpf-linker` does not need a local LLVM install. A source build of `bpf-linker` does.

Lab kernel:

- bpffs at `/sys/fs/bpf`
- `CONFIG_BPF`, `CONFIG_VETH`
- privileged containers (Docker, kind, or a VM)

## Build

```bash
make build
make test
make build-ebpf
make image
make image-test
make helm-lint
```

## Kind install (Helm)

```bash
kind create cluster --config deploy/kind/kind.yaml
docker build -t pertisk-kcni:dev .
kind load docker-image pertisk-kcni:dev
CP_IP="$(docker exec pertisk-kcni-control-plane hostname -I | awk '{print $1}')"
helm upgrade --install pertisk-kcni deploy/helm/pertisk-kcni \
  --namespace kube-system \
  --values deploy/helm/pertisk-kcni/values.kind.yaml \
  --set k8sServiceHost="$CP_IP" \
  --set k8sServicePort=6443
```

Lab path: `./scripts/lab-kind-helm.sh`. Dual-stack lab: `./scripts/lab-kind-dual.sh`. kind runs with kube-proxy disabled. The node image must provide the `loopback` CNI plugin. With kube-proxy off, set `k8sServiceHost` to the control-plane InternalIP; the node hostname can resolve to IPv6 first.

On Linux with nightly and bpf-linker:

```bash
cargo +nightly build -Z build-std=core --release --target bpfel-unknown-none \
  --manifest-path crates/pertisk-ebpf/Cargo.toml
```

## Run the agent (lab)

```bash
sudo PERTISK_SOCKET=/tmp/pertisk-kcni.sock \
     PERTISK_STATE_DIR=/tmp/pertisk-kcni \
     ./target/debug/pertisk-agent serve
```

## Published install

```bash
helm repo add pertisk https://charts.tools.thaidevops.co
helm repo update

helm upgrade --install pertisk-kcni pertisk/pertisk-kcni \
  --namespace kube-system \
  --version 0.1.0 \
  --set k8sServiceHost=<api-host> \
  --set k8sServicePort=6443
```

The published chart pulls `registry.tools.thaidevops.co/pertisk-tech/pertisk-kcni`. The registry requires pull authentication, so set `imagePullSecrets`. Chart values and L2/dual-stack settings are in [deploy/helm/pertisk-kcni/README.md](deploy/helm/pertisk-kcni/README.md). Publish steps, env vars, and the GitHub Release flow are in [docs/release.md](docs/release.md). Each version tag also gets a [GitHub Release](https://github.com/pertisktech/pertisk-kcni/releases) with the chart `.tgz`.

## Publish targets

- Image: `registry.tools.thaidevops.co/pertisk-tech/pertisk-kcni`
- Charts: https://charts.tools.thaidevops.co
