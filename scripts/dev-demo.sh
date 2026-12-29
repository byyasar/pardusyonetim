#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT_DIR"

export BIND_ADDR="${BIND_ADDR:-127.0.0.1:8080}"
export AGENT_TOKEN="${AGENT_TOKEN:-dev-token}"
export ADMIN_USER="${ADMIN_USER:-admin}"
export ADMIN_PASSWORD="${ADMIN_PASSWORD:-admin123}"
export DATABASE_URL="${DATABASE_URL:-sqlite://etap_mys_demo.db}"
export RUST_LOG="${RUST_LOG:-info}"

PIDS=()

cleanup() {
    echo ""
    echo "ETAP MYS demo süreçleri durduruluyor..."
    for pid in "${PIDS[@]:-}"; do
        if kill -0 "$pid" 2>/dev/null; then
            kill "$pid" 2>/dev/null || true
        fi
    done
    wait 2>/dev/null || true
    echo "Tüm süreçler kapatıldı."
}

trap cleanup INT TERM EXIT

echo "ETAP MYS çalışma alanı derleniyor..."
cargo build --workspace

SERVER_BIN="$ROOT_DIR/target/debug/server"
AGENT_BIN="$ROOT_DIR/target/debug/agent"
POPUP_BIN="$ROOT_DIR/target/debug/popup"

echo "Merkezi sunucu başlatılıyor ($BIND_ADDR)..."
"$SERVER_BIN" &
PIDS+=($!)

sleep 2

echo "Yerel tahta ajanı 1 (10-A) başlatılıyor..."
"$AGENT_BIN" \
    --server-url "ws://$BIND_ADDR/ws/agent" \
    --token "$AGENT_TOKEN" \
    --board-id "dev-board-10a" \
    --board-name "10-A" \
    --teacher-name "Ahmet Yılmaz" \
    --popup-bin "$POPUP_BIN" &
PIDS+=($!)

echo "Yerel tahta ajanı 2 (10-B) başlatılıyor..."
"$AGENT_BIN" \
    --server-url "ws://$BIND_ADDR/ws/agent" \
    --token "$AGENT_TOKEN" \
    --board-id "dev-board-10b" \
    --board-name "10-B" \
    --teacher-name "Ayşe Demir" \
    --popup-bin "$POPUP_BIN" &
PIDS+=($!)

echo ""
echo "=================================================="
echo " ETAP MYS Geliştirme Demo Ortamı Hazır"
echo " Web Paneli : http://$BIND_ADDR"
echo " Kullanıcı  : $ADMIN_USER"
echo " Şifre      : $ADMIN_PASSWORD"
echo " Ajan Token : $AGENT_TOKEN"
echo " Tahtalar   : 10-A (Ahmet Yılmaz), 10-B (Ayşe Demir)"
echo " Durdurmak için Ctrl+C tuşlarına basın."
echo "=================================================="
echo ""

wait
