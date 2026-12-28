#!/usr/bin/env bash
# Package the pertisk-kcni Helm chart and upload it to the Pertisk chart repository.
#
# Usage:
#   VERSION=0.1.0 ./build/publish-helm-kcni.sh
#   HELM_CHART_TOKEN=<jwt> VERSION=0.1.0 ./build/publish-helm-kcni.sh
#   VERSION=0.1.0 PACKAGE_ONLY=1 ./build/publish-helm-kcni.sh
#
# Auth (required unless PACKAGE_ONLY=1; one of):
#   HELM_CHART_TOKEN — Bearer JWT from chart repo login
#   HELM_USER + HELM_PASSWORD — login via /api/auth/login
#
# Env:
#   HELM_CHART_REPO_URL — default https://charts.tools.thaidevops.co
#   HELM_CHART_DIR      — default deploy/helm/pertisk-kcni
#   PACKAGE_ONLY        — 1 = skip upload
#   RELEASE_DIR         — default dist

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"

VERSION="${VERSION:-}"
HELM_CHART_REPO_URL="${HELM_CHART_REPO_URL:-https://charts.tools.thaidevops.co}"
HELM_CHART_DIR="${HELM_CHART_DIR:-deploy/helm/pertisk-kcni}"
PACKAGE_ONLY="${PACKAGE_ONLY:-0}"
RELEASE_DIR="${RELEASE_DIR:-dist}"

# Prefer an explicit VERSION, otherwise the current git tag.
if [ -z "$VERSION" ]; then
  VERSION="$(git -C "$REPO_ROOT" describe --tags --exact-match 2>/dev/null || true)"
  VERSION="${VERSION#v}"
fi
if [ -z "$VERSION" ]; then
  VERSION="$(git -C "$REPO_ROOT" describe --tags --abbrev=0 2>/dev/null || true)"
  VERSION="${VERSION#v}"
fi
if [ -z "$VERSION" ]; then
  echo "VERSION is required (pass VERSION= or check out a git tag)" >&2
  exit 1
fi

if ! printf '%s' "$VERSION" | grep -Eq '^[0-9]+\.[0-9]+\.[0-9]+([.-][0-9A-Za-z.-]+)?$'; then
  echo "VERSION must be a chart version such as 0.1.8, got: $VERSION" >&2
  exit 1
fi

# Kubernetes minor versions such as 1.38.0 must never become the chart version.
if printf '%s' "$VERSION" | grep -Eq '^1\.(2[0-9]|3[0-9])\.'; then
  echo "VERSION $VERSION looks like a Kubernetes version; use a chart release tag" >&2
  exit 1
fi

HELM_CHART_REPO_URL="${HELM_CHART_REPO_URL%/}"

if ! command -v helm >/dev/null 2>&1; then
  echo "helm CLI not found" >&2
  exit 1
fi

if [ "$PACKAGE_ONLY" != "1" ] && ! command -v curl >/dev/null 2>&1; then
  echo "curl not found" >&2
  exit 1
fi

auth_token() {
  if [ -n "${HELM_CHART_TOKEN:-}" ]; then
    printf '%s' "$HELM_CHART_TOKEN"
    return 0
  fi
  if [ -z "${HELM_USER:-}" ] || [ -z "${HELM_PASSWORD:-}" ]; then
    echo "Set HELM_CHART_TOKEN or HELM_USER + HELM_PASSWORD" >&2
    return 1
  fi
  local resp token
  resp="$(curl -fsS -X POST "${HELM_CHART_REPO_URL}/api/auth/login" \
    -H "Content-Type: application/json" \
    -d "{\"username\":\"${HELM_USER}\",\"password\":\"${HELM_PASSWORD}\"}")"
  token="$(printf '%s' "$resp" | python3 -c 'import json,sys; print(json.load(sys.stdin).get("token",""))')"
  if [ -z "$token" ]; then
    echo "Failed to obtain chart repo auth token" >&2
    return 1
  fi
  printf '%s' "$token"
}

helm lint --strict "$REPO_ROOT/$HELM_CHART_DIR" \
  --values "$REPO_ROOT/$HELM_CHART_DIR/values.kind.yaml"
