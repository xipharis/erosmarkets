#!/usr/bin/env bash
# CP06 (R8): run every scenario on the unchanged Solidity engine and on the eros-engine program,
# and fail on any difference. Needs `forge` and an `anchor build -p eros_engine` first.
set -euo pipefail
cd "$(dirname "$0")/../.."
python3 solana/scripts/scenarios.py --check
exec python3 solana/scripts/parity.py
