#!/usr/bin/env bash
# CP12: run the app on the local Solana stack started by scripts/solana-dev-stack.sh or the CP13 local stack
# (solana/scripts/local_stack.py) (reads tmp/solana-dev/stack.json),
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
indexer_url="$(node -p "require('$stack').indexerUrl ?? ''")"
if [ -z "$indexer_url" ]; then
  indexer_url="http://127.0.0.1:$port_indexer/v1/graphql"
  # The index belongs to one local chain: a restarted validator is a new chain (new genesis), so its index starts fresh.
  genesis="$(node -p "require('$stack').genesisHash")"
  if [ "$(cat "$dev/index.genesis" 2>/dev/null)" != "$genesis" ]; then
    rm -f "$dev"/journal.sqlite* "$dev"/index.sqlite*
    echo "$genesis" > "$dev/index.genesis"
  fi
  # Restarted if it exits (scripts/solana-indexer-supervised.sh: bounded-ledger start slot, every exit logged).
  # Its own process group for the trap below; macOS has no setsid(1), Perl's POSIX::setsid makes the same call.
  new_session() { if command -v setsid >/dev/null; then exec setsid "$@"; else exec perl -MPOSIX -e 'POSIX::setsid(); exec @ARGV or die $!' "$@"; fi; }
  new_session "$root/frontend/scripts/solana-indexer-supervised.sh" "$rpc" "$dev" "$label" "$port_indexer" > "$dev/indexer.log" 2>&1 &
  indexer=$!
  trap 'kill -- -$indexer 2>/dev/null' EXIT; trap 'exit 143' INT TERM   # the supervisor's process group
fi   # else the CP13 local stack (solana/scripts/local_stack.py) runs the indexer across its clock warps
cd "$root/frontend"
env NEXT_PUBLIC_CHAIN=solana SOLANA_RPC_URL="$rpc" SOLANA_DEV_CONTROL_URL="$control" NEXT_PUBLIC_SOLANA_EXPLORER_RPC_URL="$rpc" \
  NEXT_PUBLIC_SOLANA_CHAIN_ID="$label" NEXT_PUBLIC_INDEXER_URL=/api/solana-indexer NEXT_PUBLIC_INDEXER_DEPLOYMENT="$label:$registry" \
  SOLANA_INDEXER_URL="$indexer_url" \
  SOLANA_NATIVE_MANIFEST="$dev/native-dex.json" SOLANA_NATIVE_RPC="$rpc" \
  EROS_E2E_SOLANA_MANIFEST="$dev/public-manifest.solana.json" npx next dev -p "${PORT:-3000}"
