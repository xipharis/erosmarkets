#!/usr/bin/env python3
"""CP06 EVM <-> Solana parity: every scenario in solana/tests/scenarios/ runs on the unchanged
Solidity `BookRiskEngine` (a generated forge test, `contracts/test/port/ParitySample.t.sol`, on the
CP04 harness) and on the eros-engine program (LiteSVM, `tests/engine-tests/tests/parity.rs`).
Both print canonical lines (`R|<step>|ok|<ret>` / `R|<step>|revert|<Error>`, then the `S|` final
state); any difference fails. Lines go to solana/target/parity/<name>.{evm,solana}.txt.

Known divergences (audit fix 5): a scenario may list `diverge` steps, where a Solana work bound
(SD-03a/b/c) makes the program refuse what EVM does. Such a scenario must then match exactly as
written: each listed step's line is the written `evm` line on EVM and the written `solana` line on
the program; the program's other lines equal an EVM run with the listed steps replaced by a no-op
(a refused step leaves no trace on Solana); `evm_expect` checkpoints hold on the full EVM run; and
the full EVM run's final state differs from the no-op run (the divergence is real). Anything else,
including the chains converging, fails.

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
    "stage_profile": lambda s: [h.STAGE_PROFILE, s.get("h0_secs", 0)],
    "liquidate": lambda s: [h.LIQUIDATE, s["trader"], s["max_lots"], s["max_exam"], s.get("partner", 0)],
    "floor_sweep": lambda s: [h.FLOOR_SWEEP, s["max"]],
    "request_reduce_only": lambda s: [h.MONITOR, 0],
    "clear_reduce_only": lambda s: [h.MONITOR, 1],
    "raise_hazards": lambda s: [h.MONITOR, 2, s["h0"], s["h1"]],
    "oracle_halt": lambda s: [h.ORACLE_HALT],
    "sched_halt": lambda s: [h.SCHED_HALT],
    "settle": lambda s: [h.SETTLE, s["y"]],
    "settle_invalid": lambda s: [h.SETTLE_INVALID],
    "capture_invalid": lambda s: [h.CAPTURE_INVALID],
    "snap": lambda s: [h.SNAP, s["max"]],
    "pay": lambda s: [h.PAY, s["max"]],
    "finish_prep": lambda s: [h.FINISH_PREP],
    "claim": lambda s: [CLAIM_VAULT, s["who"]],
    "claim_trader": lambda s: [h.CLAIM, s["who"]],
    "batch": lambda s: [BATCH, s["who"]],
    "notice": lambda s: [h.NOTICE, s["who"]],
    "redeem": lambda s: [h.REDEEM, s["who"]],
    "withdraw_treasury": lambda s: [h.WITHDRAW_TREASURY],
    "withdraw_keeper": lambda s: [h.WITHDRAW_KEEPER],
    "activate_market": lambda s: [h.ACTIVATE_MARKET],
    "withdraw": lambda s: [WITHDRAW, s["who"], s["atoms"]],
    "nop": lambda s: [NOP],
}
# Steps the CP04 harness has no code for, added to the generated parity harness only.
WITHDRAW = 31
BATCH = 33
CLAIM_VAULT = 34
NOP = 32  # the no-op a known-divergence step becomes in the EVM comparison run


def scenarios() -> list[dict]:
    return [json.loads(p.read_text()) for p in sorted(SCEN.glob("*.json"))]


def rows(sc: dict) -> list[list[int]]:
    out = []
    for i, s in enumerate(sc["steps"]):
        r = OPS[s["op"]](s)
        if s["op"] == "batch":
            r.append(i)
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
                         "        else if (k == 32) {\n"
                         "            _ok(i, \"0\");\n"
                         "        }\n"
                         "        _drain();\n    }\n\n    function _final()"))
    assert "k == 31" in body and "k == 32" in body, "withdraw / nop steps not inserted"
    body = body.replace("    uint64 seq;", """    uint64 seq;
    mapping(uint256 => Book.Place[]) batchPlaces;
    mapping(uint256 => uint256[]) batchCancels;
