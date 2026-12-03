#!/usr/bin/env bash
# CP12: Playwright on the local Solana stack (e2e/solana, R12 Journeys A and B). Starts the private validator stack
# (scripts/solana-dev-stack.sh), builds and serves the app in test mode (EROS_E2E_SOLANA=1: a disposable local wallet
# signs from the Playwright process; no Privy, no key in the page), runs the suite, then stops everything and removes
# the build output. No indexer: history panels show their unavailable state, which Journey A accepts.
set -euo pipefail
root="$(cd "$(dirname "$0")/../.." && pwd)"
dev="$root/tmp/solana-dev"
port="${PORT:-3100}"
pids=()
# Each background job runs in its own process group (setsid), so cleanup stops the whole tree: cargo → the test
# binary → the validator and the stack runner, and next start's workers.
cleanup() { for p in "${pids[@]}"; do kill -TERM -- "-$p" 2>/dev/null || true; done; sleep 2
  for p in "${pids[@]}"; do kill -KILL -- "-$p" 2>/dev/null || true; done; rm -rf "$root/frontend/.next-solana-e2e"; }
trap cleanup EXIT
mkdir -p "$dev"
# A smaller ledger than the dev stack: one suite run needs minutes of blocks, not hours.
EROS_VALIDATOR_LEDGER_SHREDS="${EROS_VALIDATOR_LEDGER_SHREDS:-100000}" setsid "$root/frontend/scripts/solana-dev-stack.sh" > "$dev/e2e-stack.log" 2>&1 &
pids+=($!)
echo "waiting for the local stack (log: $dev/e2e-stack.log)"
for _ in $(seq 1 360); do
  [ -f "$dev/stack.json" ] && [ "$(node -p "require('$dev/stack.json').ready" 2>/dev/null)" = "true" ] && break
  kill -0 "${pids[0]}" 2>/dev/null || { echo "stack exited; see $dev/e2e-stack.log" >&2; exit 1; }
  sleep 5
done
[ "$(node -p "require('$dev/stack.json').ready")" = "true" ] || { echo "stack not ready" >&2; exit 1; }
rpc="$(node -p "require('$dev/stack.json').rpcUrl")"
control="$(node -p "require('$dev/stack.json').controlUrl")"
cd "$root/frontend"
export NEXT_PUBLIC_CHAIN=solana EROS_E2E_SOLANA=1 EROS_E2E_SOLANA_MANIFEST="$dev/public-manifest.solana.json" \
  SOLANA_RPC_URL="$rpc" SOLANA_DEV_CONTROL_URL="$control" NEXT_PUBLIC_SOLANA_EXPLORER_RPC_URL="$rpc" \
  NEXT_PUBLIC_INDEXER_URL="" NEXT_PUBLIC_INDEXER_DEPLOYMENT=""
npx next build > "$dev/e2e-build.log" 2>&1 || { echo "build failed; see $dev/e2e-build.log" >&2; exit 1; }
setsid npx next start -p "$port" -H 127.0.0.1 > "$dev/e2e-app.log" 2>&1 &
pids+=($!)
for _ in $(seq 1 60); do curl -sf -o /dev/null "http://127.0.0.1:$port/markets" && break; sleep 2; done
EROS_E2E_BASE_URL="http://127.0.0.1:$port" EROS_SOLANA_DEV_DIR="$dev" npx playwright test -c playwright.solana.config.mjs "$@"
