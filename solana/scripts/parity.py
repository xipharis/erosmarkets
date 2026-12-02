#!/usr/bin/env python3
"""CP06 EVM <-> Solana parity: every scenario in solana/tests/scenarios/ runs on the unchanged
Solidity `BookRiskEngine` (a generated forge test, `contracts/test/port/ParitySample.t.sol`, on the
CP04 harness) and on the eros-engine program (LiteSVM, `tests/engine-tests/tests/parity.rs`).
Both print canonical lines (`R|<step>|ok|<ret>` / `R|<step>|revert|<Error>`, then the `S|` final
state); any difference fails. Lines go to solana/target/parity/<name>.{evm,solana}.txt.

Chain-specific fields: none are compared. Order ids (gen << 24 | slot) and trader ids are
identical by construction; slots are the scenario's block numbers on both chains (SD-01).

    python3 solana/scripts/parity.py          # run both sides and diff (bash solana/scripts/parity.sh)
"""
from __future__ import annotations

import difflib
import json
import os
import re
import subprocess
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import sample_solidity_engine as h  # noqa: E402  (the CP04 harness: header, decoder, op codes)

ROOT = h.ROOT
SCEN = ROOT / "solana" / "tests" / "scenarios"
HARNESS = ROOT / "contracts" / "test" / "port" / "ParitySample.t.sol"
OUT = ROOT / "solana" / "target" / "parity"

OPS = {
    "warp": lambda s: [h.WARP, h.T0 + s["t"], s["slot"]],
    "feed": lambda s: [h.FEED, s["price"], s.get("thin", 0)],
    "sample": lambda s: [h.SAMPLE],
    "place": lambda s: [h.PLACE, s["who"], s["kind"], s["buy"], s["reduce"], s["tick"], s["size"],
                        s["max_fills"], s["expiry"]],
    "cancel": lambda s: [h.CANCEL, s["who"], s["order"]],
    "cancel_all": lambda s: [h.CANCEL_ALL, s["who"]],
    "deposit": lambda s: [h.DEPOSIT, s["who"], s["atoms"]],
    "allocate": lambda s: [h.ALLOCATE, s["who"], s["atoms"], s["reserve"]],
    "release": lambda s: [h.RELEASE, s["who"], s["atoms"]],
    "begin_roll": lambda s: [h.BEGIN_ROLL],
    "roll_page": lambda s: [h.ROLL_PAGE, s["max"]],
    "finish_roll": lambda s: [h.FINISH_ROLL],
    "activate_pricing": lambda s: [h.ACTIVATE_PRICING],
    "stage_profile": lambda s: [h.STAGE_PROFILE],
    "liquidate": lambda s: [h.LIQUIDATE, s["trader"], s["max_lots"], s["max_exam"], s.get("partner", 0)],
    "floor_sweep": lambda s: [h.FLOOR_SWEEP, s["max"]],
    "request_reduce_only": lambda s: [h.MONITOR, 0],
    "clear_reduce_only": lambda s: [h.MONITOR, 1],
    "oracle_halt": lambda s: [h.ORACLE_HALT],
    "sched_halt": lambda s: [h.SCHED_HALT],
    "settle": lambda s: [h.SETTLE, s["y"]],
    "settle_invalid": lambda s: [h.SETTLE_INVALID],
    "capture_invalid": lambda s: [h.CAPTURE_INVALID],
    "snap": lambda s: [h.SNAP, s["max"]],
    "pay": lambda s: [h.PAY, s["max"]],
    "finish_prep": lambda s: [h.FINISH_PREP],
    "claim": lambda s: [h.CLAIM, s["who"]],
    "notice": lambda s: [h.NOTICE, s["who"]],
    "redeem": lambda s: [h.REDEEM, s["who"]],
    "withdraw_treasury": lambda s: [h.WITHDRAW_TREASURY],
    "withdraw_keeper": lambda s: [h.WITHDRAW_KEEPER],
    "activate_market": lambda s: [h.ACTIVATE_MARKET],
    "withdraw": lambda s: [WITHDRAW, s["who"], s["atoms"]],
}
# Steps the CP04 harness has no code for, added to the generated parity harness only.
WITHDRAW = 31


def scenarios() -> list[dict]:
    return [json.loads(p.read_text()) for p in sorted(SCEN.glob("*.json"))]


def rows(sc: dict) -> list[list[int]]:
    out = []
    for s in sc["steps"]:
        r = OPS[s["op"]](s)
        out.append(r + [0] * (9 - len(r)))
    return out


