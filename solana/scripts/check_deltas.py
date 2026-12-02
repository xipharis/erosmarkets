#!/usr/bin/env python3
"""Spec-delta cross-reference check (CP01).

- Every `### SD-xx` in docs_port/SPEC_DELTAS.md has Tests, Approval and Status lines, and names at
  least one test with its owning checkpoint, as `test_name` (CPnn).
- Every SD-xx cited in docs_port/MAPPING.md, CAPACITY.md or the checkpoint files exists.
- Reports which named tests exist in repository sources (a Rust `#[test] fn name(`, a Python
  `def test_name(`, a TS `test("name"` / `it("name"`); a helper a test calls does not count.
- Missing tests fail once their owning checkpoint is done; future checkpoints remain pending.

    python3 solana/scripts/check_deltas.py            # enforce completed checkpoints
    python3 solana/scripts/check_deltas.py --strict   # CP15: also exit 1 if any named test is missing
"""
from __future__ import annotations

import re
import sys
import os
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
DELTAS = ROOT / "docs_port" / "SPEC_DELTAS.md"
STATUS = ROOT / "docs_port" / "STATUS.md"
CITING = [ROOT / "docs_port" / "MAPPING.md", ROOT / "docs_port" / "CAPACITY.md", *sorted((ROOT / "docs_port").glob("CP*.md"))]
SEARCH_ROOT = ROOT
SOURCE_SUFFIXES = {".rs", ".py", ".ts", ".mjs", ".js"}

HEADING = re.compile(r"^### (SD-\d{2}[a-z]?) · (.+)$")
TEST_REF = re.compile(r"`([a-z][a-z0-9_]+)` \((CP\d{2})(?:[,:][^)]*)?\)")
CITE = re.compile(r"\bSD-\d{2}[a-z]?\b")


def parse_deltas(text: str) -> dict[str, dict]:
    deltas: dict[str, dict] = {}
    current = None
    for line in text.splitlines():
        if m := HEADING.match(line):
            current = m.group(1)
            deltas[current] = {"title": m.group(2), "tests": [], "approval": None, "status": None}
        elif current:
            if line.startswith("- **Tests:**"):
                deltas[current]["tests"] = TEST_REF.findall(line)
            elif line.startswith("- **Approval:**"):
                deltas[current]["approval"] = line
                if s := re.search(r"\*\*Status:\*\* ([a-z-]+)", line):
                    deltas[current]["status"] = s.group(1)
    return deltas


def existing_test_names() -> set[str]:
    names: set[str] = set()
    pattern = re.compile(
        r"(?:#\[test\]\s*(?:#\[[^\]]*\]\s*)*fn\s+|\bdef\s+(?=test_)|\b(?:test|it)\(\s*[\"'])([a-z][a-z0-9_]+)")
    excluded = {".git", "node_modules", "target", "dist", "artifacts", ".next", "out", "cache", "tmp", ".venv", "vendor", "lib"}
    for directory, directories, files in os.walk(SEARCH_ROOT):
        directories[:] = [name for name in directories if name not in excluded]
        for name in files:
            path = Path(directory) / name
            if path.suffix in SOURCE_SUFFIXES:
                names.update(pattern.findall(path.read_text(errors="ignore")))
    return names


def main(argv: list[str]) -> int:
    strict = "--strict" in argv
    text = DELTAS.read_text()
    deltas = parse_deltas(text)
    errors: list[str] = []
    headings = [m.group(1) for line in text.splitlines() if (m := HEADING.match(line))]
    if headings != sorted(set(headings)):
        errors.append("SD headings must be unique and in numeric/suffix order")
    for sd, d in deltas.items():
        if not d["tests"]:
            errors.append(f"{sd}: no tests named as `test_name` (CPnn)")
        if d["approval"] is None or d["status"] not in {"proposed", "needs-approval", "approved", "rejected"}:
            errors.append(f"{sd}: missing or invalid Approval/Status line")
    for path in CITING:
        if path.exists():
            for sd in sorted(set(CITE.findall(path.read_text()))):
                base = re.sub(r"[a-z]$", "", sd)
                if sd not in deltas and base not in deltas:
                    errors.append(f"{path.relative_to(ROOT)} cites {sd}, which is not defined in SPEC_DELTAS.md")

    have = existing_test_names()
    missing = [(sd, t, cp) for sd, d in deltas.items() for t, cp in d["tests"] if t not in have]
    table = STATUS.read_text().split("## Checkpoints", 1)[1].split("\n## ", 1)[0]
    done = set(re.findall(r"^\| (CP\d{2}) \|[^\n]*?\| done \|", table, re.MULTILINE))
    errors.extend(f"{sd}: missing {t} (owner {cp} is done)" for sd, t, cp in missing if cp in done)
    total = sum(len(d["tests"]) for d in deltas.values())
    print(f"check_deltas: {len(deltas)} deltas, {total} named tests, {total - len(missing)} exist, {len(missing)} pending")
    for sd, t, cp in missing:
        print(f"  pending  {sd}  {t}  (owner {cp})")
    approvals = [sd for sd, d in deltas.items() if d["status"] == "needs-approval"
                 or re.search(r"Approval:\s*needed\b", (d["approval"] or "").replace("*", ""), re.I)]
    if approvals:
        print(f"  awaiting owner approval: {', '.join(approvals)}")
    for e in errors:
        print(f"  ERROR {e}")
    if errors or (strict and missing):
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
