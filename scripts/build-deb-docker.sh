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

IMAGE_TAG="etap-mys-deb-builder:bookworm-cross"

echo "==> Native derleme imaji hazirlaniyor (Bookworm -> linux/amd64 cross)..."
docker build -t "${IMAGE_TAG}" -f deploy/deb/Dockerfile.bookworm .

echo "==> Konteyner icinde amd64 .deb paketi uretiliyor..."
docker run --rm \
  -e CARGO_BUILD_TARGET=x86_64-unknown-linux-gnu \
  -e CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER=x86_64-linux-gnu-gcc \
  -e CC_x86_64_unknown_linux_gnu=x86_64-linux-gnu-gcc \
  -e CXX_x86_64_unknown_linux_gnu=x86_64-linux-gnu-g++ \
  -e AR_x86_64_unknown_linux_gnu=x86_64-linux-gnu-ar \
  -e PKG_CONFIG_ALLOW_CROSS=1 \
  -e PKG_CONFIG_PATH=/usr/lib/x86_64-linux-gnu/pkgconfig \
  -v "${ROOT_DIR}:/work" \
  -v "etap-mys-cargo-cache:/usr/local/cargo/registry" \
  -v "etap-mys-target-linux:/work/target" \
  "${IMAGE_TAG}" \
  bash scripts/build-deb.sh

echo ""
echo "==> Uretilen Linux amd64 paket ve binary'ler:"
ls -lh "${ROOT_DIR}/dist/"*.deb "${ROOT_DIR}/dist/linux/"
