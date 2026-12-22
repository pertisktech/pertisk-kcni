# Runtime image for pertisk-kcni.
# The agent runs as root: CNI needs host netns, bpffs pins, and node CNI paths.
# Published images are Linux (amd64, arm64) on a Wolfi runtime. macOS developers build this file through Docker.
#
# The builder runs on the build host's native platform and cross-compiles userspace
# binaries for TARGETARCH. The eBPF object is bpfel and identical on every arch.

FROM --platform=$BUILDPLATFORM node:22-bookworm-slim AS ui

WORKDIR /ui
COPY ui/package.json ui/package-lock.json ./
RUN npm ci --no-audit --no-fund
COPY ui/ ./
RUN npm run build

FROM --platform=$BUILDPLATFORM rust:1.88-bookworm AS builder

ARG TARGETARCH

RUN set -eux; \
    native="$(dpkg --print-architecture)"; \
    target="${TARGETARCH:-$native}"; \
    case "$target" in \
      amd64) triple="x86_64-unknown-linux-gnu"; gcc="gcc-x86-64-linux-gnu"; prefix="x86_64-linux-gnu" ;; \
      arm64) triple="aarch64-unknown-linux-gnu"; gcc="gcc-aarch64-linux-gnu"; prefix="aarch64-linux-gnu" ;; \
      *) echo "unsupported TARGETARCH $target" >&2; exit 1 ;; \
    esac; \
    cross=""; \
    if [ "$target" != "$native" ]; then cross="$gcc libc6-dev-${target}-cross"; fi; \
    apt-get update; \
    apt-get install -y --no-install-recommends \
        clang llvm libelf-dev linux-libc-dev pkg-config make curl ca-certificates zstd $cross; \
    rm -rf /var/lib/apt/lists/*; \
    printf '%s\n%s\n%s\n' "$triple" "$prefix" "$([ -n "$cross" ] && echo 1 || echo 0)" > /etc/pertisk-target

RUN rustup toolchain install nightly --component rust-src

RUN set -eux; \
    case "$(uname -m)" in \
      x86_64) triple="x86_64-unknown-linux-musl" ;; \
      aarch64) triple="aarch64-unknown-linux-musl" ;; \
      *) echo "unsupported build arch $(uname -m)" >&2; exit 1 ;; \
    esac; \
    curl -fsSL -o /tmp/bpf-linker.tar.zst \
      "https://github.com/aya-rs/bpf-linker/releases/latest/download/bpf-linker-${triple}.tar.zst"; \
    tar -xpf /tmp/bpf-linker.tar.zst -C /usr/local/bin; \
    chmod +x /usr/local/bin/bpf-linker; \
    bpf-linker --version

WORKDIR /src
COPY . .
RUN set -eux; \
    { read -r triple; read -r prefix; read -r cross; } < /etc/pertisk-target; \
    # rust-toolchain.toml selects the toolchain here, so add the target to it.
    rustup target add "$triple"; \
    if [ "$cross" = 1 ]; then \
      upper="$(echo "$triple" | tr 'a-z-' 'A-Z_')"; \
      lower="$(echo "$triple" | tr '-' '_')"; \
      export "CARGO_TARGET_${upper}_LINKER=${prefix}-gcc" "CC_${lower}=${prefix}-gcc" "AR_${lower}=${prefix}-ar"; \
    fi; \
    cargo build --release --target "$triple" --workspace --exclude pertisk-ebpf; \
    cargo +nightly build -Z build-std=core --release --target bpfel-unknown-none \
        --manifest-path crates/pertisk-ebpf/Cargo.toml; \
    mkdir -p /out; \
    for bin in pertisk-agent pertisk-cni pertiskctl pertisk-relay; do cp "target/$triple/release/$bin" /out/; done; \
    cp target/bpfel-unknown-none/release/pertisk-ebpf /out/pertisk-ebpf; \
    if [ "$cross" = 0 ]; then /out/pertisk-agent --version && /out/pertiskctl --version && /out/pertisk-relay --version; fi

# Wolfi: glibc, patched continuously, multi-arch. The agent only executes ip, modprobe,
# and mount; Debian slim carried hundreds of unfixed OS CVEs for packages it never uses.
FROM cgr.dev/chainguard/wolfi-base:latest
RUN apk upgrade --no-cache \
    && apk add --no-cache iproute2 kmod mount ca-certificates-bundle
COPY --from=builder /out/pertisk-agent /usr/bin/pertisk-agent
COPY --from=builder /out/pertisk-cni /usr/bin/pertisk-cni
COPY --from=builder /out/pertisk-cni /opt/cni/bin/pertisk-cni
COPY --from=builder /out/pertiskctl /usr/bin/pertiskctl
COPY --from=builder /out/pertisk-ebpf /usr/lib/pertisk-kcni/pertisk-ebpf
COPY --from=builder /out/pertisk-relay /usr/bin/pertisk-relay
COPY --from=ui /ui/dist /usr/share/pertisk-kcni/ui
USER root
ENTRYPOINT ["/usr/bin/pertisk-agent"]
CMD ["serve"]
