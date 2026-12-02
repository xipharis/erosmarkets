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
        # Known divergences (audit fix 5): steps a Solana work bound refuses, with both chains'
        # expected lines, and checkpoints that hold on the full EVM run.
        self.diverge: list[dict] = []
        self.evm_expect: list[dict] = []
        self.t, self.slot = 0, 1
        # Order ids are indexed by placement order of resting orders (both drivers record each
        # `OrderPlaced`); the market maker's live quotes by that index.
        self.rested = 0
        self.mm_live: list[int] = []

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

    def place(self, who, kind, buy, tick, size, reduce=0, max_fills=4, expiry=0, rests=False) -> int:
        """`rests`: the order is known to rest whole (a funded post-only quote), so its id is the
        next `OrderPlaced` id."""
        if rests:
            self.rested += 1
        return self.op("place", who=who, kind=kind, buy=int(buy), reduce=reduce, tick=tick,
                       size=size, max_fills=max_fills, expiry=expiry)

    def ret(self, step: int, value: str) -> None:
        self.expect.append({"step": step, "ret": value})

    def reverts(self, step: int, error: str) -> None:
        self.expect.append({"step": step, "revert": error})

    def acct(self, trader: int, lots: int, cash_q: int) -> None:
        self.expect.append({"acct": trader, "lots": str(lots), "cash_q": str(cash_q)})

    def diverges(self, step: int, evm: str, solana: str, why: str) -> None:
        self.diverge.append({"step": step, "evm": evm, "solana": solana, "why": why})

    def evm_acct(self, trader: int, lots: int, cash_q: int) -> None:
        self.evm_expect.append({"acct": trader, "lots": str(lots), "cash_q": str(cash_q)})

    def evm_ret(self, step: int, value: str) -> None:
        self.evm_expect.append({"step": step, "ret": value})

    def json(self) -> str:
        d = {"name": self.name, "about": self.about, "listing": {"scheduled_t_secs": self.horizon},
             "steps": self.steps, "expect": self.expect}
        if self.diverge:
            d["diverge"], d["evm_expect"] = self.diverge, self.evm_expect
        return json.dumps(d, indent=1) + "\n"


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
    s.reverts(s.op("claim", who=1), "Unauthorized")
    s.reverts(s.op("claim_trader", who=1), "BadState")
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
    s.ret(s.op("claim_trader", who=2), str(1_000 * USDC + 540_000 - 1_000_000))
    s.ret(s.op("claim", who=3), str(1_000 * USDC))
    # Once only: nothing is left to claim, and the vault refuses an empty claim (EVM
    # `CollateralVault.claim`: `atoms == 0` reverts `BadUnits`), so a retry has no effect.
    for w in (1, 2, 3):
        s.reverts(s.op("claim_trader" if w == 2 else "claim", who=w), "BadUnits")
    s.op("notice", who=LP)
    s.warp(s.t + 7 * 86_400)
    s.ret(s.op("redeem", who=LP), str(100_000 * USDC))
    s.ret(s.op("claim", who=LP), str(100_000 * USDC))
    s.acct(1, 1000, (1_000 * USDC - 540_000) * Q)
    s.acct(2, -1000, (1_000 * USDC + 540_000) * Q)
    return s


FIRST_END = 800  # the harness T0 (1,000,000) is 46:40 into an hour: the first epoch ends at +800 s
MM = 50          # the market maker of the leveraged scenarios


def roll(s: S, at: int) -> None:
    """One complete rollover at epoch end `at` (few participants: one page)."""
    s.warp(at)
    s.op("begin_roll")
    s.op("roll_page", max=32)
    s.op("finish_roll")


def roll_until(s: S, until: int, done: list[int]) -> None:
    """Hourly rollovers at every epoch end in (last, until]."""
    e = FIRST_END + 3600 * len(done)
    while e <= until:
        roll(s, e)
        done.append(e)
        e += 3600