helm template pertisk-kcni "$REPO_ROOT/$HELM_CHART_DIR" \
  --namespace kube-system \
  --values "$REPO_ROOT/$HELM_CHART_DIR/values.kind.yaml" >/dev/null
helm template pertisk-kcni "$REPO_ROOT/$HELM_CHART_DIR" \
  --namespace kube-system \
  --set kubeProxyReplacement=true \
  --set k8sServiceHost=pertisk-kcni-control-plane >/dev/null

WORKDIR="$(mktemp -d)"
trap 'rm -rf "$WORKDIR"' EXIT

cp -a "$REPO_ROOT/$HELM_CHART_DIR" "$WORKDIR/chart"

# Chart.yaml version/appVersion follow the git tag / VERSION.
python3 - "$WORKDIR/chart/Chart.yaml" "$VERSION" <<'PY'
from pathlib import Path
import sys

path = Path(sys.argv[1])
version = sys.argv[2]
lines = []
for line in path.read_text().splitlines(keepends=True):
    if line.startswith("version:"):
        lines.append(f"version: {version}\n")
    elif line.startswith("appVersion:"):
        lines.append(f'appVersion: "{version}"\n')
    else:
        lines.append(line)
path.write_text("".join(lines))
PY

# Empty image.tag follows Chart.appVersion after package.
python3 - "$WORKDIR/chart/values.yaml" <<'PY'
from pathlib import Path
import sys

path = Path(sys.argv[1])
text = path.read_text()
lines = text.splitlines(keepends=True)
out = []
in_image = False
image_indent = None
for line in lines:
    stripped = line.lstrip(" ")
    indent = len(line) - len(stripped)
    if stripped.startswith("image:") and indent == 0:
        in_image = True
        image_indent = indent
        out.append(line)
        continue
    if in_image and stripped and indent <= (image_indent or 0):
        in_image = False
    if in_image and stripped.startswith("tag:"):
        out.append(f"{' ' * indent}tag: \"\"\n")
        continue
    out.append(line)
path.write_text("".join(out))
PY

helm package "$WORKDIR/chart" \
  --version "$VERSION" \
  --app-version "$VERSION" \
  --destination "$WORKDIR"

CHART_TGZ="$WORKDIR/pertisk-kcni-${VERSION}.tgz"
if [ ! -f "$CHART_TGZ" ]; then
  echo "helm package did not produce $CHART_TGZ" >&2
  ls -la "$WORKDIR" >&2 || true
  exit 1
fi

mkdir -p "$REPO_ROOT/$RELEASE_DIR"
cp -f "$CHART_TGZ" "$REPO_ROOT/$RELEASE_DIR/"
echo "Packaged: $REPO_ROOT/$RELEASE_DIR/$(basename "$CHART_TGZ")"

if [ "$PACKAGE_ONLY" = "1" ]; then
  echo "PACKAGE_ONLY=1 — skipped chart repo upload."
  exit 0
fi

TOKEN="$(auth_token)"
echo "Uploading $(basename "$CHART_TGZ") to ${HELM_CHART_REPO_URL}..."

HTTP_CODE="$(curl -sS -o "$WORKDIR/upload.json" -w '%{http_code}' \
  -X POST "${HELM_CHART_REPO_URL}/api/charts" \
  -H "Authorization: Bearer ${TOKEN}" \
  -F "chart=@${CHART_TGZ}")"

if [ "$HTTP_CODE" -ge 200 ] && [ "$HTTP_CODE" -lt 300 ]; then
  cat "$WORKDIR/upload.json"
  echo ""
  echo "Published pertisk-kcni ${VERSION}"
  echo "Chart: ${HELM_CHART_REPO_URL}/charts/pertisk-kcni"
  echo "Install: helm repo add pertisk ${HELM_CHART_REPO_URL} && helm upgrade --install pertisk-kcni pertisk/pertisk-kcni --namespace kube-system --version ${VERSION}"
  exit 0
fi

echo "Upload failed (HTTP ${HTTP_CODE}):" >&2
cat "$WORKDIR/upload.json" >&2 || true
exit 1
