#!/usr/bin/env bash
# The CP11 indexer for the local Solana stack, restarted if it exits, as a hosted service's supervisor would. A worker
# whose journal lease lapses (its event loop stalled past the 30 s lease, e.g. on an overloaded machine) is fenced and
# exits by design (CP10); a restart waits out the old lease and resumes from its cursors (`_applied` makes re-delivery
# a no-op). Every exit is logged; after 5 restarts it stops, so a crash loop still fails the run.
#   solana-indexer-supervised.sh RPC DEV_DIR CHAIN_LABEL PORT
set -uo pipefail
rpc="$1" dev="$2" label="$3" port="$4"
root="$(cd "$(dirname "$0")/../.." && pwd)"
node24="$root/packages/pricefeed/node_modules/node/bin/node"  # node:sqlite needs the pinned Node 24
cd "$root/solana/indexer"
for attempt in 0 1 2 3 4 5; do
  # A private test validator keeps a bounded ledger, so the indexer starts at the first block still available (it
  # refuses any other start); recomputed on each start.
  first="$(curl -s "$rpc" -H 'content-type: application/json' -d '{"jsonrpc":"2.0","id":1,"method":"getFirstAvailableBlock"}' | "$node24" -pe 'JSON.parse(require("fs").readFileSync(0,"utf8")).result')"
  start=(); [ "${first:-0}" -gt 0 ] && start=(--start-slot "$first")
  "$node24" --import tsx src/main.ts --rpc "$rpc" --manifest "$dev/public-manifest.solana.json" --trust "$dev/trust.json" \
    --chain-id "$label" --journal "$dev/journal.sqlite" --db "$dev/index.sqlite" --port "$port" ${start[@]+"${start[@]}"}  # bash 3.2 (macOS) treats an empty "${start[@]}" as unbound under set -u
  code=$?
  echo "supervisor: indexer exited with $code at $(date +%T) (restart $((attempt + 1)) of 5)"
  [ "$attempt" -lt 5 ] && sleep 2
done
echo "supervisor: indexer exited 6 times; giving up" >&2
exit 1