def cancel_quotes(s: S) -> None:
    """Cancel the market maker's live quotes by id (`cancel_all` is an O(1) epoch bump that leaves
    stale orders in the book until a taker prunes them, which blinds the depth sampler)."""
    for k in s.mm_live:
        s.op("cancel", who=MM, order=k)
    s.mm_live = []


def quote(s: S, p: int, size: int = 5_000_000) -> None:
    """The market maker replaces its quotes: one bid and one ask 10 ticks around `p`."""
    cancel_quotes(s)
    for buy, tick in ((True, p - 10), (False, p + 10)):
        s.place(MM, 2, buy, tick, size, rests=True)
        s.mm_live.append(s.rested - 1)


def sealed(s: S, t: int, price: int) -> None:
    """An index point at `t`, then a book capture in the next slot (sealed by the next point)."""
    s.warp(t)
    s.op("feed", price=price)
    s.slot += 1
    s.op("warp", t=t, slot=s.slot)
    s.op("sample")


def leverage_on(s: S, price: int, reserve_usdc: int, traders: dict[int, int]) -> int:
    """The leveraged market of the Solana leverage tests: reserve, activation, funded traders and
    market maker, a quoted warm-up, pricing activation, the calibrated 5x profile staged and active
    after the first rollover, quotes renewed. Returns the time it is ready."""
    s.fund(LP, reserve_usdc * USDC, reserve=True)
    s.op("activate_market")
    # Traders register first, so actor n is trader id n; the market maker is the next id.
    for w, usdc in traders.items():
        s.fund(w, usdc * USDC)
    s.fund(MM, 1_000_000 * USDC)
    sealed(s, 0, price)
    quote(s, price)
    for t in range(10, 130, 10):
        sealed(s, t, price)
        s.op("activate_pricing")
    s.op("stage_profile")
    for t in range(130, FIRST_END, 10):
        sealed(s, t, price)
    cancel_quotes(s)
    sealed(s, FIRST_END, price)
    s.op("begin_roll")
    s.op("roll_page", max=32)
    s.op("finish_roll")
    quote(s, price)
    for t in range(FIRST_END + 10, FIRST_END + 80, 10):
        sealed(s, t, price)
    return FIRST_END + 70


def direct_5x_entry() -> S:
    s = S("direct_5x_entry",
          "risk_spec 'Executable direct 5x entry fixture': index and mark 0.600, the calibrated 5x "
          "profile, 29 days to T. A flat taker with 120 USDC buys 1,000,000 lots at 600 from a "
          "flat maker that deposited 400 USDC and rests the ask; reserve 100,000 USDC.",
          horizon=29 * 86_400 + 900)
    t = leverage_on(s, 600, 100_000, {1: 120, 2: 400})
    s.place(2, 2, False, 600, 1_000_000)
    s.warp(t)
    s.ret(s.place(1, 1, True, 600, 1_000_000), "0")  # IOC: nothing rests
    # Spec values: taker x=+1,000,000 lots, cash 120 - 600 = -480 USDC; maker cash 400 + 600.
    s.acct(1, 1_000_000, -480 * USDC * Q)
    s.acct(2, -1_000_000, 1_000 * USDC * Q)
    return s


def index_rise_close_profit() -> S:
    s = S("index_rise_close_profit",
          "A long buys 1,000 lots at 0.510 (fully backed), the index rises to 0.560, the long sells "
          "reduce-only at 0.560 into a resting bid, then releases its market cash and withdraws.")
    seeded_1x(s, 3)
    s.place(2, 2, False, 510, 1000)
    s.place(1, 1, True, 510, 1000)
    s.op("request_reduce_only")
    s.op("clear_reduce_only")
    s.feed_window(80, 300, 560)
    s.place(3, 2, True, 560, 1000)
    s.place(1, 1, False, 560, 1000, reduce=1)
    gain = 1_000 * USDC - 510_000 + 560_000  # 1,000.05 USDC
    s.op("release", who=1, atoms=gain)
    s.ret(s.op("withdraw", who=1, atoms=gain), "0")
    s.acct(1, 0, 0)
    s.acct(3, 1000, (1_000 * USDC - 560_000) * Q)
    return s