""")
    body = body.replace("        else if (k == 32)", """        else if (k == 33) {
            uint32[] memory cs = new uint32[](batchCancels[r[2]].length);
            for (uint256 n; n < cs.length; ++n) cs[n] = _idAt(batchCancels[r[2]][n]);
            Book.Place[] memory ps = batchPlaces[r[2]];
            vm.prank(_who(r[1]));
            try e.batch(cs, ps) returns (uint32[] memory result) {
                string memory ret;
                for (uint256 n; n < result.length; ++n)
                    ret = string.concat(ret, n == 0 ? "" : ",", vm.toString(result[n]));
                _ok(i, ret);
            } catch (bytes memory err) { _rev(i, err); }
        }
        else if (k == 34) {
            try vault.claim(address(e), _who(r[1])) returns (uint256 a) {
                _ok(i, vm.toString(a));
            } catch (bytes memory err) { _rev(i, err); }
        }
        else if (k == 32)""")
    body = body.replace("            vm.prank(address(0x60));\n            try e.stageRiskParams(RiskFixture.profile(5, true))", """            MarginMath.RiskParams memory profile = RiskFixture.profile(5, true);
            if (r[1] != 0) profile.h0Secs = r[1];
            vm.prank(address(0x60));
            try e.stageRiskParams(profile)""")
    body = body.replace('import {RiskFixture}', 'import {MarginMath} from "../../src/math/MarginMath.sol";\nimport {RiskFixture}')
    body = body.replace('vm.toString(vault.totalFeeEscrowQ())));', 'vm.toString(vault.totalFeeEscrowQ()), "|", vm.toString(vault.keeperPoolQ(address(e)))));')
    at = body.index("    function _final()")
    body = body[:at] + body[at:].replace("    }\n}", """        console.log(string.concat("S|Stage|", vm.toString(uint8(e.currentStage()))));
        ReserveVault rv = ReserveVault(address(e.reserveVault()));
        console.log(string.concat("S|Reserve|", vm.toString(rv.totalShares())));
        for (uint256 k; k < ids.length; ++k) {
            Book.Order memory o = e.getOrder(ids[k]);
            if (o.size == 0) continue;
            console.log(string.concat("S|Order|", vm.toString(ids[k]), "|", vm.toString(o.owner), "|", vm.toString(o.tick), "|", vm.toString(o.size), "|", vm.toString(o.flags), "|", vm.toString(o.reduceVersion), "|", vm.toString(o.marketEpoch), "|", vm.toString(o.accountEpoch), "|", vm.toString(o.expiryBlock), "|", vm.toString(o.feeCapQ)));
        }
        address treasury = e.treasury();
        console.log(string.concat("S|Treasury|", vm.toString(vault.claimAtoms(address(e), treasury)), "|", vm.toString(vault.freeAtoms(treasury)), "|", vm.toString(vault.feeEscrowQ(treasury))));
    }

    function _owner(uint256 id) internal view {
        address w = _who(id);
        ReserveVault rv = ReserveVault(address(e.reserveVault()));
        console.log(string.concat("S|Owner|", vm.toString(id), "|", vm.toString(e.rawClaimQ(w)), "|", vm.toString(e.traderAtoms(w)), "|", vm.toString(vault.claimAtoms(address(e), w)), "|", e.traderClaimed(w) ? "1" : "0", "|", vm.toString(vault.freeAtoms(w)), "|", vm.toString(vault.feeEscrowQ(w))));
        console.log(string.concat("S|Holder|", vm.toString(id), "|", vm.toString(rv.shares(w)), "|", vm.toString(rv.noticedShares(w)), "|", vm.toString(rv.noticeAt(w)), "|", vm.toString(rv.preparedAtoms(w)), "|", rv.redeemed(w) ? "1" : "0"));
        console.log(string.concat("S|Keeper|", vm.toString(id), "|", vm.toString(e.keeperQ(w))));
    }
}""")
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
        for i, step in enumerate(sc["steps"]):
            if step["op"] != "batch":
                continue
            for c in step.get("cancels", []):
                L.append(f"        batchCancels[{i}].push({c});")
            for p in step["places"]:
                fields = [f"IBookRiskHooks.OrderKind({p['kind']})", str(bool(p['buy'])).lower(),
                          str(bool(p.get('reduce', 0))).lower(), str(p['tick']), str(p['size']),
                          str(p['max_fills']), str(p.get('expiry', 0))]
                L.append(f"        batchPlaces[{i}].push(Book.Place(" + ",".join(fields) + "));")
        for i, r in enumerate(rs):
            L.append(f"        a[{i}] = [uint256({r[0]})," + ",".join(str(x) for x in r[1:]) + "];")
        L += ["        for (uint256 i; i < a.length; ++i) _step(i, a[i]);",
              "        _final();"]
        owners = sorted({st["who"] for st in sc["steps"] if "who" in st} | {h.KEEPER})
        L += [f"        _owner({w});" for w in owners]
        L += ["    }", "}", ""]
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


def minus(sc: dict) -> dict:
    """The scenario with its known-divergence steps replaced by a no-op (same step indices)."""
    skip = {d["step"] for d in sc["diverge"]}
    steps = [{"op": "nop"} if i in skip else st for i, st in enumerate(sc["steps"])]
    return {**sc, "name": sc["name"] + "~minus", "steps": steps}


def line_for(lines: list[str], step: int) -> str:
    return next((l for l in lines if l.startswith(f"R|{step}|")), "")


def checkpoint(lines: list[str], e: dict) -> tuple[str, str]:
    """The same checkpoint rule as parity.rs: a step's line, or an account's (lots, cashQ)."""
    if "step" in e:
        want = f"R|{e['step']}|revert|{e['revert']}" if "revert" in e else f"R|{e['step']}|ok|{e['ret']}"
        return want, line_for(lines, e["step"])
    f = next((l for l in lines if l.startswith(f"S|Acct|{e['acct']}|")), "").split("|")
    return f"{e['lots']}|{e['cash_q']}", "|".join(f[3:5])


def check_divergence(sc: dict, sol: list[str], evm: list[str], evm_minus: list[str]) -> list[str]:
    """Every way a known-divergence scenario can fail to match what it wrote down."""
    bad = []
    steps = {d["step"] for d in sc["diverge"]}
    for d in sc["diverge"]:
        i = d["step"]
        for side, lines in (("evm", evm), ("solana", sol)):
            want, got = f"R|{i}|{d[side]}", line_for(lines, i)
            if got != want:
                bad.append(f"step {i} on {side}: want {want}, got {got or '(none)'}")
    keep = lambda ls: [l for l in ls if not any(l.startswith(f"R|{i}|") for i in steps)]
    if keep(sol) != keep(evm_minus):
        bad.append("Solana differs from EVM with the divergent steps as no-ops:")
        bad += ["   " + d for d in list(difflib.unified_diff(keep(evm_minus), keep(sol), "evm~minus",
                                                             "solana", lineterm="", n=1))[:30]]
    for e in sc.get("evm_expect", []):
        want, got = checkpoint(evm, e)
        if got != want:
            bad.append(f"EVM checkpoint {e}: want {want}, got {got}")
    if [l for l in evm if l[:2] == "S|"] == [l for l in evm_minus if l[:2] == "S|"]:
        bad.append("the divergent steps change nothing on EVM: not a real divergence")
    return bad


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
    minuses = [minus(sc) for sc in scs if sc.get("diverge")]
    evm = run_evm(scs + minuses)
    for sc in scs + minuses:
        (OUT / f"{sc['name']}.evm.txt").write_text("\n".join(evm[sc["name"]]) + "\n")
    run_solana()
    bad = 0
    for sc in scs:
        name = sc["name"]
        sol = (OUT / f"{name}.solana.txt").read_text().splitlines()
        if sc.get("diverge"):
            why = check_divergence(sc, sol, evm[name], evm[name + "~minus"])
            if not why:
                print(f"{name}: known divergence exactly as written ({len(sc['diverge'])} steps)")
                continue
            bad += 1
            print(f"{name}: NOT AS WRITTEN")
            for w in why:
                print("   " + w)
            continue
        if sol == evm[name]:
            print(f"{name}: identical ({len(sol)} lines)")
            continue
        bad += 1
        print(f"{name}: DIFFERENT")
        for d in list(difflib.unified_diff(evm[name], sol, "evm", "solana", lineterm="", n=1))[:40]:
            print("   " + d)
    print(f"parity: {len(scs) - bad}/{len(scs)} scenarios identical or diverging as written")
    return 1 if bad else 0


if __name__ == "__main__":
    raise SystemExit(main())
