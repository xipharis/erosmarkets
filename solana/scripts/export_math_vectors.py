#!/usr/bin/env python3
"""Export JSON test vectors for the Rust math kernel (CP02) from the independent Python reference.

Every expected value comes from `reference/` (exact `fractions.Fraction` / Python big integers).
Nothing here runs Rust or Solidity. The reference modules are imported and called unchanged;
their own exporters and outputs are not modified.

    python3 solana/scripts/export_math_vectors.py          # write vectors + MANIFEST.sha256
    python3 solana/scripts/export_math_vectors.py --check  # exit 1 if the committed files differ

Determinism: fixed seeds. The B-lane vectors replay `reference/b/export_vectors.py`'s generators
in the same order with the same seed, so they are the exact inputs the Solidity differential test
(`contracts/test/math/B/RiskDifferential.t.sol`) uses.
"""
from __future__ import annotations

import hashlib
import json
import random
import sys
from fractions import Fraction as F
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT))

from reference.a.ledger import Account, equity, fill  # noqa: E402
from reference.a.coverage import deficits, slacks  # noqa: E402
from reference.common.units import Q, REFERENCE_SEED  # noqa: E402
from reference.b import export_vectors as bx  # noqa: E402

OUT = ROOT / "solana" / "crates" / "eros-math" / "tests" / "vectors"
U256_MAX = (1 << 256) - 1
I256_MIN = -(1 << 255)
I256_MAX = (1 << 255) - 1
NUM_SEED = 0x45524F53_0002  # "EROS" + CP02


def s(v) -> str:
    """Integers as decimal strings (JSON numbers can't hold 256-bit values safely)."""
    return str(int(v))


# --------------------------------------------------------------------------- num (QMath + Solady)

def _rand_u256(rng: random.Random) -> int:
    kind = rng.random()
    if kind < 0.15:
        return rng.choice([0, 1, 2, 3, Q, 10**15, U256_MAX, U256_MAX - 1, 1 << 255, (1 << 128) - 1, 1 << 128])
    bits = rng.choice([8, 32, 64, 96, 128, 160, 192, 224, 255, 256])
    return rng.getrandbits(bits)


