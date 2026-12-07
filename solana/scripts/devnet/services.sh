#!/usr/bin/env bash
# CP14: run a devnet market's services on this machine (owner, 2026-12-06: devnet writes behind EROS_ALLOW_DEVNET_WRITES=1).
#   solana/scripts/devnet/services.sh <slug>
# Needs `deploy.ts services <slug> --cluster devnet --send` first (funded roles and private configs next to the keys).
# Runs, each restarted if it exits (logs in tmp/devnet/devnet/services/<slug>/):
#   spot     the spot maker re-quotes a thin ladder on both outcome books every 15 s around a centre that follows demand (after one complete-set split);
#   publish  the index publisher signs the finalized YES book back to back (0.5 s pause; each round waits for its finalization, ~13 s on devnet; an INDEX sample stays valid 30 s);
#   market-ops  keeper, perp makers (maker-buy, maker-sell) and sampler, every 2 s;
#   spot also cranks both OpenBook books every round.
set -euo pipefail
slug="${1:?usage: services.sh <slug>}"
root="$(cd "$(dirname "$0")/../../.." && pwd)"
keys="${EROS_DEVNET_KEYS:-$HOME/keys/eros-devnet}"
dir="$keys/services/$slug"
cfg="$dir/services.env.json"
[ -f "$cfg" ] || { echo "Missing $cfg: run deploy.ts services $slug --cluster devnet --send first." >&2; exit 1; }
logs="$root/tmp/devnet/devnet/services/$slug"
mkdir -p "$logs"
mkdir -p -m 700 "$(node -p "require('$cfg').stateDir")/publisher"
get() { node -p "require('$cfg').$1"; }
rpc="$(get rpcUrl)"; market="$(get marketId)"; native="$(get nativeManifest)"
engine="$(node -p "require('$native').markets.find(m => m.marketId === '$market').engine")"
ops="$root/scripts/native-market/solana-ops.sh"
export EROS_ALLOW_DEVNET_WRITES=1 SOLANA_NATIVE_MANIFEST="$native" SOLANA_NATIVE_RPC="$rpc"

# One complete-set split for the spot maker's asks (100 USDC -> 100 YES + 100 NO claims), once.
if [ ! -f "$dir/split.done" ]; then
  SOLANA_KEYPAIR="$(get spotMaker)" "$ops" split "$engine" 100000000 2>&1 | tee -a "$logs/split.log"
  touch "$dir/split.done"
fi

supervise() {  # name, then the command; restarts after 15 s, every exit logged
  local name="$1"; shift
  while true; do
    echo "{\"start\":\"$name\",\"at\":\"$(date -u +%FT%TZ)\"}" >> "$logs/$name.log"
    "$@" >> "$logs/$name.log" 2>&1 || true
    echo "{\"exit\":\"$name\",\"at\":\"$(date -u +%FT%TZ)\"}" >> "$logs/$name.log"
    sleep 15
  done
}
# Option A (owner, 2026-12-06): the spot centre starts at spot.fairTick and follows net YES demand on both books
# (pricefeed src/native/spot-follow.ts). Demo ladder (owner, 2026-12-07): one level per level's lots of demand, at most one
# side's span a round, every 15 s, so the other outcome's book catches up with a trade quickly.
mops="$dir/market-ops.json"
perp_makers="$(node -p "const r=require('$mops').roles; [r.makerBuy.keypairPath, r.makerSell.keypairPath].join(',')")"
spot_loop() {
  while true; do
    SOLANA_KEYPAIR="$(get keeper)" "$ops" crank "$engine" || true   # consume OpenBook fills first, so they count
    SOLANA_KEYPAIR="$(get spotMaker)" SOLANA_PERP_MAKERS="$perp_makers" "$ops" spot-follow "$engine" \
      "$(get stateDir)/spot-follow.json" "$(get spot.fairTick)" "$(get spot.bidTicks)" "$(get spot.levelLots)" \
      "$(get spot.levels)" "$(get spot.levelTicks)"
    sleep 15
  done
}
supervise spot spot_loop &
# Option A (owner, 2026-12-07): keep 2 h of settled publisher evidence (about 2.4 MB a round, ~10 GB a day otherwise).
supervise publish env SOLANA_PUBLISHER_KEEP_HOURS=2 SOLANA_KEYPAIR="$(get keeper)" SOLANA_PUBLISHER_KEYPAIR="$(get publisher)" \
  SOLANA_PUBLISHER_STATE_DIRECTORY="$(get stateDir)/publisher" SOLANA_PUBLISHER_FEE_BUDGET="$(node -p "JSON.stringify(require('$cfg').budget)")" \
  "$ops" publish "$engine" 0 500 &
# Perp side: market-ops (keeper, makers, sampler every 2 s; the CP13 service). The CP10 native keeper sampled about once
# every 70 s, while a book sample is valid for 30 s, so the mark never had full coverage.
node24="$root/packages/pricefeed/node_modules/node/bin/node"; tsx="$root/oracle/node_modules/tsx/dist/loader.mjs"
supervise market-ops env EROS_MAKER_MAX_ACTIONS_PER_EPOCH=40 bash -c 'cd "$1/oracle/services/market-ops" && exec "$2" --import "$3" src/solana-main.ts run "$4"' \
  _ "$root" "$node24" "$tsx" "$dir/market-ops.json" &
trap 'kill 0' EXIT INT TERM
echo "services for $slug running; logs in $logs"
wait
