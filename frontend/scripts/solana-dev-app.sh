#!/usr/bin/env bash
# CP12: run the app on the local Solana stack started by scripts/solana-dev-stack.sh (reads tmp/solana-dev/stack.json),
# with the CP11 indexer feeding history (price chart, account activity) through /api/solana-indexer.
set -euo pipefail
root="$(cd "$(dirname "$0")/../.." && pwd)"
dev="$root/tmp/solana-dev"
stack="$dev/stack.json"
[ -f "$stack" ] || { echo "Start scripts/solana-dev-stack.sh first (no $stack)." >&2; exit 1; }
rpc="$(node -p "require('$stack').rpcUrl")"
control="$(node -p "require('$stack').controlUrl")"
registry="$(node -p "require('$dev/public-manifest.solana.json').pdas.registry")"
label="${SOLANA_CHAIN_LABEL:-7565165}"   # the indexer's numeric chain label (CP11 local tests use the same)
port_indexer="${INDEXER_PORT:-42069}"
# The index belongs to one local chain: a restarted validator is a new chain (new genesis), so its index starts fresh.
genesis="$(node -p "require('$stack').genesisHash")"
if [ "$(cat "$dev/index.genesis" 2>/dev/null)" != "$genesis" ]; then
  rm -f "$dev"/journal.sqlite* "$dev"/index.sqlite*
  echo "$genesis" > "$dev/index.genesis"
fi
# A private test validator keeps a bounded ledger (solana-dev-stack.sh raises the limit) and deletes older blocks, so
# the indexer starts at the first block still available (it refuses any other start); earlier prices are not charted.
first="$(curl -s "$rpc" -H 'content-type: application/json' -d '{"jsonrpc":"2.0","id":1,"method":"getFirstAvailableBlock"}' | node -pe 'JSON.parse(require("fs").readFileSync(0,"utf8")).result')"
start=(); [ "$first" -gt 0 ] && start=(--start-slot "$first")
node24="$root/packages/pricefeed/node_modules/node/bin/node"  # node:sqlite needs the pinned Node 24
( cd "$root/solana/indexer" && exec "$node24" --import tsx src/main.ts --rpc "$rpc" --manifest "$dev/public-manifest.solana.json" \
    --trust "$dev/trust.json" --chain-id "$label" --journal "$dev/journal.sqlite" --db "$dev/index.sqlite" --port "$port_indexer" "${start[@]}" ) \
  > "$dev/indexer.log" 2>&1 &
indexer=$!
trap 'kill $indexer 2>/dev/null' EXIT
cd "$root/frontend"
env NEXT_PUBLIC_CHAIN=solana SOLANA_RPC_URL="$rpc" SOLANA_DEV_CONTROL_URL="$control" NEXT_PUBLIC_SOLANA_EXPLORER_RPC_URL="$rpc" \
  NEXT_PUBLIC_SOLANA_CHAIN_ID="$label" NEXT_PUBLIC_INDEXER_URL=/api/solana-indexer NEXT_PUBLIC_INDEXER_DEPLOYMENT="$label:$registry" \
  SOLANA_INDEXER_URL="http://127.0.0.1:$port_indexer/v1/graphql" \
  SOLANA_NATIVE_MANIFEST="$dev/native-dex.json" SOLANA_NATIVE_RPC="$rpc" \
  EROS_E2E_SOLANA_MANIFEST="$dev/public-manifest.solana.json" npx next dev -p "${PORT:-3000}"
