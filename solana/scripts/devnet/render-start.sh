#!/usr/bin/env bash
# CP14: entrypoint of the hosted devnet services (Render web service; image solana/Dockerfile.devnet).
# The persistent disk is mounted at /app/tmp. Secret files (made by render-secrets.ts) are in /etc/secrets; the RPC URLs
# are environment variables. Runs, in one container:
#   - the RPC router on 127.0.0.1:18999 (state → SOLANA_NATIVE_RPC, history → SOLANA_HISTORY_RPC);
#   - the indexer, its GraphQL API on 0.0.0.0:$PORT (the app's NEXT_PUBLIC_INDEXER... / SOLANA_INDEXER_URL);
#   - services.sh: spot maker (spot-follow) and crank, index publisher, market-ops (keeper, perp makers, sampler).
set -euo pipefail
slug="${EROS_MARKET_SLUG:?set EROS_MARKET_SLUG}"
: "${SOLANA_NATIVE_RPC:?set SOLANA_NATIVE_RPC}" "${SOLANA_HISTORY_RPC:?set SOLANA_HISTORY_RPC}"
root="$(cd "$(dirname "$0")/../../.." && pwd)"
secrets="${EROS_SECRETS_DIR:-/etc/secrets}"
data="$root/tmp/devnet"; dev="$data/devnet"; keys="$data/keys"; svc="$keys/services/$slug"
mkdir -p -m 700 "$keys" "$svc/state" "$svc/state-market-ops"; mkdir -p "$dev"
# The indexer and the services require private, owner-controlled state directories (a new disk may be owned by another uid).
chown "$(id -u)" "$data" "$dev" "$keys" && chmod 700 "$data" "$dev" "$keys"
log() { echo "{\"render\":\"$1\",\"at\":\"$(date -u +%FT%TZ)\"}"; }

# Secrets are the source of truth for keys and configs; state on the disk survives restarts and deploys.
for f in "$secrets"/*; do
  name="$(basename "$f")"
  case "$name" in
    services.env.json|market-ops.json|split.done) install -m 600 "$f" "$svc/$name" ;;
    trust.json|native-dex.json) install -m 644 "$f" "$dev/$name" ;;
    spot-follow.json) [ -f "$svc/state/spot-follow.json" ] || install -m 600 "$f" "$svc/state/spot-follow.json" ;;
    *.json) install -m 600 "$f" "$keys/$name" ;;
  esac
done
install -m 644 "$root/frontend/src/config/public-manifest.solana.json" "$dev/public-manifest.solana.json"
for f in services.env.json market-ops.json; do [ -f "$svc/$f" ] || { echo "missing secret file $f" >&2; exit 1; }; done
log secrets-installed

(cd "$root/solana/scripts/devnet" && exec node --import tsx rpc-router.ts --port 18999) >> "$dev/rpc-router.log" 2>&1 &
router=$!
node -e 'const go=async()=>{for(let i=0;i<120;i++){try{const r=await fetch("http://127.0.0.1:18999",{method:"POST",headers:{"content-type":"application/json"},body:JSON.stringify({jsonrpc:"2.0",id:1,method:"getSlot"})});if(r.ok)return;}catch{}await new Promise(r=>setTimeout(r,1000));}process.exit(1)};go()' \
  || { echo "router did not start; see $dev/rpc-router.log" >&2; tail -n 20 "$dev/rpc-router.log" >&2; exit 1; }
log router-up

label="${SOLANA_CHAIN_LABEL:-7565165}"
(cd "$root/solana/indexer" && while true; do
  node --import tsx src/main.ts --rpc http://127.0.0.1:18999 --manifest "$dev/public-manifest.solana.json" --trust "$dev/trust.json" \
    --chain-id "$label" --journal "$dev/journal.sqlite" --db "$dev/index.sqlite" --port "${PORT:-10000}" --host 0.0.0.0 || true
  echo "indexer exited at $(date -u +%T); restarting"; sleep 5
done) >> "$dev/indexer.log" 2>&1 &
log indexer-started

trap 'kill 0' EXIT INT TERM
# EROS_SERVICES=0: router and indexer only, no transactions (first deploy check; or while another host runs the writers).
if [ "${EROS_SERVICES:-1}" = 1 ]; then
  EROS_DEVNET_KEYS="$keys" bash "$root/solana/scripts/devnet/services.sh" "$slug" &
  log services-started
else log services-disabled; fi
# Render shows stdout: follow the service logs there.
mkdir -p "$dev/services/$slug"; for n in spot publish market-ops split; do touch "$dev/services/$slug/$n.log"; done
tail -n 0 -F "$dev/rpc-router.log" "$dev/indexer.log" "$dev/services/$slug/"{spot,publish,market-ops,split}.log &
wait -n "$router"; echo "router exited; stopping so Render restarts the service" >&2; exit 1
