VERSION ?= 0.1.0
IMAGE ?= registry.tools.thaidevops.co/pertisk-kcni
DOCKER_BUILDER ?= pertisk-kcni-builder

.PHONY: build test build-ebpf image image-push kind-up kind-down fmt clippy lab-netns helm-lint lab-kind-helm lab-kind-hardening lab-kind-dual lab-kind-l2

build:
	cargo build --workspace --exclude pertisk-ebpf

test:
	cargo test --workspace --exclude pertisk-ebpf

fmt:
	cargo fmt --all

clippy:
	cargo clippy --workspace --exclude pertisk-ebpf --all-targets -- -D warnings

build-ebpf:
	docker build -f docker/Dockerfile.build -t $(DOCKER_BUILDER) .
	docker run --rm -v "$(CURDIR)":/work -w /work \
		-e PATH="/usr/local/cargo/bin:/usr/local/bin:/usr/bin:/bin" \
		-e CARGO_TARGET_DIR=/work/target/ebpf \
		$(DOCKER_BUILDER) \
		cargo +nightly build -Z build-std=core --release --target bpfel-unknown-none \
		--manifest-path crates/pertisk-ebpf/Cargo.toml

image:
	docker build -f docker/Dockerfile -t $(IMAGE):$(VERSION) -t $(IMAGE):dev .

image-push:
	docker push $(IMAGE):$(VERSION)

kind-up:
	kind create cluster --config deploy/kind/kind.yaml

kind-down:
	kind delete cluster --name pertisk-kcni

lab-netns: build
	sudo ./scripts/lab-netns.sh

helm-lint:
	helm lint --strict deploy/helm/pertisk-kcni --values deploy/helm/pertisk-kcni/values.kind.yaml
	helm template pertisk-kcni deploy/helm/pertisk-kcni \
		--namespace kube-system \
		--values deploy/helm/pertisk-kcni/values.kind.yaml >/dev/null
	helm template pertisk-kcni deploy/helm/pertisk-kcni \
		--namespace kube-system \
		--values deploy/helm/pertisk-kcni/values.kind.yaml \
		--skip-crds --set crds.createCluster=false >/dev/null
	helm template pertisk-kcni deploy/helm/pertisk-kcni \
		--namespace kube-system \
		--set kubeProxyReplacement=true \
		--set k8sServiceHost=pertisk-kcni-control-plane >/dev/null
	helm template pertisk-kcni deploy/helm/pertisk-kcni \
		--namespace kube-system \
		--set kubeProxyReplacement=true \
		--set k8sServiceHost=pertisk-kcni-control-plane \
		--set prometheus.enabled=true \
		--set prometheus.serviceMonitor.enabled=true | grep -q 'kind: ServiceMonitor'
	if helm template pertisk-kcni deploy/helm/pertisk-kcni \
		--namespace kube-system \
		--set kubeProxyReplacement=true >/dev/null; then \
		echo "expected kubeProxyReplacement without k8sServiceHost to fail" >&2; \
		exit 1; \
	fi

lab-kind-helm:
	./scripts/lab-kind-helm.sh

lab-kind-hardening:
	./scripts/lab-kind-hardening.sh

lab-kind-dual:
	./scripts/lab-kind-dual.sh

lab-kind-l2:
	./scripts/lab-kind-l2.sh
