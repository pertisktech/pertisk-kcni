#!/usr/bin/env bash
# Build and push the pertisk-kcni runtime image.
#
# Usage:
#   VERSION=0.1.0 ./build/push-image.sh
#   VERSION=0.1.0 PUSH_LATEST=1 ./build/push-image.sh
#
# Auth (optional if docker is already logged in):
#   REGISTRY_USER + REGISTRY_PASSWORD
#   or HARBOR_USERNAME + HARBOR_PASSWORD
#
# Env:
#   IMAGE          default registry.tools.thaidevops.co/pertisk-tech/pertisk-kcni
#   PLATFORM       default linux/amd64
#   REGISTRY       default registry.tools.thaidevops.co
#   PUSH_LATEST    1 to also tag and push :latest

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"

VERSION="${VERSION:-}"
IMAGE="${IMAGE:-registry.tools.thaidevops.co/pertisk-tech/pertisk-kcni}"
PLATFORM="${PLATFORM:-linux/amd64}"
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

# Load into the local engine, then push with the Docker client.
# BuildKit --push has failed on this registry with digest_invalid.
build_args=(build --platform "$PLATFORM" -f "$DOCKERFILE" -t "${IMAGE}:${VERSION}")
if [ "$PUSH_LATEST" = "1" ]; then
  build_args+=(-t "${IMAGE}:latest")
fi
docker "${build_args[@]}" "$REPO_ROOT"

docker push "${IMAGE}:${VERSION}"
if [ "$PUSH_LATEST" = "1" ]; then
  docker push "${IMAGE}:latest"
fi

digest="$(docker inspect --format '{{range .RepoDigests}}{{println .}}{{end}}' "${IMAGE}:${VERSION}" | awk 'NF { print; exit }')"
echo "Pushed ${IMAGE}:${VERSION}"
if [ -n "$digest" ]; then
  echo "Digest: $digest"
fi
