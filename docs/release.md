# Image and chart publish

Published artifacts:

| Artifact | Location |
| --- | --- |
| Container image | `registry.tools.thaidevops.co/pertisk-tech/pertisk-kcni:<version>` |
| Helm chart | `pertisk/pertisk-kcni` from `https://charts.tools.thaidevops.co` |

The runtime image is Linux, published for `linux/amd64` and `linux/arm64` as one multi-arch tag. The Dockerfile builder runs on the build host's native platform and cross-compiles the userspace binaries, so neither architecture compiles under emulation. The eBPF object (`bpfel`) is the same on both. macOS builds the same Dockerfile through Docker.

The runtime base is Wolfi (`cgr.dev/chainguard/wolfi-base`) with only `iproute2`, `kmod`, `mount`, and CA certificates, the programs the agent runs. Each build runs `apk upgrade`, so a rebuild picks up OS fixes. Check with `trivy image <image>` and `cargo audit`.

The image runs as root. The agent must enter host netns, pin programs on bpffs, and install `pertisk-cni` on the node.

Empty `image.tag` in chart values uses `Chart.appVersion`. Keep the image tag, chart `version`, and `appVersion` on the same release number.

## Auth

Do not commit registry or chart-repo passwords. Pass them as environment variables.

```bash
echo "$REGISTRY_PASSWORD" | docker login registry.tools.thaidevops.co \
  -u "$REGISTRY_USER" --password-stdin
```

Helm chart upload uses `HELM_CHART_TOKEN`, or `HELM_USER` plus `HELM_PASSWORD`. Registry login also accepts `HARBOR_USERNAME` and `HARBOR_PASSWORD`.

If a cluster cannot pull anonymously, create a pull secret and set:

```yaml
imagePullSecrets:
  - name: pertisk-registry
```

## Build and push

```bash
make image
make image-test

VERSION=0.1.0 make image-push
```

`make image` builds the native Docker platform so a local kind lab can load the image. `make image-push` builds each platform into the local engine and pushes it as `<version>-amd64` and `<version>-arm64` with `docker push`. It then joins them into the `<version>` manifest list with `docker manifest`. That avoids BuildKit `--push`, which has returned `digest_invalid` on this registry. Use `PLATFORM=linux/amd64 make image-push` for a single architecture.

Record the printed image digest in the release notes.

Published `0.1.0` (pushed before the move to the `pertisk-tech` project, at `registry.tools.thaidevops.co/pertisk-kcni:0.1.0`):

- Image: `registry.tools.thaidevops.co/pertisk-tech/pertisk-kcni:0.1.0`
- Digest: `sha256:928e3ae8e835b6dc14a2a579c3912ea1809e599cb51b320701ed1ba5faf0bcbd`
- Platform: `linux/amd64`

The registry requires pull authentication. Cluster installs need `imagePullSecrets`.

## Package and upload the chart

```bash
make package-helm
make release-helm
```

`VERSION` defaults to `deploy/helm/pertisk-kcni/Chart.yaml` `version`. `make package-helm` (also `make helm-package`) lints, templates, and writes `dist/pertisk-kcni-<version>.tgz`. `make release-helm` (also `make helm-publish`) uploads that package. Packaging fails when `VERSION` does not match `Chart.yaml`, or when the version looks like a Kubernetes release such as `1.38.0`. Unauthenticated `POST /api/charts` must fail.

Confirm:

```bash
curl -fsS https://charts.tools.thaidevops.co/index.yaml | grep pertisk-kcni
```

## Install from the published chart

```bash
helm repo add pertisk https://charts.tools.thaidevops.co
helm repo update

helm upgrade --install pertisk-kcni pertisk/pertisk-kcni \
  --namespace kube-system \
  --version 0.1.7 \
  --set k8sServiceHost=<api-host> \
  --set k8sServicePort=6443 \
  --set imagePullSecrets[0].name=pertisk-registry
```

kind labs still build a local tag and `kind load` it. See the local Helm path in the README.

Chart values, L2, dual-stack, CRD upgrade, and uninstall notes live in [deploy/helm/pertisk-kcni/README.md](../deploy/helm/pertisk-kcni/README.md). The README ships inside the chart package, so `helm show readme pertisk/pertisk-kcni` prints it.

## CI

GitHub CI (`.github/workflows/ci.yml`) runs on pull requests and pushes to `main`. It lints the chart with `make helm-lint` and packages `dist/pertisk-kcni-<version>.tgz`. The image job still builds the runtime image and checks `pertisk-agent --version`.

Pertisk CI (`.pertisk-ci.yaml`) follows the same split as `pertisk-kos-scaler`: test and Helm lint, package the chart on `main`, and on a version tag push the multi-arch image and upload the chart.

The Release workflow (`.github/workflows/release.yml`) runs on a pushed tag such as `0.2.0` or `v0.2.0`, or from **Run workflow** with a `version` input. Jobs run in order:

1. **Test:** resolve the version, require it to match `Chart.yaml`, run userspace tests, and `make helm-lint`.
2. **Docker:** log in to the registry, build `linux/amd64` and `linux/arm64`, and push the `<version>` and `latest` manifest lists. It runs `pertisk-agent --version` on each architecture and records the manifest-list digest.
3. **Helm:** package the chart, upload it when `HELM_CHART_TOKEN` or `HELM_USER`/`HELM_PASSWORD` is set, and create the GitHub Release. Assets are `pertisk-kcni-<version>.tgz` and its `.sha256`. Notes list the image, digest, chart repo, and install command, followed by generated commit notes.

A rerun for an existing release replaces its notes and assets. A failed test, push, upload, or release step fails the job. Always pass `--version` on install so Helm does not pick a stray chart version.

Cut a release:

```bash
# bump deploy/helm/pertisk-kcni/Chart.yaml version and appVersion first
make create-tag TAG=0.2.0
gh run watch "$(gh run list --workflow Release --limit 1 --json databaseId -q '.[0].databaseId')"
gh release view 0.2.0
```

Repository secrets (Settings → Secrets and variables → Actions):

| Secret | Use |
| --- | --- |
| `REGISTRY_USER` / `REGISTRY_PASSWORD` | Registry push; `HARBOR_USERNAME` / `HARBOR_PASSWORD` also work |
| `HELM_CHART_TOKEN` | Chart upload Bearer token; or set `HELM_USER` / `HELM_PASSWORD` |

The GitHub Release uses the workflow `GITHUB_TOKEN` with `contents: write`. It needs no extra secret.