def maker_remainder_and_cancel_all() -> S:
    s = S("maker_remainder_and_cancel_all",
          "A maker rests 1,000 lots at 0.520; a taker fills 400; the 600-lot remainder rests; the "
          "maker cancels all (epoch bump); a second taker cannot fill the stale remainder; the maker "
          "quotes 300 at 0.525 in the new epoch and it fills.")
    seeded_1x(s, 3)
    s.place(2, 2, False, 520, 1000)
    s.place(1, 1, True, 520, 400)
    s.op("cancel_all", who=2)
    s.place(3, 1, True, 520, 600)  # stale: pruned, nothing fills
    s.place(2, 2, False, 525, 300)
    s.place(3, 1, True, 525, 300)
    s.acct(1, 400, (1_000 * USDC - 400 * 520) * Q)
    s.acct(2, -700, (1_000 * USDC + 400 * 520 + 300 * 525) * Q)
    s.acct(3, 300, (1_000 * USDC - 300 * 525) * Q)
    return s


def wind_down_schedule() -> S:
    s = S("wind_down_schedule",
          "Hourly rollovers through a one-day market: at T-12.5h a fully backed order is still "
          "admitted; at T-12h the floor invalidates old orders (a stale bid cannot fill) and the "
          "floor sweep reconciles; at T-1h only reductions trade (a new bid is rejected, both sides "
          "close against each other); at T the scheduled halt.")
    T = 86_400
    seeded_1x(s, 3)
    s.place(2, 2, False, 500, 1000)
    s.place(1, 1, True, 500, 1000)
    s.place(3, 2, True, 480, 100)  # rests; invalidated at the floor
    done: list[int] = []
    roll_until(s, T - 45_000, done)
    s.feed_window(T - 45_000, 60, 500)
    s.place(3, 2, True, 470, 10)  # backing grace: fully backed, admitted
    roll_until(s, T - 43_200, done)
    s.feed_window(T - 43_200, 60, 500)
    s.ret(s.op("floor_sweep", max=32), "2")  # reconciled
    s.place(1, 1, False, 480, 100, reduce=1)  # the old bid is stale: nothing fills
    roll_until(s, T - 3_600, done)
    s.feed_window(T - 3_600, 60, 500)
    s.ret(s.place(3, 2, True, 490, 10), "0")  # reduce-only: new exposure rejected
    s.place(2, 2, True, 490, 1000, reduce=1)
    s.place(1, 1, False, 490, 1000, reduce=1)
    roll_until(s, T - 1, done)
    s.warp(T)
    s.op("sched_halt")
    s.acct(1, 0, (1_000 * USDC - 500_000 + 490_000) * Q)
    s.acct(2, 0, (1_000 * USDC + 500_000 - 490_000) * Q)
    return s


def invalid_outcome_settlement() -> S:
    s = S("invalid_outcome_settlement",
          "Trader 1 buys 1,000 lots at 0.540 from trader 2; an early halt; INVALID is final but "
          "waits for T; at T + 1 h the listed 0.5 fallback is captured (no full index window); "
          "payouts at 0.5.")
    seeded_1x(s, 2)
    s.place(2, 2, False, 540, 1000)
    s.place(1, 1, True, 540, 1000)
    s.warp(120)
    s.op("oracle_halt")
    s.ret(s.op("settle_invalid"), "1")
    for _ in range(3):
        s.op("snap", max=1)
    s.warp(86_400 + 3_600)
    s.op("capture_invalid")
    for _ in range(8):
        s.op("pay", max=1)
    s.ret(s.op("finish_prep"), "1")
    # At 0.5 a lot pays 500 atoms.
    s.ret(s.op("claim", who=1), str(1_000 * USDC - 540_000 + 500_000))
    s.ret(s.op("claim", who=2), str(1_000 * USDC + 540_000 - 500_000))
    return s


