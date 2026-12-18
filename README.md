# pertisk-kcni

Lightweight Kubernetes CNI in Rust with an Aya eBPF data plane.

## Status

Phases 0–6 are in place: CNI plumbing, pinned eBPF maps, same-node redirect, Geneve overlay forwarding, and Helm install on a two-node kind cluster. ClusterIP without kube-proxy is Phase 7.

See [tasks/README.md](tasks/README.md) and [docs/architecture.md](docs/architecture.md).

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
make helm-lint
```

## Kind install (Helm)

```bash
kind create cluster --config deploy/kind/kind.yaml
docker build -f docker/Dockerfile -t pertisk-kcni:dev .
kind load docker-image pertisk-kcni:dev
helm upgrade --install pertisk-kcni deploy/helm/pertisk-kcni \
  --namespace kube-system \
  --values deploy/helm/pertisk-kcni/values.kind.yaml
```

Lab path: `./scripts/lab-kind-helm.sh`. kube-proxy stays on until Phase 7. The node image must provide the `loopback` CNI plugin.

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

## Publish targets

- Image: `registry.tools.thaidevops.co/pertisk-kcni`
- Charts: https://charts.tools.thaidevops.co
