#!/usr/bin/env bash
set -euo pipefail
root="$(cd "$(dirname "$0")/../../../.." && pwd)"
cd "$root"
export PATH="$root/packages/pricefeed/node_modules/node/bin:$HOME/.local/share/solana/install/active_release/bin:$PATH"
fixture="$(mktemp -d)"
trap 'rm -rf "$fixture"' EXIT
export CP10_RESOLUTION_FIXTURE="$fixture"
export CRE_SOLANA_PRIVATE_KEY="$fixture/payer.json"
solana-keygen new --no-bip39-passphrase --silent -o "$CRE_SOLANA_PRIVATE_KEY" >/dev/null
chmod 600 "$CRE_SOLANA_PRIVATE_KEY"
export CRE_ETH_PRIVATE_KEY="$(openssl rand -hex 32)"
CRE_LOCAL_FORWARDER_STATE="$(curl -fsSL https://raw.githubusercontent.com/smartcontractkit/cre-cli/v1.36.0/cmd/workflow/simulate/chain/solana/supported_chains.go | sed -n 's/.*SOLANA_DEVNET.Selector: *"\([^"]*\)".*/\1/p')"
export CRE_LOCAL_FORWARDER_STATE
test -n "$CRE_LOCAL_FORWARDER_STATE"
unset EROS_NATIVE_VALIDATOR
cargo test --manifest-path solana/Cargo.toml -p eros-oracle-tests --test cp10_resolution export_resolution_services_fixture -- --ignored --exact
node --import ./oracle/node_modules/tsx/dist/loader.mjs oracle/services/panel-runner/test/resolution-validator.ts "$fixture"
