# Phase 15 — Docker image and Helm chart publish

Build the runtime image, push it to the Pertisk registry, and publish the Helm chart.

**Depends on:** Phase 1 for the first Dockerfile. First cluster-ready publish waits for the Phase 6 chart and agent image.  
**Image:** `registry.tools.thaidevops.co/pertisk-tech/pertisk-kcni`  
**Chart repo:** [https://charts.tools.thaidevops.co](https://charts.tools.thaidevops.co)  
**Exit:** `docker pull registry.tools.thaidevops.co/pertisk-tech/pertisk-kcni:<tag>` works; `helm search repo pertisk/pertisk-kcni` shows the published version; a cluster can install from that chart.

Do not commit registry or chart-repo passwords. Pass them as environment variables.

## Registries

| Artifact | Location |
| --- | --- |
| Container image | `registry.tools.thaidevops.co/pertisk-tech/pertisk-kcni:<tag>` |
| Helm chart | `pertisk/pertisk-kcni` from `https://charts.tools.thaidevops.co` |

Image tags:

- `0.1.0` (or the release version)
- `latest` only for the current release, optional
- git SHA tag for lab builds, optional

Chart `version` and `appVersion` follow the image tag. Empty `image.tag` in values means use `Chart.appVersion`.

## Auth

Docker registry uses Bearer token auth (`/v2/` returns 401 without login).

```bash
echo "$REGISTRY_PASSWORD" | docker login registry.tools.thaidevops.co \
  -u "$REGISTRY_USER" --password-stdin
```

Helm chart upload uses the Pertisk Chart API:

```bash
# login → JWT
curl -fsS -X POST https://charts.tools.thaidevops.co/api/auth/login \
  -H "Content-Type: application/json" \
  -d "{\"username\":\"$HELM_USER\",\"password\":\"$HELM_PASSWORD\"}"

# upload packaged chart
curl -fsS -X POST https://charts.tools.thaidevops.co/api/charts \
  -H "Authorization: Bearer $HELM_CHART_TOKEN" \
  -F "chart=@pertisk-kcni-<version>.tgz"
```

Env names used by other Pertisk publish scripts: `HELM_USER`, `HELM_PASSWORD`, or `HELM_CHART_TOKEN`. Registry: `REGISTRY_USER`, `REGISTRY_PASSWORD`.

## Dockerfile

- [x] Add `Dockerfile` (and `.dockerignore`) that builds eBPF + userspace on Linux
- [x] Multi-stage: builder with nightly, `rust-src`, `bpf-linker`; runtime image with `pertisk-agent`, `pertisk-cni`, `pertiskctl`
- [x] Runtime image is Linux `amd64` first; add `arm64` when the lab needs it
- [x] Image runs as root in lab (CNI needs host netns and bpffs); document why
- [x] `pertisk-agent --version` works in the built image
- [x] macOS developers build through Docker; the published image is Linux only

## Image build and push

- [x] Make/just targets: `image`, `image-push`
- [x] Tag as `registry.tools.thaidevops.co/pertisk-tech/pertisk-kcni:<version>`
- [x] `docker login` before push
- [x] Push with the Docker engine client. Sibling Pertisk builds found that BuildKit `--push` can fail on this registry with `digest_invalid`; if that happens, `docker buildx build --load` (or export/load) then `docker push`
- [x] `docker pull` the pushed tag on a clean machine or kind node
- [x] Record the image digest in the release notes

Example:

```bash
VERSION=0.1.0
IMAGE=registry.tools.thaidevops.co/pertisk-tech/pertisk-kcni

docker build -t "${IMAGE}:${VERSION}" -t "${IMAGE}:latest" .
docker push "${IMAGE}:${VERSION}"
docker push "${IMAGE}:latest"
```

## Helm chart package and upload

- [x] Chart `values.yaml` default `image.repository` is `registry.tools.thaidevops.co/pertisk-tech/pertisk-kcni`
- [x] `helm lint` and `helm template` before package
- [x] `helm package deploy/helm/pertisk-kcni --version <version> --app-version <version>`
- [x] Add `build/publish-helm-kcni.sh` modeled on other Pertisk charts: login, package, `POST /api/charts`
- [x] Upload requires auth; unauthenticated upload must fail
- [x] Confirm `https://charts.tools.thaidevops.co/index.yaml` lists `pertisk-kcni`
- [x] Confirm the chart artifact URL returns the `.tgz`

## Install from the published artifacts

```bash
helm repo add pertisk https://charts.tools.thaidevops.co
helm repo update

helm upgrade --install pertisk-kcni pertisk/pertisk-kcni \
  --namespace kube-system \
  --version <version> \
  --set k8sServiceHost=<api-host> \
  --set k8sServicePort=6443
```

- [x] Document the published install path next to the local kind/`helm upgrade --install ./deploy/helm/...` path
- [x] If the registry requires pull auth, document `imagePullSecrets` in values
- [x] kind lab may still `kind load` a local tag; published installs pull from the registry

## CI / release

- [x] CI builds the image on Linux
- [x] Release job (tag or manual) logs in, pushes the image, packages the chart, uploads the chart
- [x] Secrets live in CI, not in git
- [x] Failed push or upload fails the job

## Exit checklist

- [x] Image `registry.tools.thaidevops.co/pertisk-tech/pertisk-kcni:<version>` is pullable
- [x] Chart `pertisk-kcni` version `<version>` is listed on [charts.tools.thaidevops.co](https://charts.tools.thaidevops.co)
- [x] `helm install` from the repo starts the DaemonSet using that image
- [x] Publish docs name the env vars and omit passwords
