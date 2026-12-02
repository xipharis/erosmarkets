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
node24="$root/packages/pricefeed/node_modules/node/bin/node"  # node:sqlite needs the pinned Node 24
( cd "$root/solana/indexer" && exec "$node24" --import tsx src/main.ts --rpc "$rpc" --manifest "$dev/public-manifest.solana.json" \
    --trust "$dev/trust.json" --chain-id "$label" --journal "$dev/journal.sqlite" --db "$dev/index.sqlite" --port "$port_indexer" ) \
  > "$dev/indexer.log" 2>&1 &
indexer=$!
trap 'kill $indexer 2>/dev/null' EXIT
cd "$root/frontend"
env NEXT_PUBLIC_CHAIN=solana SOLANA_RPC_URL="$rpc" SOLANA_DEV_CONTROL_URL="$control" NEXT_PUBLIC_SOLANA_EXPLORER_RPC_URL="$rpc" \
  NEXT_PUBLIC_SOLANA_CHAIN_ID="$label" NEXT_PUBLIC_INDEXER_URL=/api/solana-indexer NEXT_PUBLIC_INDEXER_DEPLOYMENT="$label:$registry" \
  SOLANA_INDEXER_URL="http://127.0.0.1:$port_indexer/v1/graphql" \
  EROS_E2E_SOLANA_MANIFEST="$dev/public-manifest.solana.json" npx next dev -p "${PORT:-3000}"
