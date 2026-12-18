# Runtime image for pertisk-kcni.
# The agent runs as root: CNI needs host netns, bpffs pins, and node CNI paths.
# Published images are Linux. macOS developers build this file through Docker.

FROM rust:1.88-bookworm AS builder

RUN apt-get update && apt-get install -y --no-install-recommends \
        clang llvm libelf-dev linux-libc-dev pkg-config make curl ca-certificates zstd \
    && rm -rf /var/lib/apt/lists/*

RUN rustup toolchain install nightly --component rust-src

RUN set -eux; \
    arch="$(uname -m)"; \
    case "$arch" in \
      x86_64) triple="x86_64-unknown-linux-musl" ;; \
      aarch64) triple="aarch64-unknown-linux-musl" ;; \
      *) echo "unsupported arch $arch" >&2; exit 1 ;; \
    esac; \
    curl -fsSL -o /tmp/bpf-linker.tar.zst \
      "https://github.com/aya-rs/bpf-linker/releases/latest/download/bpf-linker-${triple}.tar.zst"; \
    tar -xpf /tmp/bpf-linker.tar.zst -C /usr/local/bin; \
    chmod +x /usr/local/bin/bpf-linker; \
    bpf-linker --version

WORKDIR /src
COPY . .
RUN cargo build --release --workspace --exclude pertisk-ebpf \
    && cargo +nightly build -Z build-std=core --release --target bpfel-unknown-none \
        --manifest-path crates/pertisk-ebpf/Cargo.toml \
    && mkdir -p /out \
    && cp target/release/pertisk-agent target/release/pertisk-cni target/release/pertiskctl /out/ \
    && cp target/bpfel-unknown-none/release/pertisk-ebpf /out/pertisk-ebpf \
    && /out/pertisk-agent --version \
    && /out/pertiskctl --version

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends \
        ca-certificates iproute2 kmod util-linux \
    && rm -rf /var/lib/apt/lists/*
COPY --from=builder /out/pertisk-agent /usr/bin/pertisk-agent
COPY --from=builder /out/pertisk-cni /usr/bin/pertisk-cni
COPY --from=builder /out/pertisk-cni /opt/cni/bin/pertisk-cni
COPY --from=builder /out/pertiskctl /usr/bin/pertiskctl
COPY --from=builder /out/pertisk-ebpf /usr/lib/pertisk-kcni/pertisk-ebpf
USER root
ENTRYPOINT ["/usr/bin/pertisk-agent"]
CMD ["serve"]
