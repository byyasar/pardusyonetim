#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT_DIR"

if ! command -v dpkg-deb >/dev/null 2>&1; then
  echo "Hata: 'dpkg-deb' bulunamadi. Bu betik Pardus/Debian uzerinde veya ./scripts/build-deb-docker.sh ile calistirilmalidir." >&2
  exit 1
fi

VERSION="$(awk -F'"' '/^version = / { print $2; exit }' Cargo.toml)"
if [ -z "$VERSION" ]; then
  VERSION="0.1.0"
fi

TARGET_TRIPLE="${CARGO_BUILD_TARGET:-}"
HOST_ARCH="$(dpkg --print-architecture 2>/dev/null || echo amd64)"
PKG_NAME="etap-mys-agent"
OUT_DIR="${ROOT_DIR}/dist"
STAGE_DIR="$(mktemp -d)"
trap 'rm -rf "$STAGE_DIR"' EXIT

if [ -n "$TARGET_TRIPLE" ]; then
  case "$TARGET_TRIPLE" in
    x86_64-unknown-linux-gnu)
      ARCH="amd64"
      STRIP_BIN="${STRIP_BIN:-x86_64-linux-gnu-strip}"
      ;;
    aarch64-unknown-linux-gnu)
      ARCH="arm64"
      STRIP_BIN="${STRIP_BIN:-aarch64-linux-gnu-strip}"
      ;;
    *)
      ARCH="$HOST_ARCH"
      STRIP_BIN="${STRIP_BIN:-strip}"
      ;;
  esac
  BIN_DIR="target/${TARGET_TRIPLE}/release"
  echo "==> Rust release derlemesi baslatiliyor (target=${TARGET_TRIPLE}, agent + popup)..."
  cargo build --release --target "${TARGET_TRIPLE}" -p agent -p popup
else
  ARCH="$HOST_ARCH"
  STRIP_BIN="${STRIP_BIN:-strip}"
  BIN_DIR="target/release"
  echo "==> Rust release derlemesi baslatiliyor (agent + popup)..."
  cargo build --release -p agent -p popup
fi

PKG_ROOT="${STAGE_DIR}/${PKG_NAME}_${VERSION}_${ARCH}"
mkdir -p \
  "${PKG_ROOT}/DEBIAN" \
  "${PKG_ROOT}/usr/bin" \
  "${PKG_ROOT}/etc/etap-mys" \
  "${PKG_ROOT}/etc/xdg/autostart" \
  "${PKG_ROOT}/lib/systemd/system"

install -m 0755 "${BIN_DIR}/agent" "${PKG_ROOT}/usr/bin/etap-mys-agent"
install -m 0755 "${BIN_DIR}/popup" "${PKG_ROOT}/usr/bin/etap-mys-popup"

if command -v "${STRIP_BIN}" >/dev/null 2>&1; then
  "${STRIP_BIN}" --strip-unneeded "${PKG_ROOT}/usr/bin/etap-mys-agent" "${PKG_ROOT}/usr/bin/etap-mys-popup" || true
fi

install -m 0600 "deploy/deb/agent/agent.env" "${PKG_ROOT}/etc/etap-mys/agent.env"
install -m 0644 "deploy/deb/agent/etap-mys-tray.desktop" "${PKG_ROOT}/etc/xdg/autostart/etap-mys-tray.desktop"
install -m 0644 "deploy/deb/agent/etap-mys-agent.service" "${PKG_ROOT}/lib/systemd/system/etap-mys-agent.service"
install -m 0755 "deploy/deb/agent/postinst" "${PKG_ROOT}/DEBIAN/postinst"
install -m 0755 "deploy/deb/agent/prerm" "${PKG_ROOT}/DEBIAN/prerm"
install -m 0755 "deploy/deb/agent/postrm" "${PKG_ROOT}/DEBIAN/postrm"

cat > "${PKG_ROOT}/DEBIAN/conffiles" <<'EOF'
/etc/etap-mys/agent.env
EOF

INSTALLED_SIZE="$(du -sk "${PKG_ROOT}" | awk '{print $1}')"

cat > "${PKG_ROOT}/DEBIAN/control" <<EOF
Package: ${PKG_NAME}
Version: ${VERSION}
Section: admin
Priority: optional
Architecture: ${ARCH}
Installed-Size: ${INSTALLED_SIZE}
Maintainer: ETAP MYS Gelistiricileri <etap-mys@localhost>
Depends: libc6, libasound2, libdbus-1-3, libx11-6, libxcb1, libxkbcommon0, libgl1, systemd
Recommends: zenity | kdialog, chromium | firefox-esr, dconf-cli
Suggests: x11vnc, ethtool
Description: ETAP MYS Tahta Ajani ve Dokunmatik Duyuru Penceresi
 Pardus ETAP 23 etkilesimli tahtalari icin merkezi duyuru alma,
 dokunmatik cevaplama ve canli durum bildirimi saglayan Rust tabanli
 tahta ajani ve egui bildirim penceresi.
EOF

mkdir -p "${OUT_DIR}/linux"
cp "${PKG_ROOT}/usr/bin/etap-mys-agent" "${OUT_DIR}/linux/etap-mys-agent"
cp "${PKG_ROOT}/usr/bin/etap-mys-popup" "${OUT_DIR}/linux/etap-mys-popup"

DEB_PATH="${OUT_DIR}/${PKG_NAME}_${VERSION}_${ARCH}.deb"

echo "==> .deb paketi olusturuluyor: ${DEB_PATH}"
dpkg-deb --build --root-owner-group "${PKG_ROOT}" "${DEB_PATH}"

echo ""
echo "Basarili! Paket hazir: ${DEB_PATH}"
echo "Pardus ETAP uzerinde kurmak icin:"
echo "  sudo apt install -y ./$(basename "${DEB_PATH}")"
echo "Veya tek komutta otomatik yapilandirma ile:"
echo "  sudo ETAP_MYS_SERVER_URL=ws://<SUNUCU_IP>:8080/ws/agent ETAP_MYS_TOKEN=<TOKEN> apt install -y ./$(basename "${DEB_PATH}")"