def num_vectors() -> dict:
    rng = random.Random(NUM_SEED)
    mul_div, mul_mod, sqrt, div = [], [], [], []
    for _ in range(600):
        x, y, d = _rand_u256(rng), _rand_u256(rng), _rand_u256(rng)
        if rng.random() < 0.3:  # force products above 2^256 with a large divisor so results fit
            x, y = rng.getrandbits(200) | (1 << 199), rng.getrandbits(200) | (1 << 199)
            d = rng.getrandbits(256) | (1 << 255)
        if d == 0:
            down = up = "div0"
        else:
            qd, r = divmod(x * y, d)
            down = s(qd) if qd <= U256_MAX else "overflow"
            qu = qd + (1 if r else 0)
            up = s(qu) if qu <= U256_MAX else "overflow"
        mul_div.append([s(x), s(y), s(d), down, up])
        m = _rand_u256(rng)
        mul_mod.append([s(x), s(y), s(m), "div0" if m == 0 else s((x * y) % m)])
    for _ in range(400):
        x = _rand_u256(rng)
        r = _isqrt(x)
        up = r if r * r == x else r + 1
        sqrt.append([s(x), s(r), s(up)])
    for _ in range(400):
        a = rng.choice([rng.randint(I256_MIN, I256_MAX), rng.randint(-10**40, 10**40), rng.randint(-50, 50), I256_MIN])
        b = rng.choice([rng.randint(I256_MIN, I256_MAX), rng.randint(-10**20, 10**20), rng.randint(-7, 7), -1])
        if b == 0:
            div.append([s(a), s(b), "div0", "div0"])
            continue
        fl = a // b  # Python floors
        ce = -((-a) // b)
        div.append([s(a), s(b), s(fl) if I256_MIN <= fl <= I256_MAX else "overflow",
                    s(ce) if I256_MIN <= ce <= I256_MAX else "overflow"])
    return {"seed": hex(NUM_SEED), "mul_div": mul_div, "mul_mod": mul_mod, "sqrt": sqrt, "signed_div": div}


def _isqrt(n: int) -> int:
    import math
    return math.isqrt(n)


# --------------------------------------------------------------------------- A lane

def a_vectors() -> dict:
    """Existing A fixture (ledger equity, premium cumulative) plus the A040 integrated trace."""
    existing = json.loads((ROOT / "reference" / "fixtures" / "a" / "vectors.json").read_text())
    rng = random.Random(REFERENCE_SEED)
    a, b = Account(0, 120_000_000 * Q), Account(0, 100_000_000 * Q)
    reserve = Account(0, 100_000_000_000 * Q)
    fees, rows = 0, []
    for i in range(2000):  # same walk as reference/a/integrated_traces.py
        buy_a = i % 2 == 0
        lots, tick = rng.randint(1, 1000), rng.randint(1, 999)
        bf, sf = 3, 7
        if buy_a:
            a, b, f = fill(a, b, lots, tick, bf, sf)
        else:
            b, a, f = fill(b, a, lots, tick, bf, sf)
        fees += f
        d0a, d1a = deficits(a)
        d0b, d1b = deficits(b)
        s0, s1 = slacks(reserve, d0a + d0b, d1a + d1b)
        if i < 256:
            rows.append([int(buy_a), lots, tick, bf, sf, s(a.cash_q), s(b.cash_q), a.lots, b.lots,
                         s(d0a), s(d1a), s(d0b), s(d1b), s(s0), s(s1)])
    return {"seed": existing["seed"], "ledger": existing["ledger"], "premium": existing["premium"],
            "trace": rows,
            "trace_columns": ["buy_a", "lots", "tick", "buyer_fee", "seller_fee", "a_cash_q", "b_cash_q",
                              "a_lots", "b_lots", "a_d0", "a_d1", "b_d0", "b_d1", "reserve_s0", "reserve_s1"]}


# --------------------------------------------------------------------------- B lane

def b_vectors() -> dict:
    rng = random.Random(bx.SEED)  # same order as bx.main()
    margin = [[n, il, s(q), sec, s(mm), s(im), full] for n, il, q, sec, mm, im, full in bx.margin_vectors(rng)]
    tail = [[s(a0), s(a1), il, full, s(k)] for a0, a1, il, full, k in bx.tail_vectors(rng)]
    twap = [[[[smp.t, s(smp.price_wad), smp.valid] for smp in samples], end, win, avail, s(tw), cov]
            for samples, end, win, avail, tw, cov in bx.twap_vectors(rng)]
    estimate = [[s(im), s(eq), n, lots, full] for im, eq, n, lots, full in bx.estimate_vectors(rng)]
    bankruptcy = [[x, n, s(cash), s(q), s(fee), s(th), t, ok] for x, n, cash, q, fee, th, t, ok in bx.bankruptcy_vectors(rng)]
    stage = [[now, T, halt, mon, st, fb, ff] for now, T, halt, mon, st, fb, ff in bx.stage_vectors(rng)]
    books, adm = bx.admission_vectors()
    return {
        "seed": bx.SEED,
        "profile": {"h0Secs": 300, "absorptionClaimsPerMin": 1000, "queueSecs": 0, "hazard0WadPerDay": s(10**14),
                    "hazard1WadPerDay": s(10**14), "epsilonWad": s(10**16), "gammaWad": s(15 * 10**17),
                    "sWad": s(5 * 10**15), "lambdaWadPerClaim": s(10**12), "template": "SCHEDULED",
                    "envelope": {"hSecs": [10**12], "sigmaWad": ["0"], "validFrom": 0, "validUntil": (1 << 64) - 1},
                    "note": "contracts/test/math/B/B011.t.sol RiskFixture.profile(cap, true)"},
        "tolerance": "T-1: result >= reference upper bracket and result - ref <= max(ref / 1e12, 1000)",
        "margin": margin, "tail": tail, "twap": twap, "estimate": estimate,
        "bankruptcy": bankruptcy, "stage": stage,
        "admission_books": [[[isb, lots, tick] for isb, lots, tick in bk] for bk in books],
        "admission": [[bi, x, s(cash), ok, safe] for bi, x, cash, ok, safe in adm],
    }


# --------------------------------------------------------------------------- directed rounding oracle

def rounding_vectors() -> dict:
    """Exact rational values (as numerator/denominator strings) for every rounded kernel quantity.
    Rust must land on the conservative side and within one unit (spec: requirements, hazards, k,
    adverse probabilities round UP; eps' rounds DOWN)."""
    rng = random.Random(NUM_SEED + 1)
    W = 10**18
    hazard, horizon, eps, sigma = [], [], [], []
    for _ in range(300):
        hz = rng.choice([0, 1, 10**12, 10**14, 3 * 10**16, 10**18, rng.randrange(0, W + 1)])
        h_wad = rng.choice([1, W, 300 * W, rng.randrange(1, 10**26)])
        ex = F(hz * h_wad, 86400 * W)
        hazard.append([s(hz), s(h_wad), s(ex.numerator), s(ex.denominator)])
    for _ in range(300):
        lots = rng.choice([0, 1, 999, 10**6, rng.randrange(0, 2**40 + 1)])
        h0, queue, v = rng.randrange(0, 4000), rng.randrange(0, 600), rng.choice([1, 7, 1000, rng.randrange(1, 10**6)])
        ex = F((h0 + queue) * W) + F(lots * 60 * W, 1000 * v)
        horizon.append([lots, h0, v, queue, s(ex.numerator), s(ex.denominator)])
    for _ in range(300):
        e = rng.randrange(1, W)
        a = rng.randrange(0, e)  # a_adv < eps so eps' is defined
        e_prime = F((e - a) * W, W - a)
        k_sq = (F(W) - e_prime) * W * W / e_prime if e_prime else None  # (1 - e')/e' in wad^2
        eps.append([s(e), s(a), s(e_prime.numerator), s(e_prime.denominator),
                    s(k_sq.numerator) if k_sq else "0", s(k_sq.denominator) if k_sq else "1"])
    for _ in range(300):
        q = rng.randrange(1, W)
        h_wad = rng.choice([W, 300 * W, rng.randrange(1, 10**24)])
        t = rng.choice([0, 1, 3600, 86400 * 29, rng.randrange(0, 10**7)])
        sq = F(q * (W - q) * h_wad, max(t, 1) * W)  # sigma^2 in wad^2
        sigma.append([s(q), s(h_wad), t, s(sq.numerator), s(sq.denominator)])
    return {"seed": hex(NUM_SEED + 1), "hazard_up_wad": hazard, "horizon_wad_up": horizon,
            "eps_prime_and_k": eps, "sigma_theory_up_wad": sigma}


# --------------------------------------------------------------------------- write / check

def render() -> dict[str, str]:
    files = {
        "num.json": num_vectors(),
        "a.json": a_vectors(),
        "b.json": b_vectors(),
        "rounding.json": rounding_vectors(),
        "golden_cases.json": json.loads((ROOT / "reference" / "fixtures" / "golden_cases.json").read_text()),
    }
    out = {name: json.dumps(data, indent=1, sort_keys=False) + "\n" for name, data in files.items()}
    out["MANIFEST.sha256"] = "".join(
        f"{hashlib.sha256(out[n].encode()).hexdigest()}  {n}\n" for n in sorted(out))
    return out


def main(argv: list[str]) -> int:
    rendered = render()
    if "--check" in argv:
        stale = [n for n, t in rendered.items() if not (OUT / n).exists() or (OUT / n).read_text() != t]
        if stale:
            print("stale vectors:", ", ".join(stale))
            return 1
        print("vectors current")
        return 0
    OUT.mkdir(parents=True, exist_ok=True)
    for name, text in rendered.items():
        (OUT / name).write_text(text)
    print(f"wrote {len(rendered)} files to {OUT.relative_to(ROOT)}")
    print(rendered["MANIFEST.sha256"], end="")
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
