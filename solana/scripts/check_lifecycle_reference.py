#!/usr/bin/env python3
"""Replay the CP04 leveraged lifecycle trace with the Python reference (audit fix).

`solana/crates/eros-risk/tests/leveraged_lifecycle.rs` drives the Rust engine through a whole
market life (seed, allocations, a leveraged long and short, 48 hourly epochs of funding and
premium, top-ups, wind-down, halt, settlement for YES, NO and INVALID) and commits its economic
trace to `tests/vectors/leveraged_lifecycle.json`.

This script replays the same script with the reference modules only (exact integers and
`fractions.Fraction`), never with numbers it reads as results:

- each epoch's rate is `pricing.funding_rate(mark, index)` from the mark and index the engine
  priced the opening from (zero when funding is frozen, as at T - 12 h), and its budget is
  `funding.open_epoch`'s, from the reference coverage slack and open interest;
- every account sync is replayed: the funding payment from `funding.advance` / `funding.sync`,
  and the premium charge from `premium_integral.cumulative` over the account's segment, with the
  segment restarts and 6 h surcharges of `premium_epochs.mutate` and the hourly capitalization;
- fills and allocations move cash through `ledger.fill`;
- payouts are `settlement.payout` of the final ledger at 1, 0 and the INVALID fallback price,
  and the reserve LP's redemption is the reference `settlement.allocation` residual.

Every engine number in the trace (rates, budgets, funding payments, premium charges, payouts) must
equal the reference's. `--write` records the verdict in the vector file; the default checks
that the recorded verdict is current. Exit 1 on any difference.
"""
import json
import sys
from dataclasses import dataclass
from fractions import Fraction as F
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT))

from reference.a import coverage as cov  # noqa: E402
from reference.a import funding as fd  # noqa: E402
from reference.a import ledger as lg  # noqa: E402
from reference.a import premium_integral as pi  # noqa: E402
from reference.a import settlement as st  # noqa: E402
from reference.b import pricing as pr  # noqa: E402
from reference.common.units import PAYOFF_Q_PER_LOT as U, Q  # noqa: E402

VECTOR = ROOT / "solana/crates/eros-risk/tests/vectors/leveraged_lifecycle.json"
SURCHARGE_SECS = 6 * 3600
FLOOR_SECS = 12 * 3600


@dataclass
class Acct:
    cash: int = 0
    lots: int = 0
    checkpoint: int = 0
    paid: int = 0  # premium posted this epoch
    seg_cash: int = 0  # principal cash at the segment start
    seg_start: int = 0
    posted: int = 0  # premium posted in this segment
    surcharge_until: int = 0
    last_touched: int = 0

    def account(self):
        return lg.Account(self.lots, self.cash)


