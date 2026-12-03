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
registry="$(node -p "require('$dev/public-manifest.solana.json').pdas.registry")"
label="${SOLANA_CHAIN_LABEL:-7565165}"   # the indexer's numeric chain label (as solana-dev-app.sh)
port_indexer="${INDEXER_PORT:-42169}"
rm -f "$dev"/journal.sqlite* "$dev"/index.sqlite*   # a fresh validator is a new chain
first="$(curl -s "$rpc" -H 'content-type: application/json' -d '{"jsonrpc":"2.0","id":1,"method":"getFirstAvailableBlock"}' | node -pe 'JSON.parse(require("fs").readFileSync(0,"utf8")).result')"
start=(); [ "$first" -gt 0 ] && start=(--start-slot "$first")
node24="$root/packages/pricefeed/node_modules/node/bin/node"  # node:sqlite needs the pinned Node 24
( cd "$root/solana/indexer" && exec setsid "$node24" --import tsx src/main.ts --rpc "$rpc" --manifest "$dev/public-manifest.solana.json" \
    --trust "$dev/trust.json" --chain-id "$label" --journal "$dev/journal.sqlite" --db "$dev/index.sqlite" --port "$port_indexer" "${start[@]}" ) \
  > "$dev/e2e-indexer.log" 2>&1 &
pids+=($!)
for _ in $(seq 1 60); do curl -s -o /dev/null "http://127.0.0.1:$port_indexer/v1/graphql" -H 'content-type: application/json' -d '{"query":"{__typename}"}' && break; sleep 2; done
cd "$root/frontend"
export NEXT_PUBLIC_CHAIN=solana EROS_E2E_SOLANA=1 EROS_E2E_SOLANA_MANIFEST="$dev/public-manifest.solana.json" \
  SOLANA_RPC_URL="$rpc" SOLANA_DEV_CONTROL_URL="$control" NEXT_PUBLIC_SOLANA_EXPLORER_RPC_URL="$rpc" \
  NEXT_PUBLIC_SOLANA_CHAIN_ID="$label" NEXT_PUBLIC_INDEXER_URL=/api/solana-indexer NEXT_PUBLIC_INDEXER_DEPLOYMENT="$label:$registry" \
  SOLANA_INDEXER_URL="http://127.0.0.1:$port_indexer/v1/graphql" \
  SOLANA_NATIVE_MANIFEST="$dev/native-dex.json" SOLANA_NATIVE_RPC="$rpc"
npx next build > "$dev/e2e-build.log" 2>&1 || { echo "build failed; see $dev/e2e-build.log" >&2; exit 1; }
setsid npx next start -p "$port" -H 127.0.0.1 > "$dev/e2e-app.log" 2>&1 &
pids+=($!)
for _ in $(seq 1 60); do curl -sf -o /dev/null "http://127.0.0.1:$port/markets" && break; sleep 2; done
EROS_E2E_BASE_URL="http://127.0.0.1:$port" EROS_SOLANA_DEV_DIR="$dev" npx playwright test -c playwright.solana.config.mjs "$@"
