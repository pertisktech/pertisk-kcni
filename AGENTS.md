# Agent Guide

## Repository purpose

`pertisk-kcni` is a Rust Kubernetes CNI. The node agent loads Aya TC eBPF programs, manages host networking and IPAM, and exposes a root-only Unix-socket RPC service. The short-lived CNI plugin forwards CNI operations to that agent. Helm is the supported Kubernetes installation path.

## Commands

Run these from the repository root:

| Goal | Command |
| --- | --- |
| Build userspace crates | `make build` |
| Run userspace tests | `make test` |
| Format Rust | `make fmt` |
| Check formatting without changing files | `cargo fmt --all -- --check` |
| Lint as CI does | `make clippy` |
| Build eBPF locally on Linux | `cargo +nightly build -Z build-std=core --release --target bpfel-unknown-none --manifest-path crates/pertisk-ebpf/Cargo.toml` |
| Build eBPF using Docker, including on macOS | `make build-ebpf` |
| Validate Helm chart render paths | `make helm-lint` |
| Build runtime image | `make image` |
| Smoke-test image entrypoints | `make image-test` |
| Run privileged Linux network-namespace lab | `make lab-netns` |
| Run two-node Helm kind lab | `make lab-kind-helm` |
| Run hardening, dual-stack, or L2 labs | `make lab-kind-hardening`, `make lab-kind-dual`, `make lab-kind-l2` |

`make build`, `make test`, and `make clippy` deliberately exclude `pertisk-ebpf`; that crate needs nightly, `rust-src`, `bpf-linker`, and target `bpfel-unknown-none`. Stable Rust with `rustfmt` and `clippy` is defined in `rust-toolchain.toml`.

Run focused Rust tests before the full suite when practical, for example `cargo test -p pertisk-common`. The kind and netns labs mutate privileged networking state and require their documented host dependencies. CI does not run them.

## Layout and runtime flow

- `crates/pertisk-common`: cross-target constants, configuration, IPAM, Unix-socket request/response types, and eBPF map ABI definitions.
- `crates/pertisk-ebpf`: `no_std` Aya TC classifiers compiled separately for `bpfel-unknown-none`.
- `crates/pertisk-agent`: long-running node agent. It owns IPAM, netlink setup, BPF loading and map programming, Kubernetes watches, policy/service/L2 reconciliation, health/metrics, and the socket server.
- `crates/pertisk-cni`: CNI executable. It reads CNI environment/stdin, passes ADD/CHECK with the network-namespace FD to the agent, and prints CNI JSON.
- `crates/pertiskctl`: diagnostic/control CLI over the same agent socket.
- `crates/pertisk-api`: typed `kcni.pertisk.tech/v1alpha1` CRD models and validation.
- `deploy/helm/pertisk-kcni`: production chart, including CRDs, DaemonSet, ConfigMap-generated CNI conflist, and RBAC.
- `deploy/crds`: CRD manifests to apply before upgrading a release that changes CRD schemas.
- `scripts`: destructive labs. `docs/architecture.md`, `docs/lab.md`, `docs/operations.md`, and `docs/troubleshooting.md` describe operational behavior.

At startup the agent creates state and socket directories, optionally initializes Kubernetes mode, installs the CNI plugin/conflist, loads or reuses pinned BPF maps/programs, opens persistent IPAM, reconciles allocations, then starts socket and Kubernetes-watch processing. CNI ADD/DEL/CHECK/STATUS/GC reach that socket; CNI ADD and CHECK transfer a netns FD using `SCM_RIGHTS`. `pertiskctl` uses newline-delimited JSON RPC but has no direct bpffs dependency.

## Datapath and ABI rules

The ABI types in `pertisk-common/src/abi.rs` are shared byte layouts between userspace and eBPF. Keep `#[repr(C)]`, field order, explicit padding, and layout tests in sync with any map-value change. Bump `MAP_ABI_VERSION` for incompatible pinned-map layout changes; old pinned state otherwise produces an ABI mismatch. Current pins live under `/sys/fs/bpf/pertisk`, with the agent socket at `/run/pertisk-kcni/agent.sock` and IPAM state at `/var/lib/pertisk-kcni/ipam.json`.

