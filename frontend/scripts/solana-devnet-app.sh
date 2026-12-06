#!/usr/bin/env bash
# CP14: run the app on http://localhost:3000 against Solana devnet, for a person to click through, with the CP11 indexer
# on this machine reading devnet history (price chart, account activity) through /api/solana-indexer.
# Inputs come from the devnet deployment tool (solana/scripts/devnet: `deploy.ts manifest <slug>`), written under
# tmp/devnet/devnet/: the verified manifest (also published to frontend/src/config), its trust inputs and the native
# trade route. No keys are used here.
#   frontend/scripts/solana-devnet-app.sh [RPC_URL]      (default: the local RPC router, solana/scripts/devnet/rpc-router.ts)
# Wallet login needs NEXT_PUBLIC_PRIVY_APP_ID in frontend/.env.local, with http://localhost:3000 allowed in Privy.
set -euo pipefail
root="$(cd "$(dirname "$0")/../.." && pwd)"
dev="$root/tmp/devnet/devnet"
# The app and its indexer use their own router instance (port 18998), so the indexer's history backfill never queues
# ahead of the services' history calls on 18999 (start: `rpc-router.ts --port 18998`).
rpc="${1:-http://127.0.0.1:18998}"
for f in public-manifest.solana.json trust.json native-dex.json; do
  [ -f "$dev/$f" ] || { echo "Missing $dev/$f: run 'deploy.ts manifest <slug> --cluster devnet' first." >&2; exit 1; }
done
# A devnet build reads the committed manifest (CP14 task 6: `deploy.ts manifest <slug> --cluster devnet --publish`); the
# local-manifest override in next.config.ts is localnet-only by design.
published="$root/frontend/src/config/public-manifest.solana.json"
cmp -s "$published" "$dev/public-manifest.solana.json" || { echo "Publish the verified devnet manifest first (deploy.ts manifest ... --publish)." >&2; exit 1; }
registry="$(node -p "require('$dev/public-manifest.solana.json').pdas.registry")"
label="${SOLANA_CHAIN_LABEL:-7565165}"   # the indexer's numeric chain label (an index key, not a chain id)
port_indexer="${INDEXER_PORT:-42069}"
indexer_url="http://127.0.0.1:$port_indexer/v1/graphql"
# One index per deployment: a different manifest starts a fresh index.
stamp="$(sha256sum "$dev/public-manifest.solana.json" | cut -d' ' -f1)"
if [ "$(cat "$dev/index.manifest" 2>/dev/null)" != "$stamp" ]; then
  rm -f "$dev"/journal.sqlite* "$dev"/index.sqlite*
  echo "$stamp" > "$dev/index.manifest"
fi
# The indexer starts from the manifest's deployment slots (its default); the local-validator supervisor's
# --start-slot (first available block) does not apply to devnet. Restarted if it exits.
node24="$root/packages/pricefeed/node_modules/node/bin/node"  # node:sqlite needs the pinned Node 24
# Its own process group, so the trap below stops the supervisor and the indexer together. macOS has no setsid(1);
# Perl's POSIX::setsid makes the same call.
new_session() { if command -v setsid >/dev/null; then exec setsid "$@"; else exec perl -MPOSIX -e 'POSIX::setsid(); exec @ARGV or die $!' "$@"; fi; }
new_session bash -c 'cd "$1/solana/indexer"; while true; do
    "$2" --import tsx src/main.ts --rpc "$3" --manifest "$4/public-manifest.solana.json" --trust "$4/trust.json" \
      --chain-id "$5" --journal "$4/journal.sqlite" --db "$4/index.sqlite" --port "$6"
    echo "indexer exited with $? at $(date +%T); restarting"; sleep 5; done' _ "$root" "$node24" "$rpc" "$dev" "$label" "$port_indexer" > "$dev/indexer.log" 2>&1 &
indexer=$!
trap 'kill -- -$indexer 2>/dev/null' EXIT; trap 'exit 143' INT TERM   # the supervisor's process group
# Test USDC for app users (CP14): the devnet faucet fee payer, if its key exists (outside the repository).
faucet_key="${EROS_DEVNET_KEYS:-$HOME/keys/eros-devnet}/faucet-payer.json"
faucet_env=(); [ -f "$faucet_key" ] && faucet_env=(SOLANA_DEVNET_FAUCET_KEYPAIR="$faucet_key")
cd "$root/frontend"
env ${faucet_env[@]+"${faucet_env[@]}"} NEXT_PUBLIC_CHAIN=solana SOLANA_RPC_URL="$rpc" NEXT_PUBLIC_SOLANA_EXPLORER_RPC_URL="$rpc" \
  NEXT_PUBLIC_SOLANA_CHAIN_ID="$label" NEXT_PUBLIC_INDEXER_URL=/api/solana-indexer NEXT_PUBLIC_INDEXER_DEPLOYMENT="$label:$registry" \
  SOLANA_INDEXER_URL="$indexer_url" SOLANA_NATIVE_MANIFEST="$dev/native-dex.json" SOLANA_NATIVE_RPC="$rpc" \
  npx next dev -p "${PORT:-3000}"
