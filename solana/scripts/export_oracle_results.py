#!/usr/bin/env python3
"""Export the oracle results of a recorded local full-stack run (CP13) for the app's Resolution page.

Reads only the run's own records: artifacts/port/CP13/run<N>-result.json (outcomes, claims, the dispute) and
run<N>-stack.log (the keeper's oracle transactions, the AI panel's answers, the committee's signatures). Nothing is
typed in by hand. The run was on a private local validator, not devnet; the page says so.

    python3 solana/scripts/export_oracle_results.py           # write frontend/src/config/oracle-results.json
    python3 solana/scripts/export_oracle_results.py --check   # exit 1 if the file would change
"""
from __future__ import annotations

import json
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
RUN = 38
RUN_DATE = "2026-12-05"
RESULT = ROOT / f"artifacts/port/CP13/run{RUN}-result.json"
LOG = ROOT / f"artifacts/port/CP13/run{RUN}-stack.log"
SCENARIOS = ROOT / "solana/scripts/local_stack_scenarios.json"
OUT = ROOT / "frontend/src/config/oracle-results.json"

# The resolved scenarios, in display order, with what each one demonstrates.
SHOWN = {
    "perp_yes": ("Layer 1 · Chainlink CRE", "The CRE workflow read the market's feed after the scheduled time and proposed YES; "
                 "the bonded proposal passed its dispute window and the market finalized."),
    "perp_no": ("Layer 1 · Chainlink CRE", "The same path with the feed reporting the other side: the CRE workflow proposed NO."),
    "disputed_resolution": ("Layer 1 · disputed", "A YES proposal was disputed with a bond. The arbiter ruled the proposal "
                            "truthful, so YES stood and the disputer's bond was lost."),
    "perp_invalid": ("Layer 2 · AI panel + committee", "No feed: three models from three providers answered, the result went to "
                     "committee review, and two of three committee members signed the proposal (INVALID)."),
    "native_market": ("Layer 1 · native market", "An Eros-native market: YES/NO tokens traded on OpenBook, the CRE workflow "
                      "proposed YES, and the YES tokens were redeemed for collateral."),
}
# Illustrative questions (owner, 2026-12-08), shown labelled with the question each market was tested with. Each true
# answer matches the recorded outcome: TheSportsDB events 2475566 (Seahawks 36-10 Cowboys) and 2475565 (Steelers 13-10
# Texans), checked 2026-12-08; the Lunar Cup exhibition final does not exist (INVALID).
ILLUSTRATIVE = {
    "perp_yes": "Did the Seattle Seahawks beat the Dallas Cowboys on 7 December 2026?",
    "perp_no": "Did the Houston Texans beat the Pittsburgh Steelers on 6 December 2026?",
    "disputed_resolution": "Did the Pittsburgh Steelers beat the Houston Texans on 6 December 2026?",
    "perp_invalid": "Will the referee of the 2026 Lunar Cup exhibition final declare a winner?",
    "native_market": "Did the Seattle Seahawks score more than 30 points against the Dallas Cowboys on 7 December 2026?",
}
# The Layer 1 test markets read this placeholder record (its userId is 1) and compare userId with the market's target.
FEED_RECORD = "jsonplaceholder.typicode.com/todos/1"


def question(row: dict) -> str:
    """A placeholder question stating exactly what the oracle checked; Layer 2 keeps the question it was listed with."""
    if row.get("feed"):
        return f"Does test record #1 belong to user {row['feed']['target']}?"
    return row["panel"]["question"]


# Keeper actions shown as oracle steps (market-ops journal actions), in lifecycle order.
STEPS = [("halt", "Trading halted at the scheduled time"), ("request", "Resolution requested (CRE workflow triggered)"),
         ("assert", "Proposal asserted on the dispute venue"), ("finalize", "Market finalized"),
         ("payout-chunk", "Payouts prepared"), ("finish-preparation", "Settlement complete, claims open")]


def keeper_steps(log: list[str], market_byte: str) -> dict[str, str]:
    """The first finalized signature of each keeper action on one market (its id is that byte repeated)."""
    first: dict[str, str] = {}
    role = f'"role":"{market_byte * 32}:keeper"'
    for line in log:
        if not line.startswith("[market-ops] ") or role not in line:
            continue
        j = json.loads(line.split("] ", 1)[1])
        if j.get("signature") and j["action"] not in first:
            first[j["action"]] = j["signature"]
    return first


def cp13(log: list[str], name: str, pattern: str) -> list[re.Match]:
    return [m for line in log if (m := re.match(rf"\[cp13\] {name}: {pattern}", line))]


def export() -> str:
    result = json.loads(RESULT.read_text())
    assert result["passed"] is True, "only a passing run is shown"
    log = LOG.read_text().splitlines()
    table = json.loads(SCENARIOS.read_text())["scenarios"]
    out = []
    for name, (layer, summary) in SHOWN.items():
        r = result["scenarios"][name]
        ks = keeper_steps(log, f"{table[name]['id']:02x}")
        steps = [{"label": label, "signature": ks[action]} for action, label in STEPS if action in ks]
        if not table[name].get("feed"):  # no feed: the halt opens Layer 2 and nothing is requested from CRE
            steps = [s for s in steps if not s["label"].startswith("Resolution requested")]
        entry = {"scenario": name, "illustrative": ILLUSTRATIVE[name], "question": question(table[name]), "layer": layer, "summary": summary, "outcome": r["outcome"], "market": r["market"],
                 "steps": steps, "claims": [{"paidAtoms": c["paidAtoms"], "signature": c["signature"]} for c in r["claims"]]}
        if (panel := cp13(log, name, r"panel (\[.*\]), calibrated")):
            entry["panel"] = [{"model": m, "answer": a, "confidence": c} for m, a, c in json.loads(panel[0].group(1))]
            signed = cp13(log, name, r'committee \{ "signer": "(\w+)", "signatures": (\d+) \}')
            submit = cp13(log, name, r'committee submit \{ "signature": "(\w+)"')
            entry["committee"] = {"signers": [m.group(1) for m in signed], "threshold": "2 of 3",
                                  "submitted": submit[0].group(1)}
        if (d := r.get("dispute")):
            entry["dispute"] = {"bondAtoms": d["bond"], "truthful": d["truthful"], "disputeSignature": d["disputeSig"],
                                "arbiterSignature": d["arbiterSig"]}
        out.append(entry)
    return json.dumps({"source": {"run": RUN, "date": RUN_DATE, "network": "private local Solana validator (full-stack run)",
                                  "feed": FEED_RECORD},
                       "results": out}, indent=2) + "\n"


if __name__ == "__main__":
    text = export()
    if "--check" in sys.argv:
        current = OUT.read_text() if OUT.exists() else ""
        print("oracle results current" if current == text else "oracle results out of date")
        sys.exit(0 if current == text else 1)
    OUT.write_text(text)
    print(f"wrote {OUT.relative_to(ROOT)}")
