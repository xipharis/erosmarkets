#!/usr/bin/env python3
"""CP06 scenario library: writes solana/tests/scenarios/<name>.json.

A scenario is a list of named steps both drivers run (the action vocabulary of
`sample_solidity_engine.py`): parity.py turns it into a forge test on the unchanged Solidity
`BookRiskEngine`, and `tests/engine-tests/tests/parity.rs` runs it on the program. Times are
offsets from the harness T0; every `warp` names its block/slot. Actors: traders 1.., the reserve
LP 100, the keeper 200.

`expect` holds checkpoints worked out by hand from the scenario script (never from either
implementation): a step's return value, or a trader's final (lots, cashQ).

    python3 solana/scripts/scenarios.py            # write the files
    python3 solana/scripts/scenarios.py --check    # exit 1 if a file would change
"""
from __future__ import annotations

import json
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
OUT = ROOT / "solana" / "tests" / "scenarios"
Q = 10**18
USDC = 10**6
LP, KEEPER = 100, 200


class S:
    def __init__(self, name: str, about: str, horizon: int = 86_400):
        self.name, self.about, self.horizon = name, about, horizon
        self.steps: list[dict] = []
        self.expect: list[dict] = []
        self.t, self.slot = 0, 1

    def op(self, op: str, **kw) -> int:
        self.steps.append({"op": op, **kw})
        return len(self.steps) - 1

    def warp(self, t: int) -> None:
        self.t, self.slot = t, self.slot + 1
        self.op("warp", t=t, slot=self.slot)

    def fund(self, who: int, atoms: int, reserve: bool = False) -> None:
        self.op("deposit", who=who, atoms=atoms)
        self.op("allocate", who=who, atoms=atoms, reserve=int(reserve))

    def feed_window(self, start: int, secs: int, price: int) -> None:
        """Index point + book capture every 10 s over [start, start + secs]."""
        t = start
        while t <= start + secs:
            self.warp(t)
            self.op("feed", price=price)
            self.op("sample")
            t += 10

    def place(self, who, kind, buy, tick, size, reduce=0, max_fills=4, expiry=0) -> int:
        return self.op("place", who=who, kind=kind, buy=int(buy), reduce=reduce, tick=tick,
                       size=size, max_fills=max_fills, expiry=expiry)

    def ret(self, step: int, value: str) -> None:
        self.expect.append({"step": step, "ret": value})

    def reverts(self, step: int, error: str) -> None:
        self.expect.append({"step": step, "revert": error})

    def acct(self, trader: int, lots: int, cash_q: int) -> None:
        self.expect.append({"acct": trader, "lots": str(lots), "cash_q": str(cash_q)})

    def json(self) -> str:
        return json.dumps({"name": self.name, "about": self.about,
                           "listing": {"scheduled_t_secs": self.horizon},
                           "steps": self.steps, "expect": self.expect}, indent=1) + "\n"


def seeded_1x(s: S, traders: int, usdc: int = 1_000) -> None:
    """Reserve 100,000 USDC, activation, `traders` funded traders, a minute of index at 0.500."""
    s.fund(LP, 100_000 * USDC, reserve=True)
    s.op("activate_market")
    for w in range(1, traders + 1):
        s.fund(w, usdc * USDC)
    s.feed_window(0, 60, 500)


def halt_payout_chunks_claim_once() -> S:
    s = S("halt_payout_chunks_claim_once",
          "Trader 1 buys 1,000 lots at 0.540 from trader 2 (fully backed); an early halt; snapshot "
          "and payout prepared one account per chunk; YES; each trader claims once, a second claim "
          "has no effect.")
    seeded_1x(s, 3)
    s.place(2, 2, False, 540, 1000)
    s.place(1, 1, True, 540, 1000)
    s.place(3, 2, True, 480, 500)  # a resting bid that never fills
    s.warp(120)
    s.op("oracle_halt")
    for _ in range(3):
        s.op("snap", max=1)
    s.ret(s.op("settle", y=1), "1")
    # Payout preparation is several bounded passes (scan, allocate, reserve), one account each.
    for _ in range(8):
        s.op("pay", max=1)
    s.ret(s.op("finish_prep"), "1")
    # YES pays 1,000 atoms a lot. Trader 1 paid 540,000 atoms for 1,000 lots; trader 2 received them.
    s.ret(s.op("claim", who=1), str(1_000 * USDC - 540_000 + 1_000_000))
    s.ret(s.op("claim", who=2), str(1_000 * USDC + 540_000 - 1_000_000))
    s.ret(s.op("claim", who=3), str(1_000 * USDC))
    # Once only: nothing is left to claim, and the vault refuses an empty claim (EVM
    # `CollateralVault.claim`: `atoms == 0` reverts `BadUnits`), so a retry has no effect.
    for w in (1, 2, 3):
        s.reverts(s.op("claim", who=w), "BadUnits")
    s.acct(1, 1000, (1_000 * USDC - 540_000) * Q)
    s.acct(2, -1000, (1_000 * USDC + 540_000) * Q)
    return s


SCENARIOS = [halt_payout_chunks_claim_once]


def main(argv: list[str]) -> int:
    OUT.mkdir(parents=True, exist_ok=True)
    changed = []
    for f in SCENARIOS:
        s = f()
        p = OUT / f"{s.name}.json"
        text = s.json()
        if not p.exists() or p.read_text() != text:
            changed.append(p.name)
            if "--check" not in argv:
                p.write_text(text)
    if "--check" in argv:
        print("scenarios current" if not changed else f"stale: {changed}")
        return 1 if changed else 0
    print(f"wrote {len(SCENARIOS)} scenarios" + (f" ({len(changed)} changed)" if changed else ""))
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
