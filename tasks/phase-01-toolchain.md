# Phase 1 — Workspace and toolchain

Make userspace and eBPF builds reproducible on Linux, with a Docker path from macOS.

**Depends on:** Phase 0  
**Exit:** userspace `cargo build` works; eBPF objects compile; CI builds both.

## Workspace

- [x] Initialize git repo if needed
- [x] Create Cargo workspace with members from Phase 0
- [x] Add root `README.md` with build and lab prerequisites
- [x] Add `rust-toolchain.toml` for stable userspace
- [x] Pin nightly for eBPF builds (`rust-src` required)
- [x] Add `.gitignore` for `target/`, lab artifacts, kubeconfig copies
- [x] Add license file

## eBPF toolchain

- [x] Document install of nightly + `rust-src`
- [x] Document install of `bpf-linker` (`cargo binstall bpf-linker` or `cargo install bpf-linker`)
- [x] Add `pertisk-ebpf` as `no_std` crate targeting `bpfel-unknown-none`
- [x] Add `.cargo/config.toml` or xtask/Makefile so eBPF build flags are not hand-typed
- [x] Build a hello/pass-through TC program and confirm an ELF object is produced
- [x] Add `aya` + `aya-ebpf` versions and keep them aligned
- [x] Add shared `pertisk-common` types with `#[repr(C)]` and no userspace-only fields in map ABI
- [ ] Optional: enable BTF debug flags for eBPF crates only

## Linux and macOS build path

- [x] Linux: document packages (`clang`/`llvm` only if required by bpf-linker, `libelf`, kernel headers, `bpftool`)
- [x] macOS: Dockerfile that installs Rust nightly, bpf-linker, and builds `pertisk-ebpf`
- [x] Makefile or `justfile` targets: `build`, `build-ebpf`, `test`, `kind-up`, `kind-down`
- [x] Leave a `Dockerfile` stub or note so Phase 15 can publish `registry.tools.thaidevops.co/pertisk-tech/pertisk-kcni`
- [x] Confirm bpffs mount and `CONFIG_BPF`, `CONFIG_VETH` on the lab kernel; Geneve/VXLAN modules are checked in Phase 5
- [x] Confirm the lab can run privileged containers (kind or VM)

## Userspace skeleton

- [x] `pertisk-agent` binary that prints version and exits
- [x] `pertisk-cni` binary that implements CNI VERSION only
- [x] `pertiskctl` binary that prints version
- [x] Shared error and logging crate or module (`tracing`)
- [x] Config struct: CIDR, MTU, pin path, socket path, log level

## CI

- [x] CI job builds userspace on Linux
- [x] CI job builds eBPF on Linux with nightly + bpf-linker
- [x] CI job runs unit tests that do not need root
- [x] Cache cargo registry and target where practical

## Exit checklist

- [x] `pertisk-ebpf` object builds in the documented Linux/Docker path
- [x] All workspace binaries build
- [x] A contributor on macOS can produce eBPF artifacts without a local Linux install
