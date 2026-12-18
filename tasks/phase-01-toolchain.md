# Phase 1 — Workspace and toolchain

Make userspace and eBPF builds reproducible on Linux, with a Docker path from macOS.

**Depends on:** Phase 0  
**Exit:** userspace `cargo build` works; eBPF objects compile; CI builds both.

## Workspace

- [ ] Initialize git repo if needed
- [ ] Create Cargo workspace with members from Phase 0
- [ ] Add root `README.md` with build and lab prerequisites
- [ ] Add `rust-toolchain.toml` for stable userspace
- [ ] Pin nightly for eBPF builds (`rust-src` required)
- [ ] Add `.gitignore` for `target/`, lab artifacts, kubeconfig copies
- [ ] Add license file

## eBPF toolchain

- [ ] Document install of nightly + `rust-src`
- [ ] Document install of `bpf-linker` (`cargo binstall bpf-linker` or `cargo install bpf-linker`)
- [ ] Add `pertisk-ebpf` as `no_std` crate targeting `bpfel-unknown-none`
- [ ] Add `.cargo/config.toml` or xtask/Makefile so eBPF build flags are not hand-typed
- [ ] Build a hello/pass-through TC program and confirm an ELF object is produced
- [ ] Add `aya` + `aya-ebpf` versions and keep them aligned
- [ ] Add shared `pertisk-common` types with `#[repr(C)]` and no userspace-only fields in map ABI
- [ ] Optional: enable BTF debug flags for eBPF crates only

## Linux and macOS build path

- [ ] Linux: document packages (`clang`/`llvm` only if required by bpf-linker, `libelf`, kernel headers, `bpftool`)
- [ ] macOS: Dockerfile that installs Rust nightly, bpf-linker, and builds `pertisk-ebpf`
- [ ] Makefile or `justfile` targets: `build`, `build-ebpf`, `test`, `kind-up`, `kind-down`
- [ ] Leave a `Dockerfile` stub or note so Phase 15 can publish `registry.tools.thaidevops.co/pertisk-kcni`
- [ ] Confirm bpffs mount and `CONFIG_BPF`, `CONFIG_VETH`, overlay modules on the lab kernel
- [ ] Confirm the lab can run privileged containers (kind or VM)

## Userspace skeleton

- [ ] `pertisk-agent` binary that prints version and exits
- [ ] `pertisk-cni` binary that implements CNI VERSION only
- [ ] `pertiskctl` binary that prints version
- [ ] Shared error and logging crate or module (`tracing`)
- [ ] Config struct: CIDR, MTU, pin path, socket path, log level

## CI

- [ ] CI job builds userspace on Linux
- [ ] CI job builds eBPF on Linux with nightly + bpf-linker
- [ ] CI job runs unit tests that do not need root
- [ ] Cache cargo registry and target where practical

## Exit checklist

- [ ] `pertisk-ebpf` object builds in the documented Linux/Docker path
- [ ] All workspace binaries build
- [ ] A contributor on macOS can produce eBPF artifacts without a local Linux install