def fast_startup() -> S:
    s = S("fast_startup",
          "FastStartup.t.sol: funded makers quote 0.490/0.510 from the first index point; INDEX, "
          "PERP and BASIS history build in parallel; pricing activates exactly 60 s after launch.")
    s.fund(LP, 100_000 * USDC, reserve=True)
    s.op("activate_market")
    for w in (1, 2):
        s.fund(w, 1_000 * USDC)
    s.warp(0)
    s.op("feed", price=500)
    s.place(1, 2, True, 490, 500)
    s.place(2, 2, False, 510, 500)
    t = 0
    while t <= 70:
        s.slot += 1
        s.op("warp", t=t, slot=s.slot)
        s.op("sample")
        a = s.op("activate_pricing")
        if t == 50:
            s.reverts(a, "PricingActivationUnavailable")
        if t == 60:
            s.ret(a, "0")
            break
        s.warp(t + 10)
        s.op("feed", price=500)
        t += 10
    return s


def _leveraged_long(s: S, t: int, who: int, seller: int) -> int:
    """`who` buys 4,000,000 lots at 0.500 (2,000 USDC notional on 1,000 USDC: 2x) from `seller`'s
    20,000,000-lot ask. One request that passes at full size, inside every Solana bound (the
    differences are pinned by the known-divergence scenarios instead)."""
    s.place(seller, 2, False, 500, 20_000_000, rests=True)
    for k in range(1, 9):
        sealed(s, t + 10 * k, 500)
    t += 80
    s.place(who, 1, True, 500, 4_000_000)
    return t


def _drops(s: S, t: int, trader: int, partner: int, steps: int) -> int:
    """Lower index and book 30 ticks every 130 s, with a thin book; liquidate after each step."""
    p = 500
    for _ in range(steps):
        p -= 30
        quote(s, p, 500)
        for k in range(13):
            sealed(s, t + 10 * k, p)
        t += 130
        s.op("liquidate", trader=trader, max_lots=2**62, max_exam=1, partner=partner)
    return t


def liquidation_cascade_thin_book() -> S:
    s = S("liquidation_cascade_thin_book",
          "Two leveraged longs; the index falls 0.030 every 130 s against a thin book (500-lot "
          "quotes). Each step a keeper liquidates trader 1 naming the other long as partner (a pair "
          "needs opposite sides: skipped), closes what the thin book takes, and only once fresh "
          "equity is <= 0 takes the whole account into the reserve.",
          horizon=10 * 86_400)  # leverage needs time to T: margin grows as T approaches
    t = leverage_on(s, 500, 100_000, {1: 1_000, 2: 1_000, 3: 1_000_000})
    t = _leveraged_long(s, t, 1, 3)
    s.place(2, 1, True, 500, 4_000_000)
    t = _drops(s, t, 1, 2, 14)
    # Each step returns (mode, pair lots, book lots): four steps still above maintenance (mode
    # 0); three reduce steps each closing the thin book's 500-lot bid (mode 2; the same-side
    # partner is skipped, pairing is covered by raised_work_bounds); one reduce step that closes
    # nothing; then mode 3, fresh equity <= 0, on every later step.
    liqs = [i for i, st in enumerate(s.steps) if st["op"] == "liquidate"]
    for i, want in zip(liqs, ["0,0,0"] * 4 + ["2,0,500"] * 3 + ["2,0,0"] + ["3,0,0"] * 6, strict=True):
        s.ret(i, want)
    # Takeover moves the whole account (cash and position) into the reserve.
    s.acct(1, 0, 0)
    return s


