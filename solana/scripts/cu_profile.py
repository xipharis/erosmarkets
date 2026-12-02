#!/usr/bin/env python3
"""CU optimisation step 0: per-scope compute-unit table for one engine transaction.

Builds the `cu-profile` engine (eros_math::prof probes log `PROF tag enter|exit`, then the remaining CU),
runs the named CU test against it, and turns the probe lines of the named transaction into
inclusive and exclusive CU per tag. Probe overhead is measured from back-to-back markers and
subtracted, so the numbers are what the code itself costs.

    python3 solana/scripts/cu_profile.py <cu test name> "<transaction name>"
    e.g. python3 solana/scripts/cu_profile.py taker_with_max_fills_failing_makers_fits_cu_limit \
         "place_order (leveraged: 4 fills + 1 halving)"
"""
from __future__ import annotations

import os
import re
import subprocess
import sys
import tempfile
from collections import defaultdict
from pathlib import Path

SOL = Path(__file__).resolve().parents[1]
MAGIC = 0x464F5250
LINE = re.compile(r"Program log: 0x([0-9a-f]+), 0x([0-9a-f]+), 0x([0-9a-f]+), 0x([0-9a-f]+), 0x([0-9a-f]+)")


def tag(v: int) -> str:
    return v.to_bytes(8, "little").rstrip(b"\0").decode()


def build() -> None:
    subprocess.run(["cargo-build-sbf", "--tools-version", "v1.57", "--manifest-path",
                    "programs/eros-engine/Cargo.toml", "--features", "cu-profile",
                    "--sbf-out-dir", "target/prof"], cwd=SOL, check=True, capture_output=True)


def run(test: str, tx: str) -> list[str]:
    log = Path(tempfile.gettempdir()) / "eros_cu_profile.log"
    log.unlink(missing_ok=True)
    env = {**os.environ, "EROS_CU_PROFILE": tx, "EROS_ENGINE_SO": str(SOL / "target/prof/eros_engine.so")}
    p = subprocess.run(["cargo", "test", "-p", "eros-engine-tests", "--test", "cu", test, "--",
                        "--exact", "--nocapture"], cwd=SOL, env=env, capture_output=True, text=True)
    if not log.exists():
        sys.stdout.write(p.stdout[-3000:] + p.stderr[-3000:])
        raise SystemExit(f"no log for {tx!r} (the test may assert on CU; profile builds cost more)")
    return log.read_text().splitlines()


def table(lines: list[str]) -> None:
    ev, pending = [], None
    for l in lines:
        m = LINE.search(l)
        if m and int(m.group(1), 16) == MAGIC:
            pending = (tag(int(m.group(2), 16)), int(m.group(3), 16))
            continue
        m = re.search(r"Program consumption: (\d+) units remaining", l)
        if m and pending:
            ev.append((*pending, int(m.group(1))))
            pending = None
    # Overhead of one probe pair, from the remaining-CU delta of consecutive events with no work
    # between them: the smallest delta between any two consecutive events.
    deltas = [ev[i][2] - ev[i + 1][2] for i in range(len(ev) - 1)]
    per_event = min(d for d in deltas if d > 0) if deltas else 0
    incl, excl, calls = defaultdict(int), defaultdict(int), defaultdict(int)
    stack: list[list] = []  # [tag, remaining at enter, child inclusive, child events]
    for t, enter, rem in ev:
        if enter:
            stack.append([t, rem, 0, 0])
            continue
        t0, r0, child, child_ev = stack.pop()
        assert t0 == t, (t0, t)
        # Inclusive work = elapsed minus every probe event inside (children's 2 each, plus this
        # span's own exit event, which happens before the exit read... one event).
        own_ev = 1 + child_ev
        total = r0 - rem - own_ev * per_event
        calls[t] += 1
        if not any(s[0] == t for s in stack):  # count recursion once
            incl[t] += total
        excl[t] += total - child
        if stack:
            stack[-1][2] += total
            stack[-1][3] += child_ev + 2
    print(f"probe overhead per event ≈ {per_event} CU, {len(ev)} events")
    print(f"{'tag':10} {'calls':>6} {'inclusive':>10} {'exclusive':>10} {'excl/call':>10}")
    for t in sorted(incl, key=lambda k: -excl[k]):
        print(f"{t:10} {calls[t]:6} {incl[t]:10} {excl[t]:10} {excl[t] // calls[t]:10}")


if __name__ == "__main__":
    if len(sys.argv) != 3:
        raise SystemExit(__doc__)
    if "--no-build" not in os.environ.get("EROS_CU_PROFILE_FLAGS", ""):
        build()
    table(run(sys.argv[1], sys.argv[2]))