The TC programs cover host-veth, overlay, and uplink packet paths. Shared map names/program names are constants in `pertisk-common/src/constants.rs`; change both producer and consumer together. The default overlay is Geneve VNI 42. The agent derives overlay MTU from the underlay minus 50 and only accepts a smaller explicit `PERTISK_MTU`.

Do not assume non-Linux builds exercise the datapath: `pertisk-agent/src/bpf.rs` has a non-Linux stub for userspace compilation. Kubernetes readiness requires the eBPF object; a non-Kubernetes lab can start with its temporary kernel datapath when the object is absent.

## Kubernetes and Helm constraints

The DaemonSet is privileged, `hostNetwork`, and `hostPID`; it mounts bpffs, both netns directories, CNI host directories, runtime/IPAM state, and `/lib/modules`. The generated Helm conflist uses CNI 1.1.0 and chains `pertisk-cni` with `loopback`; the node image must supply `loopback`.

With the default `kubeProxyReplacement=true`, Helm deliberately fails unless `k8sServiceHost` is supplied. It must be a reachable API-server address, not the `kubernetes` ClusterIP, because the agent must start before service routing exists. The kind labs use the control-plane InternalIP. Helm installs CRDs only on first install and never upgrades or removes them; apply `deploy/crds/` before a CRD schema upgrade. If CRDs are absent, install with `--skip-crds --set crds.createCluster=false` and the agent falls back to ConfigMap settings.

IPv4 stays required. Enabling IPv6 requires `config.clusterCIDRv6` and uses an IPv4 underlay; IPv6 masquerade is not implemented. The default CNI installation is exclusive and can remove other CNI conflists, so do not run it on a node that should retain another CNI.

## Code and test patterns

Rust code uses `anyhow` for application errors, `thiserror` for structured IPAM errors, `tracing` for agent logs, `tokio` for async I/O, `serde` for JSON/Kubernetes objects, and `clap` for binaries. Keep platform-specific networking behind `cfg(target_os = "linux")` and preserve functional non-Linux stubs where a userspace build needs them.

Unit tests are colocated in `#[cfg(test)]` modules, with one CNI integration test under `crates/pertisk-cni/tests/`. Tests cover pure behavior such as IPAM persistence/idempotence, ABI layout, API validation, CNI parsing, policy compilation, and service/L2 logic. Prefer those seams for unit coverage; validate privileged packet paths with the existing labs rather than making ordinary unit tests require root.

CNI operations must preserve their explicit failure semantics: duplicate ADD returns the existing allocation, DEL for an unknown or already-gone netns succeeds, and CHECK verifies host-veth/map state. The socket accepts only root clients. Policy compilation must preserve last-known-good maps on failure and policy map replacement is intentionally fail-closed for selected endpoints.

## Validation and diagnostics

Use `pertiskctl status`, `endpoints`, `maps`, `policy <pod-ip>`, and `drops` from the node or DaemonSet for runtime inspection. Health endpoints are `/healthz` and `/readyz`; metrics are served on port 9962 by default. `/readyz` remains false when bpffs is not mounted correctly or when required eBPF/socket initialization has not completed.

The endpoint map is capped at 16,384 entries, so ADD can fail even when IPAM has addresses. Pinned programs can keep forwarding during an agent restart; removing a remote peer is designed to fail that CIDR closed.

## CI and release boundaries

Pull requests and pushes to `main` run formatting, clippy with `-D warnings`, userspace tests/build, Helm render checks, chart packaging, an independent eBPF build, and a runtime-image entrypoint smoke test. Pertisk CI is `.pertisk-ci.yaml`.

Release workflows build and publish the image and chart only from matching tags or manual dispatch. The tag must match `deploy/helm/pertisk-kcni/Chart.yaml`. Image/chart publishing requires credentials and changes remote state; do not run `make image-push` or `make helm-publish` unless explicitly requested. Image publishing intentionally builds into the local Docker engine then pushes with Docker because BuildKit `--push` previously failed against the configured registry.