def fee_escrow_and_keeper_fees() -> S:
    s = S("fee_escrow_and_keeper_fees",
          "A keeper liquidates a leveraged long into the book (fee: one atom per lot, half to the "
          "reserve, half to the keeper); the market halts and settles YES; payout preparation "
          "reclassifies the protocol and keeper fees into escrow; the keeper and the treasury "
          "withdraw.",
          horizon=10 * 86_400)
    t = leverage_on(s, 500, 100_000, {1: 1_000, 3: 1_000_000})
    t = _leveraged_long(s, t, 1, 3)
    t = _drops(s, t, 1, 0, 5)  # four not yet eligible, then one 500-lot close into the thin book
    s.ret(len(s.steps) - 1, "2,0,500")
    s.warp(t)
    s.op("oracle_halt")
    for _ in range(4):
        s.op("snap", max=32)
    s.ret(s.op("settle", y=1), "1")
    for _ in range(6):
        s.op("pay", max=32)
    s.ret(s.op("finish_prep"), "1")
    # Fee: one atom per lot closed, half to the keeper (500 lots -> 250 atoms), half to the
    # reserve; the trading fee is zero, so the treasury has nothing.
    s.ret(s.op("withdraw_keeper"), "250")
    s.ret(s.op("withdraw_treasury"), "0")
    return s


