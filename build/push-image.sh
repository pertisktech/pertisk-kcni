#!/usr/bin/env bash
# Build and push the pertisk-kcni runtime image for one or more Linux platforms.
#
# Each platform is built into the local engine, pushed as <version>-<arch> with the
# Docker client, then joined into a multi-arch manifest list <version> (and latest).
# BuildKit --push has failed on this registry with digest_invalid.
#
# Usage:
#   VERSION=0.1.0 ./build/push-image.sh
#   VERSION=0.1.0 PUSH_LATEST=1 ./build/push-image.sh
#   VERSION=0.1.0 PLATFORMS=linux/arm64 ./build/push-image.sh
#
# Auth (optional if docker is already logged in):
#   REGISTRY_USER + REGISTRY_PASSWORD
#   or HARBOR_USERNAME + HARBOR_PASSWORD
#
# Env:
#   IMAGE          default registry.tools.thaidevops.co/pertisk-tech/pertisk-kcni
#   PLATFORMS      default linux/amd64,linux/arm64 (PLATFORM is accepted for one platform)
#   REGISTRY       default registry.tools.thaidevops.co
#   PUSH_LATEST    1 to also push the :latest manifest list

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"

VERSION="${VERSION:-}"
IMAGE="${IMAGE:-registry.tools.thaidevops.co/pertisk-tech/pertisk-kcni}"
PLATFORMS="${PLATFORMS:-${PLATFORM:-linux/amd64,linux/arm64}}"
REGISTRY="${REGISTRY:-registry.tools.thaidevops.co}"
PUSH_LATEST="${PUSH_LATEST:-0}"
DOCKERFILE="${DOCKERFILE:-$REPO_ROOT/Dockerfile}"

if [ -z "$VERSION" ]; then
  echo "VERSION is required (e.g. 0.1.0)" >&2
  exit 1
fi

if ! command -v docker >/dev/null 2>&1; then
  echo "docker CLI not found" >&2
  exit 1
fi

registry_user="${REGISTRY_USER:-${HARBOR_USERNAME:-}}"
registry_password="${REGISTRY_PASSWORD:-${HARBOR_PASSWORD:-}}"
if [ -n "$registry_user" ] && [ -n "$registry_password" ]; then
  echo "$registry_password" | docker login "$REGISTRY" -u "$registry_user" --password-stdin
fi

arch_refs=()
IFS=',' read -r -a platform_list <<< "$PLATFORMS"
for platform in "${platform_list[@]}"; do
  platform="$(echo "$platform" | tr -d ' ')"
  arch="${platform#linux/}"
  ref="${IMAGE}:${VERSION}-${arch}"
  echo "Building ${ref} (${platform})"
  # Plain image manifests: attestations would turn each push into an index,
  # which `docker manifest create` cannot use as a member.
  docker build --platform "$platform" --provenance=false --sbom=false \
    -f "$DOCKERFILE" -t "$ref" "$REPO_ROOT"
  docker push "$ref"
  arch_refs+=("$ref")
done

push_manifest() {
  local list="$1"
  docker manifest rm "$list" >/dev/null 2>&1 || true
  docker manifest create "$list" "${arch_refs[@]}" >&2
  docker manifest push --purge "$list" | grep -Eo 'sha256:[0-9a-f]{64}' | tail -n 1
}

digest="$(push_manifest "${IMAGE}:${VERSION}")"
if [ "$PUSH_LATEST" = "1" ]; then
  push_manifest "${IMAGE}:latest" >/dev/null
fi

echo "Pushed ${IMAGE}:${VERSION} for ${PLATFORMS}"
if [ -n "$digest" ]; then
  echo "Digest: ${IMAGE}@${digest}"
fi
