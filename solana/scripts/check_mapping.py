#!/usr/bin/env python3
"""CP01 guard: every external EVM function, event, error and constructor is mapped, and
docs_port/MAPPING.md is exactly what gen_mapping.py produces from the current ABIs and rules.

Run from anywhere, after `forge build` in contracts/ and oracle/:
    python3 solana/scripts/check_mapping.py
Exit 0 = complete and current; 1 = something is missing, unmapped or stale (each reason printed).
"""
from __future__ import annotations

import re
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import gen_mapping as g  # noqa: E402

ITEM_ID = re.compile(r"^\| `(fn|event|error|ctor) ([A-Za-z0-9_]+)\.([A-Za-z0-9_]+)`")


def main() -> int:
    problems: list[str] = []
    contracts = g.load_abis()

    # 1. Every ABI item has a rule (classify raises for an unmapped state-changing function or an
    #    argument-taking view without a rule).
    expected: set[tuple[str, str, str]] = set()
    for name, c in contracts.items():
        for kind, item_name, item in g.items_of(c):
            expected.add((kind, name, item_name))
            try:
                g.classify(name, c["project"], kind, item_name, item)
            except KeyError as err:
                problems.append(f"unmapped: {err.args[0]}")

    # 2. MAPPING.md lists every item, and nothing that no longer exists.
    if not g.TARGET.exists():
        problems.append(f"missing {g.TARGET.relative_to(g.ROOT)}; run gen_mapping.py")
        documented: set[tuple[str, str, str]] = set()
    else:
        documented = {m.groups() for line in g.TARGET.read_text().splitlines() if (m := ITEM_ID.match(line))}
    for kind, name, item_name in sorted(expected - documented):
        problems.append(f"not in MAPPING.md: {kind} {name}.{item_name}")
    for kind, name, item_name in sorted(documented - expected):
        problems.append(f"in MAPPING.md but not in any ABI (removed?): {kind} {name}.{item_name}")

    # 3. The committed file is current (rules or overview changed without regenerating).
    if not any(p.startswith("unmapped") for p in problems) and g.TARGET.exists():
        if g.render() != g.TARGET.read_text():
            problems.append("MAPPING.md is stale: run `python3 solana/scripts/gen_mapping.py` and commit")

    if problems:
        print(f"check_mapping: {len(problems)} problem(s)")
        for p in problems:
            print(f"  - {p}")
        return 1
    print(f"check_mapping: OK ({len(expected)} EVM items across {len(contracts)} contracts mapped and current)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