class Replay:
    def __init__(self, consts):
        self.T = consts["T"]
        self.h0 = int(consts["hazard0_wad_per_day"])
        self.h1 = int(consts["hazard1_wad_per_day"])
        self.load = int(consts["load_wad"])
        self.fallback = int(consts["fallback_price_wad"])
        self.reserve = lg.Account(0, 0)
        self.acct = {}
        self.epoch = None
        self.stop = 0  # the epoch's funding stop (start when disabled, else end)
        self.prices = None
        self.diffs = []
        self.checked = 0

    def expect(self, what, engine, ref):
        self.checked += 1
        if int(engine) != int(ref):
            self.diffs.append(f"{what}: engine {engine}, reference {ref}")

    def a(self, who):
        return self.acct.setdefault(who, Acct())

    # -------------------------------------------------------------- premium segments

    def restart(self, x: Acct, at, lots_before, principal_before):
        """`premium_epochs.mutate`: a cash or position change restarts the segment; a raised
        principal deficit earns the surcharge."""
        before = cov.deficits(lg.Account(lots_before, principal_before))
        after = cov.deficits(lg.Account(x.lots, x.cash + x.paid))
        if any(b > c for b, c in zip(after, before)):
            x.surcharge_until = at + SURCHARGE_SECS
        x.seg_cash = x.cash + x.paid
        x.seg_start = at
        x.posted = 0

    def seg_start(self, x: Acct):
        return max(x.seg_start, self.epoch.start)

    # -------------------------------------------------------------- funding

    def oi(self):
        return sum(x.lots for x in self.acct.values() if x.lots > 0)

    def advance(self, to):
        if self.epoch.stopped:
            return
        e, rp = fd.advance(self.epoch, to, to, self.epoch.end, self.oi(), self.reserve.lots)
        if e.stopped and not self.epoch.stopped and e.last < e.end:
            self.stop = e.last
        self.epoch = e
        self.reserve = lg.Account(self.reserve.lots, self.reserve.cash_q - rp)

    def sync(self, ev):
        x, cutoff = self.a(ev["who"]), ev["cutoff"]
        self.advance(cutoff)
        e, cash, cp = fd.sync(self.epoch, x.lots, x.checkpoint, x.cash)
        self.expect(f"funding {ev['who']} @{cutoff}", ev["funding_q"], x.cash - cash)
        self.epoch, x.cash, x.checkpoint = e, cash, cp
        charge = 0
        start = self.seg_start(x)
        if cutoff > x.last_touched and cutoff > start:
            total = pi.cumulative(x.seg_cash, x.lots, self.epoch.rate, start, cutoff, self.stop,
                                  x.surcharge_until, self.h0, self.h1, self.load)
            charge = pi.cumulative_charge(total, x.posted)
            x.posted += charge
        self.expect(f"premium {ev['who']} @{cutoff}", ev["premium_q"], charge)
        x.cash -= charge
        x.paid += charge
        self.reserve = lg.Account(self.reserve.lots, self.reserve.cash_q + charge)
        x.last_touched = max(x.last_touched, cutoff)

    def open(self, ev):
        at = ev["start"]
        if self.epoch is not None:
            # The sweep touched everyone at the cutoff: nothing is left in clearing or cushion.
            if self.epoch.clearing != 0 or self.epoch.cushion != 0:
                self.diffs.append(f"epoch {ev['epoch']}: funding not fully settled at the sweep")
            for x in self.acct.values():
                x.paid = x.posted = 0
                x.seg_cash, x.seg_start, x.checkpoint = x.cash, 0, 0
        rate = 0
        if self.prices is not None and self.prices["at"] == at and at < self.T - FLOOR_SECS:
            rate = pr.funding_rate(int(self.prices["mark_wad"]), int(self.prices["index_wad"]))
        self.expect(f"epoch {ev['epoch']} rate", ev["rate"], rate)
        d0 = sum(cov.deficits(x.account())[0] for x in self.acct.values())
        d1 = sum(cov.deficits(x.account())[1] for x in self.acct.values())
        slack = max(0, min(cov.slacks(self.reserve, d0, d1)))
        oi = self.oi()
        if oi == 0 or rate == 0 or at >= self.T - FLOOR_SECS:
            e = fd.Epoch(at, ev["end"], at, rate, 0, 0, stopped=True)
            self.stop = at
        else:
            e = fd.open_epoch(at, ev["end"], rate, oi, slack)
            self.stop = ev["end"]
        self.expect(f"epoch {ev['epoch']} budget", ev["budget_q"], e.budget)
        self.epoch = e
        self.prices = None

    # -------------------------------------------------------------- script

    def run(self, events):
        for ev in events:
            k = ev["kind"]
            if k == "seed":
                self.reserve = lg.Account(0, int(ev["atoms"]) * Q)
            elif k == "allocate":
                x = self.a(ev["who"])
                lots, principal = x.lots, x.cash + x.paid
                x.cash += int(ev["atoms"]) * Q
                if self.epoch is not None:
                    self.restart(x, ev["at"], lots, principal)
                else:
                    x.seg_cash = x.cash
            elif k == "fill":
                b, s = self.a(ev["buyer"]), self.a(ev["seller"])
                before = [(y.lots, y.cash + y.paid) for y in (b, s)]
                nb, ns, fees = lg.fill(b.account(), s.account(), ev["lots"], ev["tick"])
                self.expect("fill fees", ev["fees_q"], fees)
                b.lots, b.cash, s.lots, s.cash = nb.lots, nb.cash_q, ns.lots, ns.cash_q
                for y, (lots, principal) in zip((b, s), before):
                    self.restart(y, ev["at"], lots, principal)
            elif k == "sync":
                self.sync(ev)
            elif k == "prices":
                self.prices = ev
            elif k == "epoch":
                self.open(ev)
            elif k == "takeover":
                self.diffs.append(f"unexpected takeover of {ev['who']}")
            else:
                self.diffs.append(f"unknown event {k}")

    def settle(self, s, traders):
        y = s["outcome"]
        price = F(self.fallback, Q) if y == "invalid" else F(y)
        claims = [st.payout(self.a(w).account(), price) for w in traders]
        for w, engine, ref in zip(traders, s["trader_atoms"], claims):
            self.expect(f"payout {w} at {y}", engine, ref)
        # The reserve's residual after the traders' claims goes to the single LP shareholder.
        asset_q = self.reserve.cash_q + sum(self.a(w).cash for w in traders)
        asset_q += sum(self.a(w).lots for w in traders) * U * price + self.reserve.lots * U * price
        payouts, _treasury = st.allocation(int(asset_q), claims, 0, [], [1])
        self.expect(f"lp at {y}", s["lp_atoms"], payouts[0])


def check(data):
    traders = sorted({e["who"] for e in data["script"] if e["kind"] == "allocate"})
    out = {"checked": 0, "differences": []}
    for s in data["settlements"]:
        r = Replay(data["constants"])
        r.run(data["script"] + s.get("events", []))
        r.settle(s, traders)
        out["checked"] += r.checked
        out["differences"] += [f"[{s['outcome']}] {d}" for d in r.diffs]
    out["verdict"] = "match" if not out["differences"] else "differs"
    return out


def main():
    write = "--write" in sys.argv[1:]
    data = json.loads(VECTOR.read_text())
    got = check(data)
    for d in got["differences"][:40]:
        print(d)
    print(f"{got['checked']} engine values checked against the reference: {got['verdict']}")
    if write:
        data["reference"] = {"verdict": got["verdict"], "checked": got["checked"]}
        VECTOR.write_text(json.dumps(data, indent=2) + "\n")
    elif data.get("reference") != {"verdict": got["verdict"], "checked": got["checked"]}:
        print("the recorded reference verdict is stale: rerun with --write")
        return 1
    return 0 if got["verdict"] == "match" else 1


if __name__ == "__main__":
    sys.exit(main())
