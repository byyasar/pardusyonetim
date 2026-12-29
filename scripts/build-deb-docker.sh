#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT_DIR"

if ! command -v docker >/dev/null 2>&1; then
  echo "Hata: 'docker' bulunamadi." >&2
  exit 1
fi

if ! docker info >/dev/null 2>&1; then
  echo "Hata: Docker daemon calismiyor. Once Docker Desktop'i baslatin." >&2
  exit 1
fi

IMAGE_TAG="etap-mys-deb-builder:bookworm"
PLATFORM="${DOCKER_PLATFORM:-linux/amd64}"

echo "==> Derleme imaji hazirlaniyor (${PLATFORM})..."
docker build --platform "${PLATFORM}" -t "${IMAGE_TAG}" -f deploy/deb/Dockerfile.bookworm .

echo "==> Konteyner icinde .deb paketi uretiliyor..."
docker run --rm --platform "${PLATFORM}" \
  -v "${ROOT_DIR}:/work" \
  -v "etap-mys-cargo-cache:/usr/local/cargo/registry" \
  -v "etap-mys-target-linux:/work/target" \
  "${IMAGE_TAG}" \
  bash scripts/build-deb.sh

echo ""
echo "==> Uretilen paketler:"
ls -lh "${ROOT_DIR}/dist/"*.deb
