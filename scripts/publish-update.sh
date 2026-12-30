#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT_DIR"

VERSION="${1:-$(awk -F'"' '/^version = / { print $2; exit }' Cargo.toml)}"
NOTES="${2:-ETAP MYS istemci güncellemesi (v${VERSION})}"
UPDATES_DIR="${ROOT_DIR}/updates"
mkdir -p "$UPDATES_DIR"

sha256_file() {
  if command -v shasum >/dev/null 2>&1; then
    shasum -a 256 "$1" | awk '{print $1}'
  else
    sha256sum "$1" | awk '{print $1}'
  fi
}

ENTRIES=()

if [ -d "dist/windows" ] && [ -f "dist/windows/etap-mys-agent.exe" ]; then
  rm -f "dist/etap-mys-windows-x86_64.zip"
  (cd "dist/windows" && zip -q -r "../etap-mys-windows-x86_64.zip" .)
fi

if [ -f "dist/etap-mys-windows-x86_64.zip" ]; then
  WIN_FILE="etap-mys-windows-x86_64.zip"
  cp "dist/${WIN_FILE}" "${UPDATES_DIR}/${WIN_FILE}"
  WIN_SHA="$(sha256_file "${UPDATES_DIR}/${WIN_FILE}")"
  ENTRIES+=("  \"windows-x86_64\": { \"version\": \"${VERSION}\", \"file\": \"${WIN_FILE}\", \"sha256\": \"${WIN_SHA}\", \"notes\": \"${NOTES}\" }")
fi

DEB_SRC="$(ls -t dist/etap-mys-agent_*_amd64.deb 2>/dev/null | head -n 1 || true)"
if [ -n "$DEB_SRC" ] && [ -f "$DEB_SRC" ]; then
  DEB_FILE="$(basename "$DEB_SRC")"
  cp "$DEB_SRC" "${UPDATES_DIR}/${DEB_FILE}"
  DEB_SHA="$(sha256_file "${UPDATES_DIR}/${DEB_FILE}")"
  ENTRIES+=("  \"linux-amd64\": { \"version\": \"${VERSION}\", \"file\": \"${DEB_FILE}\", \"sha256\": \"${DEB_SHA}\", \"notes\": \"${NOTES}\" }")
fi

{
  echo "{"
  for i in "${!ENTRIES[@]}"; do
    if [ "$i" -lt $((${#ENTRIES[@]} - 1)) ]; then
      echo "${ENTRIES[$i]},"
    else
      echo "${ENTRIES[$i]}"
    fi
  done
  echo "}"
} > "${UPDATES_DIR}/manifest.json"

echo "==> updates/manifest.json guncellendi (v${VERSION}):"
cat "${UPDATES_DIR}/manifest.json"
