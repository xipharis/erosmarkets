#!/usr/bin/env bash
# CP06 (R7): compute-unit regression check. Re-measures every instruction (the tour, the worst
# cases and the 32-account sweeps) and fails if any is over the 1.4M CU limit, more than 5% above
# its entry in solana/snapshots/engine-cu.json, missing from it, or no longer measured. Requires
# at least 10% CU headroom. CP07 also measures all oracle/venue instructions from their workflows;
# build the default programs, target/deploy-testnet/eros_oracle.so and the CRE mock forwarder first.
# Replaces
# `FORGE_SNAPSHOT_CHECK=true forge test --mc BookGasTest`. Needs `anchor build -p eros_engine`.
# To accept a measured change, rewrite the snapshot: EROS_CU_WRITE=1 (and commit it).
set -euo pipefail
cd "$(dirname "$0")/.."
CARGO_PROFILE_DEV_DEBUG=0 cargo test -p eros-engine-tests --test cu \
  every_instruction_fits_and_matches_the_snapshot -- --nocapture --exact 2>&1 \
  | tee /dev/stderr | grep -E '^\| ' > /dev/null
echo "cu-check: engine instructions within snapshot (+5%) and at least 10% below 1,400,000 CU"
python3 scripts/oracle_cu.py
python3 scripts/oracle_cu.py --native
