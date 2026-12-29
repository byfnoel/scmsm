#!/bin/sh
set -eu

repo_dir="$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)"
cd "$repo_dir"

if [ -f .env ]; then
  set -a
  . ./.env
  set +a
fi

: "${SCMSM_MASTER_EMAIL:=admin@scmsm}"
: "${SCMSM_MASTER_PASSWORD:?Set SCMSM_MASTER_PASSWORD in .env before starting SCMSM.}"
export SCMSM_MASTER_EMAIL SCMSM_MASTER_PASSWORD
export SCMSM_DATABASE_URL="${SCMSM_DATABASE_URL:-sqlite://$repo_dir/data/scmsm.db}"
export SCMSM_LISTEN_ADDR="${SCMSM_LISTEN_ADDR:-127.0.0.1:8080}"
export SCMSM_API_URL="${SCMSM_API_URL:-http://127.0.0.1:8080}"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$repo_dir/target}"

CARGO_BUILD_JOBS=1 cargo build --bins
./target/debug/scmsm &
backend_pid=$!

cleanup() {
  result=$?
  trap - EXIT
  kill "$backend_pid" 2>/dev/null || true
  wait "$backend_pid" 2>/dev/null || true
  exit "$result"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

attempt=0
until curl -fsS -o /dev/null http://127.0.0.1:8080/api/health 2>/dev/null; do
  if ! kill -0 "$backend_pid" 2>/dev/null; then
    printf 'SCMSM API stopped before becoming ready.\n' >&2
    exit 1
  fi
  attempt=$((attempt + 1))
  if [ "$attempt" -ge 30 ]; then
    printf 'Timed out waiting for the SCMSM API.\n' >&2
    exit 1
  fi
  sleep 1
done

printf 'SCMSM API is ready. Open http://localhost:5173\n'
./web/node_modules/.bin/concurrently --kill-others --names "DEVICE,VITE" \
  "./target/debug/scmsm-device" \
  "cd web && ./node_modules/.bin/vite --host 127.0.0.1"
