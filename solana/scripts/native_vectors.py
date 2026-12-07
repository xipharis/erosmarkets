#!/usr/bin/env python3
"""CP08 settlement expectations from the existing independent Fraction reference."""
import json
from pathlib import Path
import sys

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT))
from reference.a.ledger import Account, fill
from reference.a.settlement import payout
from reference.common.units import Q
from fractions import Fraction

long, short, fees = fill(Account(cash_q=100_000 * Q), Account(cash_q=100_000 * Q), 10, 500)
assert fees == 0
bid, ask = 520, 540
invalid = Fraction(bid + ask, 2 * 1000)
values = {name: [payout(long, price), payout(short, price)]
          for name, price in [("YES", Fraction(1)), ("INVALID", invalid), ("INVALID_FALLBACK", Fraction(1, 2))]}
encoded = json.dumps({"source": "reference.a.ledger.fill and reference.a.settlement.payout",
                      "allocation_atoms": 100_000, "lots": 10, "tick": 500,
                      "dex_bid_tick": bid, "dex_ask_tick": ask,
                      "invalid_price_wad": int(invalid * 10**18),
                      "payouts": values}, indent=2) + "\n"
path = ROOT / "solana/tests/fixtures/native-payouts.json"
if "--check" in sys.argv:
    if path.read_text() != encoded:
        raise SystemExit("native payout reference vector is stale")
else:
    path.write_text(encoded)