def harness(scs: list[dict]) -> str:
    consts = {k: v for k, v in vars(h).items() if re.fullmatch(r"[A-Z_][A-Z_0-9]*", k) and isinstance(v, int)}
    body = h.HEADER % consts
    body = body.replace('import {RiskFixture} from "../math/B/B011.t.sol";',
                        'import {RiskFixture} from "../math/B/B011.t.sol";' + h.ALIASES)
    body = (body.replace("RiskLiquidationResult", "RiskLiquidation.LiquidationResult")
                .replace("FloorStatusT", "FloorLifecycle.FloorStatus")
                .replace("InvalidReadinessT", "LifecycleMath.InvalidReadiness")
                .replace("JobProgressT", "IAccountingPort.JobProgress")
                .replace("EngineSampleBase", "ParityBase")
                .replace("CP04g differential sample", "CP06 parity scenarios")
                .replace("sample_solidity_engine.py", "parity.py")
                .replace("function _setUp() internal {", "function _setUp(uint64 horizon) internal {")
                .replace("L.scheduledT = T;", "L.scheduledT = T0 + horizon;")
                .replace("        _drain();\n    }\n\n    function _final()",
                         "        else if (k == 31) {\n"
                         "            vm.prank(_who(r[1]));\n"
                         "            try vault.withdraw(r[2]) { _ok(i, \"0\"); } catch (bytes memory err) { _rev(i, err); }\n"
                         "        }\n"
                         "        _drain();\n    }\n\n    function _final()"))
    assert "k == 31" in body, "withdraw step not inserted"
    parts = [body]
    for n, sc in enumerate(scs):
        rs = rows(sc)
        L = [f"/// {sc['name']}", f"contract Parity{n}Test is ParityBase {{",
             "    function test_parity() public {",
             '        if (!vm.envOr("EROS_PARITY", false)) {',
             "            vm.skip(true);",
             "            return;",
             "        }",
             f"        _setUp({sc['listing']['scheduled_t_secs']});",
             f"        uint256[9][] memory a = new uint256[9][]({len(rs)});"]
        for i, r in enumerate(rs):
            L.append(f"        a[{i}] = [uint256({r[0]})," + ",".join(str(x) for x in r[1:]) + "];")
        L += ["        for (uint256 i; i < a.length; ++i) _step(i, a[i]);",
              "        _final();", "    }", "}", ""]
        parts.append("\n".join(L))
    return "\n".join(parts)


def run_evm(scs: list[dict]) -> dict[str, list[str]]:
    HARNESS.write_text(harness(scs))
    proc = subprocess.run(["forge", "test", "--match-path", "test/port/ParitySample.t.sol", "-vv"],
                          cwd=ROOT / "contracts", capture_output=True, text=True,
                          env={**os.environ, "FOUNDRY_PROFILE": "ci", "EROS_PARITY": "true",
                               "FOUNDRY_GAS_LIMIT": "18446744073709551615"})
    if proc.returncode != 0:
        sys.stdout.write(proc.stdout[-6000:] + proc.stderr[-3000:])
        raise SystemExit("forge parity harness failed")
    events, errors = h.abi_tables()
    raw: dict[int, list[str]] = {}
    cur = None
    for line in proc.stdout.splitlines():
        m = re.search(r"Ran \d+ tests? for .*Parity(\d+)Test", line)
        if m:
            cur = int(m.group(1))
            raw[cur] = []
            continue
        m = re.match(r"\s*([GRXS]\|.*)$", line)
        if m and cur is not None:
            raw[cur].append(m.group(1))
    out = {}
    for n, sc in enumerate(scs):
        lines = h.decode(raw[n], events, errors, "0x0")
        out[sc["name"]] = [l for l in h.normalize(lines) if l[:2] in ("R|", "S|")]
    return out


def run_solana() -> None:
    env = {**os.environ, "CARGO_PROFILE_DEV_DEBUG": "0"}
    proc = subprocess.run(["cargo", "test", "-p", "eros-engine-tests", "--test", "parity"],
                          cwd=ROOT / "solana", capture_output=True, text=True, env=env)
    if proc.returncode != 0:
        sys.stdout.write(proc.stdout[-6000:] + proc.stderr[-3000:])
        raise SystemExit("Solana parity driver failed")


def main() -> int:
    scs = scenarios()
    OUT.mkdir(parents=True, exist_ok=True)
    evm = run_evm(scs)
    for sc in scs:
        (OUT / f"{sc['name']}.evm.txt").write_text("\n".join(evm[sc["name"]]) + "\n")
    run_solana()
    bad = 0
    for sc in scs:
        name = sc["name"]
        sol = (OUT / f"{name}.solana.txt").read_text().splitlines()
        if sol == evm[name]:
            print(f"{name}: identical ({len(sol)} lines)")
            continue
        bad += 1
        print(f"{name}: DIFFERENT")
        for d in list(difflib.unified_diff(evm[name], sol, "evm", "solana", lineterm="", n=1))[:40]:
            print("   " + d)
    print(f"parity: {len(scs) - bad}/{len(scs)} scenarios identical")
    return 1 if bad else 0


if __name__ == "__main__":
    raise SystemExit(main())
