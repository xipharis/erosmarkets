#!/usr/bin/env bash
# CP12: Playwright on the local Solana stack (e2e/solana, R12 Journeys A and B). Starts the private validator stack
# (scripts/solana-dev-stack.sh), builds and serves the app in test mode (EROS_E2E_SOLANA=1: a disposable local wallet
# signs from the Playwright process; no Privy, no key in the page), runs the suite, then stops everything and removes
# the build output. The CP11 indexer runs as in scripts/solana-dev-app.sh, so history (price chart, stored prices) is real.
set -euo pipefail
root="$(cd "$(dirname "$0")/../.." && pwd)"
dev="$root/tmp/solana-dev"
port="${PORT:-3100}"
pids=()
# Refuse a taken app port: a stray server from an earlier run would serve a stale build against a stopped stack.
if (echo > "/dev/tcp/127.0.0.1/$port") 2>/dev/null; then echo "Port $port is in use; stop the old server first." >&2; exit 1; fi
# Python's setsid is available on macOS and Linux. Exec keeps the recorded PID as the process-group leader.
start_group() {
  python3 -c 'import os, sys; os.setsid(); os.execvp(sys.argv[1], sys.argv[1:])' "$@" &
  pids+=("$!")
}
cleanup() {
  result=$?
  trap - EXIT INT TERM
  for p in ${pids[@]:-}; do kill -TERM -- "-$p" 2>/dev/null || true; done
  # The validator driver needs time to stop its child and remove its own ledger (up to 25 seconds).
  # Return as soon as every group is gone, rather than always sleeping before an unconditional KILL.
  for _ in {1..300}; do
    running=0
    for p in ${pids[@]:-}; do if kill -0 -- "-$p" 2>/dev/null; then running=1; fi; done
    [ "$running" = 1 ] || break
    sleep 0.1
  done
  for p in ${pids[@]:-}; do
    if kill -0 -- "-$p" 2>/dev/null; then
      echo "Process group $p did not stop within 30 seconds; forcing cleanup." >&2
      kill -KILL -- "-$p" 2>/dev/null || true
      [ "$result" != 0 ] || result=1
    fi
    wait "$p" 2>/dev/null || true
  done
  rm -rf "$root/frontend/.next-solana-e2e"
  exit "$result"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
mkdir -p "$dev" && chmod 700 "$dev"   # the indexer journal refuses a directory others can read (solana-tx assertPrivatePath)
# Remove the old readiness marker before spawning; the child's removal alone races the first poll.
rm -f "$dev/stack.json"
# A smaller ledger than the dev stack: one suite run needs minutes of blocks, not hours.
start_group env EROS_VALIDATOR_LEDGER_SHREDS="${EROS_VALIDATOR_LEDGER_SHREDS:-100000}" "$root/frontend/scripts/solana-dev-stack.sh" > "$dev/e2e-stack.log" 2>&1
echo "waiting for the local stack (log: $dev/e2e-stack.log)"
deadline=$((SECONDS + 1800))
while [ "$SECONDS" -lt "$deadline" ]; do
  [ -f "$dev/stack.json" ] && [ "$(node -p "require('$dev/stack.json').ready" 2>/dev/null)" = "true" ] && break
  kill -0 "${pids[0]}" 2>/dev/null || { echo "stack exited; see $dev/e2e-stack.log" >&2; exit 1; }
  sleep 1
done
[ "$(node -p "require('$dev/stack.json').ready")" = "true" ] || { echo "stack not ready" >&2; exit 1; }
rpc="$(node -p "require('$dev/stack.json').rpcUrl")"
control="$(node -p "require('$dev/stack.json').controlUrl")"
registry="$(node -p "require('$dev/public-manifest.solana.json').pdas.registry")"
label="${SOLANA_CHAIN_LABEL:-7565165}"   # the indexer's numeric chain label (as solana-dev-app.sh)
port_indexer="${INDEXER_PORT:-42169}"
if (echo > "/dev/tcp/127.0.0.1/$port_indexer") 2>/dev/null; then echo "Port $port_indexer is in use; stop the old indexer first." >&2; exit 1; fi
rm -f "$dev"/journal.sqlite* "$dev"/index.sqlite*   # a fresh validator is a new chain
# Restarted if it exits (scripts/solana-indexer-supervised.sh); every exit is in the log.
start_group "$root/frontend/scripts/solana-indexer-supervised.sh" "$rpc" "$dev" "$label" "$port_indexer" > "$dev/e2e-indexer.log" 2>&1
deadline=$((SECONDS + 120))
until curl -sf --max-time 2 -o /dev/null "http://127.0.0.1:$port_indexer/v1/graphql" -H 'content-type: application/json' -d '{"query":"{__typename}"}'; do
  kill -0 "${pids[1]}" 2>/dev/null || { echo "indexer exited; see $dev/e2e-indexer.log" >&2; exit 1; }
  [ "$SECONDS" -lt "$deadline" ] || { echo "indexer not ready; see $dev/e2e-indexer.log" >&2; exit 1; }
  sleep 1
done
cd "$root/frontend"
export NEXT_PUBLIC_CHAIN=solana EROS_E2E_SOLANA=1 EROS_E2E_SOLANA_MANIFEST="$dev/public-manifest.solana.json" \
  SOLANA_RPC_URL="$rpc" SOLANA_DEV_CONTROL_URL="$control" NEXT_PUBLIC_SOLANA_EXPLORER_RPC_URL="$rpc" \
  NEXT_PUBLIC_SOLANA_CHAIN_ID="$label" NEXT_PUBLIC_INDEXER_URL=/api/solana-indexer NEXT_PUBLIC_INDEXER_DEPLOYMENT="$label:$registry" \
  SOLANA_INDEXER_URL="http://127.0.0.1:$port_indexer/v1/graphql" \
  SOLANA_NATIVE_MANIFEST="$dev/native-dex.json" SOLANA_NATIVE_RPC="$rpc"
npx next build > "$dev/e2e-build.log" 2>&1 || { echo "build failed; see $dev/e2e-build.log" >&2; exit 1; }
start_group npx next start -p "$port" -H 127.0.0.1 > "$dev/e2e-app.log" 2>&1
deadline=$((SECONDS + 120))
until curl -sf --max-time 2 -o /dev/null "http://127.0.0.1:$port/markets"; do
  kill -0 "${pids[2]}" 2>/dev/null || { echo "app exited; see $dev/e2e-app.log" >&2; exit 1; }
  [ "$SECONDS" -lt "$deadline" ] || { echo "app not ready; see $dev/e2e-app.log" >&2; exit 1; }
  sleep 1
done
EROS_E2E_BASE_URL="http://127.0.0.1:$port" EROS_SOLANA_DEV_DIR="$dev" npx playwright test -c playwright.solana.config.mjs "$@"
