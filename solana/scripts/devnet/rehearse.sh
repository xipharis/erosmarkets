#!/usr/bin/env bash
# CP14 rehearsal: runs the whole devnet deployment against a private local validator first.
# The validator clones, read-only from devnet, the external programs the deployment depends on: Squads v4 (and its
# program config and fee treasury, read from chain state) and Chainlink's CRE simulation forwarder (and its state).
# Our four programs are not preloaded: the tool deploys them, exactly as it will on devnet.
# Keys: ~/keys/eros-local (generated, never the devnet keys). Nothing is sent to devnet.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
repo="$(cd "$here/../../.." && pwd)"
export PATH="$HOME/.local/node/bin:$HOME/.local/share/solana/install/active_release/bin:$PATH"
devnet="${SOLANA_NATIVE_RPC:-$(sed -n 's/^SOLANA_NATIVE_RPC=["'\'']\{0,1\}\([^"'\'']*\).*/\1/p' "$repo/.env")}"
test -n "$devnet"
ledger="$repo/tmp/devnet/local-ledger"
rpc=http://127.0.0.1:18899
rm -rf "$ledger"; mkdir -p "$ledger"

# Squads: program + config + treasury addresses come from chain state, read by the SDK.
cfg="$(cd "$here" && node --import tsx -e '
import * as m from "@sqds/multisig"; import { Connection } from "@solana/web3.js";
const [p] = m.getProgramConfigPda({}); const c = await m.accounts.ProgramConfig.fromAccountAddress(new Connection(process.argv[1]), p);
console.log(m.PROGRAM_ID.toBase58(), p.toBase58(), c.treasury.toBase58());' "$devnet")"
read -r squads squads_cfg squads_treasury <<<"$cfg"
# The CRE simulation forwarder and state, from deploy's DECISIONS (cre-cli v1.36.0 supported_chains.go).
read -r cre_fwd cre_state <<<"$(cd "$here" && node --import tsx -e 'import { DECISIONS as d } from "./src/env.ts"; console.log(d.creSimForwarder, d.creSimForwarderState)')"
# OpenBook v2 (the native YES/NO books), from the generated client.
openbook="$(cd "$here" && node --import tsx -e 'import { OPENBOOK_V2_PROGRAM_ADDRESS as a } from "@eros/solana-clients/openbook"; console.log(a)')"

solana-test-validator --quiet --reset --ledger "$ledger" --bind-address 127.0.0.1 --rpc-port 18899 --faucet-port 19900 \
  --url "$devnet" --clone-upgradeable-program "$squads" --clone "$squads_cfg" --maybe-clone "$squads_treasury" \
  --clone-upgradeable-program "$cre_fwd" --clone "$cre_state" --clone-upgradeable-program "$openbook" > "$repo/tmp/devnet/local-validator.log" 2>&1 &
validator=$!
# KEEP_VALIDATOR=1 leaves the validator running after a failure, for inspection.
trap '[ "${KEEP_VALIDATOR:-}" = 1 ] || { kill $validator 2>/dev/null || true; wait $validator 2>/dev/null || true; }' EXIT
for _ in $(seq 1 90); do
  kill -0 $validator
  solana --url $rpc cluster-version >/dev/null 2>&1 && break
  sleep 1
done
solana --url $rpc cluster-version

cd "$here"
node --import tsx deploy.ts keys --cluster local >/dev/null
deployer="$(node --import tsx deploy.ts keys --cluster local | awk '$1=="deployer"{print $2}')"
# Local SOL only (the validator's own faucet).
solana --url $rpc airdrop 200 "$deployer" >/dev/null
# Wait until the airdrop is finalized: the deploy checks balances at finalized commitment.
until [ "$(solana --url $rpc balance "$deployer" --commitment finalized --lamports | cut -d' ' -f1)" -ge 100000000000 ]; do sleep 2; done
node --import tsx deploy.ts plan --cluster local
node --import tsx deploy.ts all --cluster local
echo "== rerun (must be a no-op: every step already recorded and present on chain)"
node --import tsx deploy.ts all --cluster local
node --import tsx deploy.ts report --cluster local
# MARKET=<slug>: also list that market file (markets/<slug>.json), then rerun it (must be a no-op).
if [ -n "${MARKET:-}" ]; then
  node --import tsx deploy.ts market "$MARKET" --cluster local
  echo "== market rerun (must be a no-op)"
  node --import tsx deploy.ts market "$MARKET" --cluster local
  node --import tsx deploy.ts manifest "$MARKET" --cluster local
  node --import tsx deploy.ts services "$MARKET" --cluster local
fi
echo "== REHEARSAL OK"
