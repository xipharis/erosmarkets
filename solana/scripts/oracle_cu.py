#!/usr/bin/env python3
"""Measure the CP07 workflow suite, require instruction coverage and 10% CU headroom."""
import json
import os
from pathlib import Path
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[1]
units = {}
max_transaction = 0
env = dict(os.environ, EROS_ORACLE_CU_CHECK="1")
for command in (
    ["cargo", "test", "-p", "eros-oracle-tests", "--", "--nocapture"],
    ["cargo", "test", "-p", "eros-oracle-tests", "--features", "testnet", "--test", "faucet_journey", "--", "--nocapture"],
):
    with subprocess.Popen(command, cwd=ROOT, env=env, text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT) as run:
        for line in run.stdout:
            print(line, end="", flush=True)
            if line.startswith("EROS_ORACLE_CU "):
                _, name, measured = line.split()
                units[name] = max(units.get(name, 0), int(measured))
            elif line.startswith("EROS_ORACLE_TX_CU "):
                max_transaction = max(max_transaction, int(line.split()[1]))
        if run.wait():
            sys.exit(run.returncode)
expected = {"eros_oracle::faucet"}
for program in ("eros_oracle", "eros_venue"):
    idl = json.loads((ROOT / "idl" / f"{program}.json").read_text())
    expected.update(f"{program}::{i['name']}" for i in idl["instructions"])
missing, extra = expected - units.keys(), units.keys() - expected
if missing or extra:
    sys.exit(f"oracle CU coverage mismatch: missing={sorted(missing)}, extra={sorted(extra)}")
if max_transaction > 1_260_000 or max(units.values()) > 1_260_000:
    sys.exit("oracle CU headroom is below 10%")
snapshot = ROOT / "snapshots/oracle-cu.json"
data = {"limit": 1_400_000, "minimum_headroom_pct": 10, "tolerance_pct": 5,
        "max_transaction": max_transaction, "units": dict(sorted(units.items()))}
if "EROS_CU_WRITE" in os.environ:
    snapshot.write_text(json.dumps(data, indent=2) + "\n")
else:
    pinned = json.loads(snapshot.read_text())
    if set(pinned["units"]) != set(units):
        sys.exit("oracle CU snapshot instruction coverage is stale")
    if max_transaction > pinned["max_transaction"] * 105 // 100:
        sys.exit("oracle transaction CU exceeds its snapshot + 5%")
    for name, value in units.items():
        if value > pinned["units"][name] * 105 // 100:
            sys.exit(f"{name} CU exceeds its snapshot + 5%")
for name, value in sorted(units.items()):
    print(f"| {name} | {value} |")
print(f"oracle-cu: {len(units)} instructions covered; largest transaction {max_transaction} CU; >=10% headroom")
