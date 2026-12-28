CHART ?= deploy/helm/pertisk-kcni
CHART_VERSION := $(shell awk '/^version:/{print $$2; exit}' $(CHART)/Chart.yaml)
GIT_VERSION := $(shell git describe --tags --exact-match 2>/dev/null || git describe --tags --abbrev=0 2>/dev/null)
GIT_VERSION := $(patsubst v%,%,$(GIT_VERSION))
VERSION ?= $(if $(GIT_VERSION),$(GIT_VERSION),$(CHART_VERSION))
IMAGE ?= registry.tools.thaidevops.co/pertisk-tech/pertisk-kcni
DOCKER_BUILDER ?= pertisk-kcni-builder
PLATFORM ?=
IMAGE_PLATFORM_ARGS = $(if $(PLATFORM),--platform $(PLATFORM),)
HELM_PACKAGE_DIR ?= dist
HELM_CHART_REPO_URL ?= https://charts.tools.thaidevops.co

.PHONY: build test build-ebpf image image-test image-push \
	helm-package package-helm helm-publish release-helm publish-helm helm-release \
	kind-up kind-down fmt clippy lab-netns helm-lint \
	lab-kind-helm lab-kind-hardening lab-kind-dual lab-kind-l2 \
	create-tag delete-tag retag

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
	docker build $(IMAGE_PLATFORM_ARGS) -f Dockerfile -t $(IMAGE):$(VERSION) -t $(IMAGE):dev .

image-test: image
	docker run --rm --entrypoint /usr/bin/pertisk-agent $(IMAGE):$(VERSION) --version
	docker run --rm --entrypoint /usr/bin/pertiskctl $(IMAGE):$(VERSION) --version
	docker run --rm --entrypoint /usr/bin/pertisk-relay $(IMAGE):$(VERSION) --version
	docker run --rm --entrypoint /bin/sh $(IMAGE):$(VERSION) -c 'test -s /usr/share/pertisk-kcni/ui/index.html'

image-push:
	VERSION=$(VERSION) IMAGE=$(IMAGE) PLATFORMS=$(if $(PLATFORM),$(PLATFORM),linux/amd64,linux/arm64) ./build/push-image.sh

helm-package package-helm:
	VERSION=$(VERSION) PACKAGE_ONLY=1 HELM_CHART_DIR=$(CHART) RELEASE_DIR=$(HELM_PACKAGE_DIR) ./build/publish-helm-kcni.sh

helm-publish release-helm publish-helm helm-release:
	VERSION=$(VERSION) PACKAGE_ONLY=0 HELM_CHART_DIR=$(CHART) RELEASE_DIR=$(HELM_PACKAGE_DIR) \
		HELM_CHART_REPO_URL=$(HELM_CHART_REPO_URL) ./build/publish-helm-kcni.sh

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
		--set k8sServiceHost=pertisk-kcni-control-plane \
		--set flows.enabled=true --set relay.enabled=true \
		--set relay.ingress.enabled=true --set relay.ingress.host=kcni.example.com \
		--set relay.password=lab-password | grep -q 'name: pertisk-relay-auth'
	helm template pertisk-kcni deploy/helm/pertisk-kcni \
		--namespace kube-system \
		--set k8sServiceHost=pertisk-kcni-control-plane \
		--set flows.enabled=true --set relay.enabled=true \
		--set relay.password=lab-password \
		--show-only templates/helm-values.yaml | grep -q "password: '\*\*\*\*\*\*\*\*'"
	helm template pertisk-kcni deploy/helm/pertisk-kcni \
		--namespace kube-system \
		--set kubeProxyReplacement=true \
		--set k8sServiceHost=pertisk-kcni-control-plane \
		--set prometheus.enabled=true \
		--set prometheus.serviceMonitor.enabled=true | grep -q 'kind: ServiceMonitor'
	helm template pertisk-kcni deploy/helm/pertisk-kcni \
		--namespace kube-system \
		--set kubeProxyReplacement=true \
		--set k8sServiceHost=pertisk-kcni-control-plane \
		--set imagePullSecrets[0].name=pertisk-registry | grep -q 'name: pertisk-registry'
	helm template pertisk-kcni deploy/helm/pertisk-kcni \
		--namespace kube-system \
		--set kubeProxyReplacement=true \
		--set k8sServiceHost=pertisk-kcni-control-plane | grep -q 'registry.tools.thaidevops.co/pertisk-tech/pertisk-kcni:$(CHART_VERSION)'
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

create-tag:
ifndef TAG
	$(error TAG is not set. Usage: make create-tag TAG=0.1.8)
endif
	git tag $(TAG)
	git push origin $(TAG)

delete-tag:
ifndef TAG
	$(error TAG is not set. Usage: make delete-tag TAG=0.1.8)
endif
	-git tag -d $(TAG)
	-git push origin -d $(TAG)

# Delete and recreate a tag (force update). Use after amending a release commit.
# Usage: make retag TAG=v1.0.0
retag:
ifndef TAG
	$(error TAG is not set. Usage: make retag TAG=v1.0.0)
endif
	@echo "Recreating tag $(TAG)..."
	@echo "Deleting local tag (if exists)..."
	-git tag -d $(TAG) 2>/dev/null || true
	@echo "Deleting remote tag (if exists)..."
	-git push origin -d $(TAG) 2>/dev/null || true
	@echo "Creating new tag $(TAG)..."
	git tag $(TAG)
	@echo "Pushing tag $(TAG) to origin..."
	git push origin $(TAG)
	@echo "✓ Tag $(TAG) created and pushed successfully"

clean-tag: retag