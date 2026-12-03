#!/usr/bin/env bash
# CP12: start the local Solana stack for the browser (private validator, programs, one live market, kept priced).
# Writes tmp/solana-dev/{public-manifest.solana.json,stack.json}. Ctrl-C stops it and removes the validator.
# Needs the CP09 prerequisites in docs_port/TESTING.md (built programs, pinned DEX, Rust 1.96.0, Agave 4.1.2).
set -euo pipefail
root="$(cd "$(dirname "$0")/../.." && pwd)"
export PATH="$HOME/.local/share/solana/install/active_release/bin:$PATH"
rm -f "$root/tmp/solana-dev/stack.json"
# 400,000 shreds (~0.5 GB of ledger) keep enough recent blocks for the CP11 indexer to follow the market.
exec env EROS_NATIVE_VALIDATOR=1 EROS_VALIDATOR_LEDGER_SHREDS="${EROS_VALIDATOR_LEDGER_SHREDS:-400000}" EROS_CP10_RUNNER="$root/frontend/tests/support/cp12-dev-stack.mts" \
  CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0 \
  cargo +1.96.0 test --manifest-path "$root/solana/Cargo.toml" -p eros-oracle-tests --test cp09 \
  -- --ignored --exact cp09_real_validator_workflows --nocapture
