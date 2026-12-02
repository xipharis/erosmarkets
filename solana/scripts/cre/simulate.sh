#!/usr/bin/env bash
# Run the real CLI against a disposable local validator at the RPC in project.yaml.
set -euo pipefail
cd "$(dirname "$0")/../.."
root="$PWD"
dir="$root/target/cre-validator"
tmp="$(mktemp -d)"
trap 'if [[ -n "${validator_pid:-}" ]]; then kill "$validator_pid" 2>/dev/null || true; wait "$validator_pid" 2>/dev/null || true; fi; rm -rf "$tmp"' EXIT
export CRE_SOLANA_PRIVATE_KEY="$tmp/transmitter.json"
solana-keygen new --no-bip39-passphrase --silent -o "$CRE_SOLANA_PRIVATE_KEY"
# The CLI also requires an EVM identity during initialization, even for a Solana-only workflow.
# This disposable identity sends no EVM transaction and is never written to the repository.
export CRE_ETH_PRIVATE_KEY="$(openssl rand -hex 32)"
# CRE CLI v1.36.0 selects the mock state by chain selector, including with a local RPC.
CRE_LOCAL_FORWARDER_STATE="$(curl -fsSL https://raw.githubusercontent.com/smartcontractkit/cre-cli/v1.36.0/cmd/workflow/simulate/chain/solana/supported_chains.go | sed -n 's/.*SOLANA_DEVNET.Selector: *"\([^"]*\)".*/\1/p')"
export CRE_LOCAL_FORWARDER_STATE
test -n "$CRE_LOCAL_FORWARDER_STATE"
cargo test -p eros-oracle-tests --test cre_journey export_pending_local_validator_market -- --ignored
python3 - "$dir/genesis.json" "$tmp" <<'PY'
import base64,json,pathlib,sys
for record in json.load(open(sys.argv[1])):
    a=record["account"]
    a["data"]=[base64.b64encode(bytes(a["data"])).decode(),"base64"]
    (pathlib.Path(sys.argv[2])/(record["pubkey"]+".account")).write_text(json.dumps(record))
PY
accounts=()
for file in "$tmp"/*.account; do
  name="$(basename "$file" .account)"
  accounts+=(--account "$name" "$file")
done
oracle="$(solana-keygen pubkey target/deploy/eros_oracle-keypair.json)"
forwarder="$(cat target/deploy/mock_forwarder.pubkey)"
solana-test-validator --quiet --bind-address 127.0.0.1 --rpc-port 18999 --ledger "$tmp/ledger" \
  --bpf-program "$oracle" target/deploy/eros_oracle.so --bpf-program "$forwarder" target/deploy/mock_forwarder.so \
  "${accounts[@]}" > "$dir/validator.log" 2>&1 &
validator_pid=$!
rpc=http://127.0.0.1:18999
for _ in {1..60}; do
  kill -0 "$validator_pid"
  if solana --url "$rpc" cluster-version >/dev/null 2>&1; then break; fi
  sleep 1
done
solana --url "$rpc" cluster-version
cd scripts/cre/workflow
bun install --frozen-lockfile
bunx tsc --noEmit
cd ..
cre workflow simulate ./workflow --target local-sim --non-interactive --trigger-index 0 --broadcast
resolution="$(python3 -c 'import json,sys;print(json.load(open(sys.argv[1]))["accounts"][4]["key"])' "$dir/config.json")"
solana --url "$rpc" account "$resolution" --output-file "$tmp/resolution.bin"
cmp "$tmp/resolution.bin" "$dir/expected.bin"
