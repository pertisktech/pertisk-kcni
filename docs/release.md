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
VERSION=0.1.0 make helm-package
VERSION=0.1.0 make helm-publish
```

`make helm-package` lints, templates, and writes `dist/pertisk-kcni-<version>.tgz`. `make helm-publish` uploads that package. Unauthenticated `POST /api/charts` must fail.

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
  --version 0.1.0 \
  --set k8sServiceHost=<api-host> \
  --set k8sServicePort=6443 \
  --set imagePullSecrets[0].name=pertisk-registry
```

kind labs still build a local tag and `kind load` it. See the local Helm path in the README.

Chart values, L2, dual-stack, CRD upgrade, and uninstall notes live in [deploy/helm/pertisk-kcni/README.md](../deploy/helm/pertisk-kcni/README.md). The README ships inside the chart package, so `helm show readme pertisk/pertisk-kcni` prints it.

## CI

CI builds the runtime image on Linux and checks `pertisk-agent --version`.

The Release workflow (`.github/workflows/release.yml`) runs on a pushed tag such as `0.2.0` or `v0.2.0`, or from **Run workflow** with a `version` input. It:

1. Logs in to the registry, builds `linux/amd64` and `linux/arm64`, and pushes the `<version>` and `latest` manifest lists. It runs `pertisk-agent --version` on each architecture and records the manifest-list digest.
2. Packages the chart at the same version and uploads it to the chart repo.
3. Creates the GitHub Release for the tag. Assets are `pertisk-kcni-<version>.tgz` and its `.sha256`. Notes list the image, digest, chart repo, and install command, followed by generated commit notes.

A rerun for an existing release replaces its notes and assets. A manual run with a tag that does not exist yet creates the tag at the run commit. A failed push, upload, or release step fails the job.

Cut a release:

```bash
# bump deploy/helm/pertisk-kcni/Chart.yaml version and appVersion first
git tag 0.2.0
git push origin 0.2.0
gh run watch "$(gh run list --workflow Release --limit 1 --json databaseId -q '.[0].databaseId')"
gh release view 0.2.0
```

Repository secrets (Settings → Secrets and variables → Actions):

| Secret | Use |
| --- | --- |
| `REGISTRY_USER` / `REGISTRY_PASSWORD` | Registry push; `HARBOR_USERNAME` / `HARBOR_PASSWORD` also work |
| `HELM_CHART_TOKEN` | Chart upload Bearer token; or set `HELM_USER` / `HELM_PASSWORD` |

The GitHub Release uses the workflow `GITHUB_TOKEN` with `contents: write`. It needs no extra secret.