def raised_work_bounds() -> S:
    s = S("raised_work_bounds",
          "The approved CP06 bounds: an eight-maker sweep; a five-cancel/three-place batch using 3+3+2 "
          "halvings and six fills; then a conservative profile and hazard increase at rollover make opposite leveraged "
          "accounts deficient, allowing a 400,000-lot pair followed by three book examinations.",
          horizon=10 * 86_400)
    traders = {1: 1_000, 2: 100, 3: 1_000_000, **{w: 1_000 for w in range(4, 14)}}
    t = leverage_on(s, 500, 100_000, traders)
    for w in range(4, 12):
        s.place(w, 2, False, 497 + w, 100, rests=True)
    s.ret(s.place(12, 1, True, 508, 800, max_fills=8), "0")
    s.acct(12, 800, (1_000 * USDC - 403_600) * Q)
    for w in range(4, 10):
        s.place(w, 2, False, 501 + (w - 4) // 2, 200_000, rests=True)
    sealed(s, t + 10, 500)
    sealed(s, t + 20, 500)
    cancels = []
    for tick in range(400, 405):
        cancels.append(s.rested)
        s.place(13, 2, True, tick, 1, rests=True)
    places = [dict(kind=1, buy=1, reduce=0, tick=tick, size=lots << halves,
                   max_fills=2, expiry=0)
              for tick, lots, halves in [(501, 4_100_000, 3), (502, 3_000_000, 3), (503, 3_000_000, 2)]]
    s.ret(s.op("batch", who=13, cancels=cancels, places=places), "0,0,0")
    s.acct(13, 1_200_000, (1_000 * USDC - 602_400_000) * Q)
    t = _leveraged_long(s, t + 20, 1, 3)
    s.op("cancel", who=3, order=s.rested - 1)
    # A small opposite partner, opened at the same mark. The hazard increase makes the
    # maintenance requirement exceed both positive equities without moving the price.
    s.place(3, 2, True, 500, 400_000, rests=True)
    s.place(2, 1, False, 500, 400_000)
    s.op("stage_profile", h0_secs=86_400)
    s.op("raise_hazards", h0=10_000_000, h1=10_000_000)
    for at in range(FIRST_END + 3530, FIRST_END + 3600, 10):
        sealed(s, at, 500)
    cancel_quotes(s)
    sealed(s, FIRST_END + 3600, 500)
    roll(s, FIRST_END + 3600)
    s.op("clear_reduce_only")
    quote(s, 500, 500)
    for at in range(FIRST_END + 3610, FIRST_END + 3680, 10):
        sealed(s, at, 500)
    for w in (3, 4):
        s.place(w, 2, True, 490, 1_000)
    s.ret(s.op("liquidate", trader=1, max_lots=2**62, max_exam=3, partner=2), "2,400000,2500")
    return s


def known_divergence_taker_bounds() -> S:
    s = S("known_divergence_taker_bounds",
          "Audit fix 5, on a fully backed market. (1) A taker sweeps 5 makers: identical since "
          "maxFills is 8 on both chains (SD-03b). (2) A taker asks for 896,000,000 lots at 0.500 "
          "with cash for 2,000,000: EVM halves nine times to 1,750,000 and fills; Solana's eight "
          "halvings (SD-03a) reach 3,500,000, which still fails, and it rejects the order.")
    s.fund(LP, 100_000 * USDC, reserve=True)
    s.op("activate_market")
    for w in range(1, 8):
        s.fund(w, 1_000 * USDC)
    s.fund(8, 2_000 * USDC)
    s.feed_window(0, 60, 500)
    for w in range(2, 7):  # five makers, 100 lots each at 0.510 .. 0.514
        s.place(w, 2, False, 508 + w, 100, rests=True)
    s.place(1, 1, True, 514, 500, max_fills=5)
    s.place(8, 2, False, 500, 2_000_000, rests=True)
    # 896,000,000 = 1,750,000 * 2^9: after 8 halvings 3,500,000 (fails), after 9 1,750,000.
    big = s.place(7, 1, True, 500, 896_000_000)
    s.diverges(big, "ok|0", "ok|0",
               "SD-03a: EVM halves up to 64 times (nine here, to 1,750,000, which passes); Solana "
               "stops after eight at 3,500,000, which fails, and the IOC is rejected without a fill")
    # Both chains: taker 1 pays 100 x (510 + 511 + 512 + 513 + 514) = 256,000 atoms for 500 lots;
    # each maker w sells 100 at 508 + w.
    for chk in (s.acct, s.evm_acct):
        chk(1, 500, (1_000 * USDC - 256_000) * Q)
        for w in range(2, 7):
            chk(w, -100, (1_000 * USDC + 100 * (508 + w)) * Q)
    # EVM: taker 7 pays 1,750,000 x 500 = 875,000,000 atoms; maker 8 receives it.
    s.evm_acct(7, 1_750_000, (1_000 * USDC - 875_000_000) * Q)
    s.evm_acct(8, -1_750_000, (2_000 * USDC + 875_000_000) * Q)
    # Solana: taker 7 and maker 8 hold exactly what they deposited.
    s.acct(7, 0, 1_000 * USDC * Q)
    s.acct(8, 0, 2_000 * USDC * Q)
    return s


def known_divergence_liquidation_examinations() -> S:
    s = S("known_divergence_liquidation_examinations",
          "Audit fix 5, on the leveraged market of fee_escrow_and_keeper_fees: the long becomes "
          "eligible at the fifth 0.030 drop, where four makers bid 500 lots each. A keeper asks for "
          "four examinations (EVM up to 64, Solana 3, SD-03c): EVM closes 2,000 lots against all "
          "four bids, Solana refuses the request.",
          horizon=10 * 86_400)
    t = leverage_on(s, 500, 100_000, {1: 1_000, 3: 1_000_000, 4: 1_000_000, 5: 1_000_000,
                                      6: 1_000_000})
    t = _leveraged_long(s, t, 1, 3)
    t = _drops(s, t, 1, 0, 4)  # four drops, not yet eligible (as fee_escrow_and_keeper_fees)
    p = 500 - 5 * 30
    quote(s, p, 500)
    for k in range(13):
        sealed(s, t + 10 * k, p)
    for w in (4, 5, 6):  # three more 500-lot bids behind the market maker's
        s.place(w, 2, True, p - 10, 500, rests=True)
    liq = s.op("liquidate", trader=1, max_lots=2**62, max_exam=4, partner=0)
    s.diverges(liq, "ok|2,0,2000", "revert|BadWorkBudget",
               "SD-03c: EVM examines all four 500-lot bids and closes 2,000 lots; Solana bounds a "
               "liquidation to three examinations and refuses a request for four")
    s.evm_ret(liq, "2,0,2000")
    return s


SCENARIOS = [
    direct_5x_entry,
    index_rise_close_profit,
    maker_remainder_and_cancel_all,
    wind_down_schedule,
    liquidation_cascade_thin_book,
    halt_payout_chunks_claim_once,
    invalid_outcome_settlement,
    fast_startup,
    fee_escrow_and_keeper_fees,
    raised_work_bounds,
    known_divergence_taker_bounds,
    known_divergence_liquidation_examinations,
]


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
