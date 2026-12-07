#!/usr/bin/env python3
"""CP04g differential sample: scripted market sessions on the unchanged Solidity `BookRiskEngine`
(real CollateralVault, MockUSDC, MockResolutionAuthority, FastTestnet profile via chain id 10143).
Every engine and vault log, return value and revert is recorded as a canonical line; the Rust
`eros-risk` replay (tests/differential.rs) must produce the same lines.

Canonical lines:
  R|<i>|ok|<ret>  or  R|<i>|revert|<ErrorName>       one per action
  E|<Event>|<field>|...  /  V|<Event>|...             engine / vault events, declaration order
  S|...                                               final state
Integers are decimal, bools 0/1, addresses 0x<40 hex> (the engine itself is ENGINE). Every
bytes32 is replaced by a label in order of first appearance (H1, H2, ...; zero stays 0): the
identifiers are hashed differently on Solana (SD-21) but compare for equality the same way.

The committed vector holds the actions and, per action, the line count and a short hash of its
lines. The full expected lines go to artifacts/port/CP04/ (gitignored) for diffing.

    python3 solana/scripts/sample_solidity_engine.py          # regenerate harness, run forge, write JSON
    python3 solana/scripts/sample_solidity_engine.py --check  # rerun forge; exit 1 if anything changed
"""
from __future__ import annotations

import hashlib
import json
import os
import random
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SRC = ROOT / "contracts" / "src"
HARNESS = ROOT / "contracts" / "test" / "port" / "EngineSample.t.sol"
OUT = ROOT / "solana" / "crates" / "eros-risk" / "tests" / "vectors" / "engine_sample.json"
ART = ROOT / "artifacts" / "port" / "CP04"

T0 = 1_000_000
T = T0 + 86_400
HOUR = 3600
FIRST_END = (T0 // HOUR + 1) * HOUR  # 1_000_800
TRADERS = 6
LP, KEEPER = 100, 200
# (seed, outcome): 1 YES, 0 NO, 2 INVALID
SESSIONS = [(0x45524F53_0401, 1), (0x45524F53_0402, 0), (0x45524F53_0403, 2)]

(WARP, FEED, SAMPLE, PLACE, CANCEL, CANCEL_ALL, DEPOSIT, ALLOCATE, RELEASE, BEGIN_ROLL, ROLL_PAGE,
 FINISH_ROLL, ACTIVATE_PRICING, STAGE_PROFILE, LIQUIDATE, FLOOR_SWEEP, MONITOR, ORACLE_HALT,
 SCHED_HALT, SETTLE, SETTLE_INVALID, CAPTURE_INVALID, SNAP, PAY, FINISH_PREP, CLAIM, NOTICE,
 REDEEM, WITHDRAW_TREASURY, WITHDRAW_KEEPER, ACTIVATE_MARKET) = range(31)


# ------------------------------------------------------------------------------ script

class Script:
    def __init__(self, seed: int, outcome: int):
        self.rng = random.Random(seed)
        self.outcome = outcome
        self.rows: list[list[int]] = []
        self.now = T0
        self.slot = 1
        self.price = 500  # index, in ticks (1e15 wad)

    def add(self, *r: int) -> None:
        row = list(r) + [0] * (9 - len(r))
        self.rows.append(row)

    def warp(self, t: int) -> None:
        self.now = t
        self.slot += 1
        self.add(WARP, t, self.slot)

    def feed(self, thin: bool = False) -> None:
        self.add(FEED, self.price, int(thin))

    def requote(self, maker: int) -> None:
        rng = self.rng
        self.add(CANCEL_ALL, maker)
        s = rng.choice([5, 8, 10, 15])
        lots = rng.choice([600, 2_000_000, 5_000_000, 10_000_000])
        kind = rng.choice([0, 2])  # LIMIT clears stale crossing orders; POST_ONLY may cross them
        self.add(PLACE, maker, kind, 1, 0, max(1, self.price - s), lots, 8, 0)
        self.add(PLACE, maker, kind, 0, 0, min(999, self.price + s), lots, 8, 0)

    def taker(self) -> None:
        rng = self.rng
        t = rng.randint(3, TRADERS)
        buy = rng.randint(0, 1)
        kind = rng.choice([0, 1, 1, 1, 2])  # LIMIT, IOC, POST_ONLY
        reduce = int(rng.random() < 0.2)
        off = rng.randint(-20, 25)
        tick = self.price + off if buy else self.price - off
        tick = max(1, min(999, tick))
        size = rng.choice([50, 200, 600, 1500, 5000, 20_000, 200_000, 2_000_000])
        expiry = rng.choice([0] * 6 + [self.slot + rng.randint(0, 5)])
        self.add(PLACE, t, kind, buy, reduce, tick, size, rng.randint(1, 8), expiry)

    def misc(self) -> None:
        rng = self.rng
        r = rng.random()
        t = rng.randint(1, TRADERS)
        if r < 0.25:
            self.add(CANCEL, t, rng.randint(0, 10_000))
        elif r < 0.35:
            self.add(CANCEL_ALL, t)
        elif r < 0.55:
            self.add(RELEASE, t, rng.choice([1, 1000, 1_000_000, 50_000_000, 10**12]))
        elif r < 0.65:
            self.add(DEPOSIT, t, rng.choice([5_000_000, 100_000_000]))
            self.add(ALLOCATE, t, rng.choice([1, 5_000_000, 100_000_000]), 0)
        elif r < 0.9:
            partner = rng.choice([0, 0, rng.randint(1, TRADERS)])
            self.add(LIQUIDATE, rng.randint(1, TRADERS), rng.choice([100, 10_000, 10**9]), rng.choice([1, 8, 64, 65]), partner)
        else:
            self.add(WITHDRAW_KEEPER)

    def window(self, start: int, steps: int, trend: int = 0, floor: bool = False) -> None:
        """A trading window: index + book sample every 10 s, quotes and random actions."""
        rng = self.rng
        self.warp(start)
        for k in range(steps):
            if k:
                self.warp(self.now + 10)
            if trend and k % 13 == 0:
                self.price = max(150, min(850, self.price + trend))
            elif rng.random() < 0.5:
                self.price = max(150, min(850, self.price + rng.randint(-3, 3)))
            self.feed(thin=rng.random() < 0.03)
            self.add(SAMPLE)
            if k == 0 or rng.random() < 0.12:
                self.requote(1)
                self.requote(2)
            if floor and k in (1, 2, 5):
                self.add(FLOOR_SWEEP, rng.choice([1, 2, 32]))
            if k % 3 == 0:
                self.add(ACTIVATE_PRICING)
            for _ in range(rng.randint(0, 3)):
                self.taker() if rng.random() < 0.7 else self.misc()

    def stress(self, start: int, direction: int) -> None:
        """Takers build leveraged positions, then the index trends 0.05 per 160 s against them
        (at most 0.10 within 300 s: below the 0.10 / 300 s movement trigger) while keepers liquidate."""
        rng = self.rng
        self.warp(start)
        for k in range(290):
            if k:
                self.warp(self.now + 10)
            if k >= 40 and k % 16 == 0:
                self.price = max(60, min(940, self.price + 50 * direction))
            self.feed()
            self.add(SAMPLE)
            # A capture publishes only if nothing touched the book before the next slot: keep
            # quiet slots so the PERP/BASIS series (and with them the mark) stay available.
            if k == 0:
                self.requote(1)
                self.requote(2)
            if k < 12 or k % 6 in (0, 1):
                continue
            if rng.random() < 0.15:
                self.requote(1)
                self.requote(2)
            if 12 <= k < 40:
                t = rng.randint(3, TRADERS)
                buy = int(direction < 0)
                tick = self.price + 20 if buy else self.price - 20
                self.add(PLACE, t, 1, buy, 0, max(1, min(999, tick)), rng.choice([500_000, 2_000_000, 20_000_000]), 8, 0)
            if k >= 40 and k % 4 == 0:
                target = rng.randint(3, TRADERS)
                partner = rng.choice([0, 0, 0, rng.randint(1, TRADERS)])
                self.add(LIQUIDATE, target, rng.choice([1_000, 100_000, 10**9]), rng.choice([2, 8, 64]), partner)
            if rng.random() < 0.3:
                self.taker() if rng.random() < 0.6 else self.misc()

    def roll(self, end: int) -> None:
        self.warp(end)
        self.add(BEGIN_ROLL)
        self.add(ROLL_PAGE, self.rng.choice([1, 32]))
        self.add(ROLL_PAGE, 32)
        self.add(FINISH_ROLL)

    def build(self) -> list[list[int]]:
        rng = self.rng
        # Setup: reserve seed, traders, activation.
        self.add(DEPOSIT, LP, 100_000_000_000)
        self.add(ALLOCATE, LP, 100_000_000_000, 1)
        for t in range(1, TRADERS + 1):
            usdc = 1_000_000 if t <= 2 else rng.choice([500, 1000, 5000])
            self.add(DEPOSIT, t, usdc * 1_000_000)
            self.add(ALLOCATE, t, usdc * 1_000_000, 0)
        self.add(ACTIVATE_MARKET)
        # Warm-up and pricing activation; the calibrated profile waits for the next opening.
        self.window(T0, 18)
        self.add(STAGE_PROFILE)
        self.window(self.now + 10, 6)
        ends = []
        e = FIRST_END
        while e < T:
            ends.append(e)
            e += HOUR
        busy = set(rng.sample(range(3, len(ends) - 2), 5)) | {0, 1}
        stress = {2: rng.choice([-1, 1]), rng.choice([h for h in range(3, 10) if h not in busy] or [3]): rng.choice([-1, 1])}
        for h, end in enumerate(ends):
            self.roll(end)
            floor = end <= T - 43_200 < end + HOUR
            ro = end <= T - 3_600 < end + HOUR
            if h in stress:
                self.stress(end + 10, stress[h])
            elif h in busy:
                trend = rng.choice([0, 0, -30, 30]) if h > 1 else 0
                self.window(end + 10, 30, trend=trend)
            if floor:
                self.window(T - 43_200, 12, floor=True)
            if ro:
                self.window(T - 3_600, 10)
                if rng.random() < 0.5:
                    self.add(MONITOR, 0)
                    self.add(MONITOR, 1)
                self.add(MONITOR, 2, 2_000, 2_000)
        # Settlement.
        n = TRADERS
        if self.outcome == 1:
            self.warp(T - 1_800)
            self.add(SETTLE, 1)
            self.add(SETTLE, 1)
            self.add(SETTLE, 0)
        else:
            self.warp(T - 10)
            self.add(SCHED_HALT)
            self.warp(T)
            self.add(SCHED_HALT)
            self.add(PAY, 32)
            if self.outcome == 0:
                self.add(SETTLE, 0)
            else:
                self.add(SETTLE_INVALID)
                self.add(CAPTURE_INVALID)
        for _ in range(n + 1):
            self.add(SNAP, rng.choice([1, 2, 32]))
        if self.outcome == 2:
            self.add(PAY, 32)
            self.warp(T + 3_600)
            self.add(CAPTURE_INVALID)
            self.add(CAPTURE_INVALID)
        self.add(FINISH_PREP)
        for _ in range(2 * n + 2):
            self.add(PAY, rng.choice([1, 3, 32]))
        self.add(CLAIM, 1)
        self.add(FINISH_PREP)
        self.add(FINISH_PREP)
        for t in range(1, TRADERS + 1):
            self.add(CLAIM, t)
        self.add(CLAIM, 1)
        self.add(WITHDRAW_KEEPER)
        self.add(REDEEM, LP)
        self.add(NOTICE, LP)
        self.warp(self.now + 7 * 86_400)
        self.add(REDEEM, LP)
        self.add(REDEEM, LP)
        self.add(WITHDRAW_TREASURY)
        return self.rows


# ------------------------------------------------------------------------------ ABI tables

def _params(sig: str) -> list[tuple[str, bool]]:
    out = []
    for p in [x.strip() for x in sig.split(",") if x.strip()]:
        words = p.split()
        ty = words[0]
        indexed = "indexed" in words[1:]
        out.append((ty, indexed))
    return out


def _abi_type(ty: str) -> str:
    if re.fullmatch(r"u?int\d*|bool|address|bytes32", ty):
        if ty == "uint":
            return "uint256"
        if ty == "int":
            return "int256"
        return ty
    return "uint8"  # enums


def _cast(kind: str, sig: str) -> str:
    out = subprocess.run(["cast", kind, sig], capture_output=True, text=True, check=True).stdout.strip()
    return out.lower()


def abi_tables() -> tuple[dict, dict]:
    events: dict[str, tuple[str, list[tuple[str, bool]]]] = {}
    errors: dict[str, str] = {}
    files = list(SRC.rglob("*.sol"))
    seen_ev: set[str] = set()
    seen_err: set[str] = set()
    for f in files:
        text = re.sub(r"//[^\n]*", "", f.read_text())
        for m in re.finditer(r"\bevent\s+(\w+)\s*\(([^)]*)\)\s*;", text, re.S):
            name, plist = m.group(1), " ".join(m.group(2).split())
            params = [(_abi_type(t), i) for t, i in _params(plist)]
            sig = f"{name}({','.join(t for t, _ in params)})"
            if sig in seen_ev:
                continue
            seen_ev.add(sig)
            events[_cast("keccak", sig)] = (name, params)
        for m in re.finditer(r"\berror\s+(\w+)\s*\(([^)]*)\)\s*;", text, re.S):
            name, plist = m.group(1), " ".join(m.group(2).split())
            types = [_abi_type(p.split()[0]) for p in plist.split(",") if p.strip()]
            sig = f"{name}({','.join(types)})"
            if sig in seen_err:
                continue
            seen_err.add(sig)
            errors[_cast("sig", sig)[:10]] = name
    return events, errors


def _word(v: int, ty: str) -> str:
    if ty == "bool":
        return str(int(v != 0))
    if ty == "address":
        return "0x" + format(v & ((1 << 160) - 1), "040x")
    if ty == "bytes32":
        return "#" + format(v, "064x")
    if ty.startswith("int"):
        bits = int(ty[3:] or 256)
        v &= (1 << bits) - 1
        if v >> (bits - 1):
            v -= 1 << bits
        return str(v)
    return str(v)


def decode(raw: str, events: dict, errors: dict, engine: str) -> list[str]:
    """Raw harness output -> canonical lines (bytes32 still as #hex)."""
    out = []
    for line in raw:
        if line.startswith("G|"):
            _, tag, topics, data = line.split("|")
            ts = [t for t in topics.split(",") if t]
            name, params = events[ts[0].lower()]
            words = [int(data[2 + 64 * k: 2 + 64 * (k + 1)], 16) for k in range((len(data) - 2) // 64)]
            ti, di, fields = 1, 0, []
            for ty, indexed in params:
                if indexed:
                    v = int(ts[ti], 16)
                    ti += 1
                else:
                    v = words[di]
                    di += 1
                s = _word(v, ty)
                if ty == "address" and s == engine:
                    s = "ENGINE"
                fields.append(s)
            out.append("|".join([tag, name] + fields))
        elif line.startswith("X|"):
            _, i, sel = line.split("|")
            sel = sel.lower()
            if sel.startswith("0x4e487b71"):
                code = int(sel[10:] or "0", 16)
                name = "Arith" if code in (0x11, 0x12) else f"Panic({code})"
            else:
                name = errors.get(sel[:10], "Unknown:" + sel[:10])
            out.append(f"R|{i}|revert|{name}")
        else:
            out.append(line)
    return out


def normalize(lines: list[str]) -> list[str]:
    labels: dict[str, str] = {}
    out = []
    for l in lines:
        parts = l.split("|")
        for k, p in enumerate(parts):
            if p.startswith("#"):
                if int(p[1:], 16) == 0:
                    parts[k] = "0"
                else:
                    parts[k] = labels.setdefault(p, f"H{len(labels) + 1}")
        out.append("|".join(parts))
    return out


def group_hashes(lines: list[str]) -> list[list]:
    """Per action (and the final state): [line count, 16-hex sha256 prefix]."""
    groups: list[list[str]] = [[]]
    for l in lines:
        if l.startswith("R|") or l.startswith("S|START"):
            groups.append([])
        groups[-1].append(l)
    return [[len(g), hashlib.sha256("\n".join(g).encode()).hexdigest()[:16]] for g in groups]


# ------------------------------------------------------------------------------ harness

HEADER = """// SPDX-License-Identifier: MIT
pragma solidity ^0.8.30;

// GENERATED by solana/scripts/sample_solidity_engine.py (CP04g differential sample). Test-only.

import {Test, console, Vm} from "forge-std/Test.sol";
import {Book} from "../../src/Book.sol";
import {BookRiskEngine} from "../../src/engine/BookRiskEngine.sol";
import {IBookRiskHooks} from "../../src/interfaces/IBookRiskHooks.sol";
import {IMarketConfig} from "../../src/interfaces/IMarketConfig.sol";
import {IPriceSource} from "../../src/interfaces/IPriceSource.sol";
import {RiskStorage} from "../../src/risk/RiskStorage.sol";
import {CollateralVault} from "../../src/vaults/CollateralVault.sol";
import {ReserveVault} from "../../src/vaults/ReserveVault.sol";
import {MockUSDC} from "../mocks/A/MockUSDC.sol";
import {MockResolutionAuthority} from "../mocks/B/MockResolutionAuthority.sol";
import {ListingFixture} from "../risk/B/B019.t.sol";
import {RiskFixture} from "../math/B/B011.t.sol";

abstract contract EngineSampleBase is Test {
    uint256 constant KEY = 0x516;
    uint64 constant T0 = %(T0)d;
    uint64 constant T = %(T)d;
    BookRiskEngine e;
    CollateralVault vault;
    MockUSDC token;
    MockResolutionAuthority oracle;
    IMarketConfig.Listing L;
    uint32[] ids;
    uint64 seq;
    // forge records logs of reverted calls too; a reverted action's logs never happened.
    bool reverted;

    function _who(uint256 w) internal pure returns (address) {
        if (w == 100) return address(0xCAFE);
        if (w == 200) return address(0xBEEF);
        return address(uint160(0x1000 + w));
    }

    function _drain() internal {
        Vm.Log[] memory logs = vm.getRecordedLogs();
        if (reverted) {
            reverted = false;
            return;
        }
        for (uint256 i; i < logs.length; ++i) {
            string memory tag;
            if (logs[i].emitter == address(e)) tag = "E";
            else if (logs[i].emitter == address(vault)) tag = "V";
            else continue;
            if (logs[i].emitter == address(e) && logs[i].topics[0] == Book.OrderPlaced.selector) {
                ids.push(uint32(uint256(logs[i].topics[1])));
            }
            string memory ts;
            for (uint256 k; k < logs[i].topics.length; ++k) {
                ts = string.concat(ts, vm.toString(logs[i].topics[k]), ",");
            }
            console.log(string.concat("G|", tag, "|", ts, "|", vm.toString(logs[i].data)));
        }
    }

    function _ok(uint256 i, string memory ret) internal {
        console.log(string.concat("R|", vm.toString(i), "|ok|", ret));
    }

    function _rev(uint256 i, bytes memory err) internal {
        reverted = true;
        console.log(string.concat("X|", vm.toString(i), "|", vm.toString(err)));
    }

    function _idAt(uint256 k) internal view returns (uint32) {
        return ids.length == 0 ? 0 : ids[k %% ids.length];
    }

    function _setUp() internal {
        vm.chainId(10143);
        vm.warp(T0);
        vm.roll(1);
        token = new MockUSDC();
        vault = new CollateralVault(address(token), address(this));
        oracle = new MockResolutionAuthority();
        L = ListingFixture.make(T0, address(oracle), address(0x30), address(0x60), vm.addr(KEY));
        L.token = address(token);
        L.scheduledT = T;
        L.deploymentCapX = 5;
        L.fundingEnabled = false;
        vm.recordLogs();
        e = new BookRiskEngine(vault, address(0x777), L);
        vault.registerEngine(address(e));
        oracle.bind(e);
        _drain();
    }

    function _feed(uint256 i, uint256 r1, uint256 r2) internal {
        seq += 1;
        uint256 p = r1 * 1e15;
        IPriceSource.Observation memory o = IPriceSource.Observation({
            marketId: L.marketId,
            sourceId: L.indexSourceId,
            sequence: seq,
            observedAt: uint64(block.timestamp),
            publishedAt: uint64(block.timestamp),
            priceWad: p,
            impactBidWad: p - 1e16,
            impactAskWad: p + 1e16,
            bidDepthLots: r2 == 1 ? 100 : L.depthNLots,
            askDepthLots: L.depthNLots,
            sourceRulesHash: L.indexRulesHash
        });
        (uint8 v, bytes32 rr, bytes32 ss) = vm.sign(KEY, e.observationDigest(o));
        try e.submitObservation(o, abi.encodePacked(rr, ss, v)) { _ok(i, "0"); }
        catch (bytes memory err) { _rev(i, err); }
    }

    function _step(uint256 i, uint256[9] memory r) internal {
        uint256 k = r[0];
        if (k == %(WARP)d) { vm.warp(r[1]); vm.roll(r[2]); _ok(i, "0"); }
        else if (k == %(FEED)d) { _feed(i, r[1], r[2]); }
        else if (k == %(SAMPLE)d) {
            try e.samplePerp() returns (bool p) { _ok(i, p ? "1" : "0"); } catch (bytes memory err) { _rev(i, err); }
        } else if (k == %(PLACE)d) {
            Book.Place memory p = Book.Place(IBookRiskHooks.OrderKind(r[2]), r[3] == 1, r[4] == 1, uint16(r[5]), uint64(r[6]), uint8(r[7]), uint32(r[8]));
            vm.prank(_who(r[1]));
            try e.placeOrder(p) returns (uint32 id) { _ok(i, vm.toString(id)); } catch (bytes memory err) { _rev(i, err); }
        } else if (k == %(CANCEL)d) {
            uint32 id = _idAt(r[2]);
            vm.prank(_who(r[1]));
            try e.cancel(id) { _ok(i, "0"); } catch (bytes memory err) { _rev(i, err); }
        } else if (k == %(CANCEL_ALL)d) {
            vm.prank(_who(r[1]));
            try e.cancelAll() { _ok(i, "0"); } catch (bytes memory err) { _rev(i, err); }
        } else if (k == %(DEPOSIT)d) {
            address w = _who(r[1]);
            token.mint(w, r[2]);
            vm.prank(w); token.approve(address(vault), r[2]);
            vm.prank(w);
            try vault.deposit(r[2]) { _ok(i, "0"); } catch (bytes memory err) { _rev(i, err); }
        } else if (k == %(ALLOCATE)d) {
            vm.prank(_who(r[1]));
            try vault.allocate(address(e), r[2], r[3] == 1) { _ok(i, "0"); } catch (bytes memory err) { _rev(i, err); }
        } else if (k == %(RELEASE)d) {
            vm.prank(_who(r[1]));
            try e.release(r[2]) { _ok(i, "0"); } catch (bytes memory err) { _rev(i, err); }
        } else if (k == %(BEGIN_ROLL)d) {
            try e.beginRollover() { _ok(i, "0"); } catch (bytes memory err) { _rev(i, err); }
        } else if (k == %(ROLL_PAGE)d) {
            try e.rollPage(uint8(r[1])) returns (bool c) { _ok(i, c ? "1" : "0"); } catch (bytes memory err) { _rev(i, err); }
        } else if (k == %(FINISH_ROLL)d) {
            try e.finishRollover() { _ok(i, "0"); } catch (bytes memory err) { _rev(i, err); }
        } else if (k == %(ACTIVATE_PRICING)d) {
            try e.activatePricing() { _ok(i, "0"); } catch (bytes memory err) { _rev(i, err); }
        } else if (k == %(STAGE_PROFILE)d) {
            vm.prank(address(0x60));
            try e.stageRiskParams(RiskFixture.profile(5, true)) { _ok(i, "0"); } catch (bytes memory err) { _rev(i, err); }
        } else if (k == %(LIQUIDATE)d) {
            vm.prank(_who(200));
            try e.liquidate(uint32(r[1]), uint64(r[2]), uint16(r[3]), uint32(r[4])) returns (RiskLiquidationResult memory x) {
                _ok(i, string.concat(vm.toString(uint8(x.result)), ",", vm.toString(x.pairedLots), ",", vm.toString(x.bookLots)));
            } catch (bytes memory err) { _rev(i, err); }
        } else if (k == %(FLOOR_SWEEP)d) {
            try e.floorSweep(r[1]) returns (FloorStatusT s) { _ok(i, vm.toString(uint8(s))); } catch (bytes memory err) { _rev(i, err); }
        } else if (k == %(MONITOR)d) {
            vm.prank(address(0x30));
            if (r[1] == 0) { try e.requestReduceOnly(bytes32(uint256(7))) { _ok(i, "0"); } catch (bytes memory err) { _rev(i, err); } }
            else if (r[1] == 1) { try e.clearReduceOnly(bytes32(uint256(8))) { _ok(i, "0"); } catch (bytes memory err) { _rev(i, err); } }
            else { try e.raiseHazards(r[2] * 1e11, r[3] * 1e11) { _ok(i, "0"); } catch (bytes memory err) { _rev(i, err); } }
        } else if (k == %(ORACLE_HALT)d) {
            try oracle.haltEarly() { _ok(i, "0"); } catch (bytes memory err) { _rev(i, err); }
        } else if (k == %(SCHED_HALT)d) {
            try e.materializeScheduledHalt() { _ok(i, "0"); } catch (bytes memory err) { _rev(i, err); }
        } else if (k == %(SETTLE)d) {
            vm.prank(address(oracle));
            try e.settle(uint8(r[1])) returns (bool n) { _ok(i, n ? "1" : "0"); } catch (bytes memory err) { _rev(i, err); }
        } else if (k == %(SETTLE_INVALID)d) {
            vm.prank(address(oracle));
            try e.settleInvalid() returns (bool n) { _ok(i, n ? "1" : "0"); } catch (bytes memory err) { _rev(i, err); }
        } else if (k == %(CAPTURE_INVALID)d) {
            try e.captureInvalidPrice() returns (InvalidReadinessT s, bool c) { _ok(i, string.concat(vm.toString(uint8(s)), ",", c ? "1" : "0")); } catch (bytes memory err) { _rev(i, err); }
        } else if (k == %(SNAP)d) {
            try e.prepareSnapshotChunk(r[1]) returns (JobProgressT memory p) { _ok(i, string.concat(vm.toString(p.cursor), ",", p.done ? "1" : "0")); } catch (bytes memory err) { _rev(i, err); }
        } else if (k == %(PAY)d) {
            try e.preparePayoutChunk(r[1]) returns (JobProgressT memory p) { _ok(i, string.concat(vm.toString(p.cursor), ",", p.done ? "1" : "0")); } catch (bytes memory err) { _rev(i, err); }
        } else if (k == %(FINISH_PREP)d) {
            try e.finishPreparation() returns (bool c) { _ok(i, c ? "1" : "0"); } catch (bytes memory err) { _rev(i, err); }
        } else if (k == %(CLAIM)d) {
            try e.claimTrader(_who(r[1])) returns (uint256 a) { _ok(i, vm.toString(a)); } catch (bytes memory err) { _rev(i, err); }
        } else if (k == %(NOTICE)d) {
            ReserveVault rv = ReserveVault(address(e.reserveVault()));
            vm.prank(_who(r[1]));
            try rv.notice() { _ok(i, "0"); } catch (bytes memory err) { _rev(i, err); }
        } else if (k == %(REDEEM)d) {
            try e.redeemReserve(_who(r[1])) returns (uint256 a) { _ok(i, vm.toString(a)); } catch (bytes memory err) { _rev(i, err); }
        } else if (k == %(WITHDRAW_TREASURY)d) {
            try e.withdrawTreasury() returns (uint256 a) { _ok(i, vm.toString(a)); } catch (bytes memory err) { _rev(i, err); }
        } else if (k == %(WITHDRAW_KEEPER)d) {
            vm.prank(_who(200));
            try e.withdrawKeeper() returns (uint256 a) { _ok(i, vm.toString(a)); } catch (bytes memory err) { _rev(i, err); }
        } else if (k == %(ACTIVATE_MARKET)d) {
            vm.prank(address(0x60));
            try e.activateMarket() { _ok(i, "0"); } catch (bytes memory err) { _rev(i, err); }
        }
        _drain();
    }

    function _final() internal view {
        console.log("S|START");
        uint256 n = e.participantCount();
        for (uint256 k; k < n; ++k) {
            RiskStorage.Account memory a = e.account(e.participants(k));
            console.log(string.concat("S|Acct|", vm.toString(k + 1), "|", vm.toString(a.value.lots), "|", vm.toString(a.value.cashQ), "|", vm.toString(a.orderEpoch), "|", vm.toString(a.positionVersion), "|", vm.toString(a.deficit0), "|", vm.toString(a.deficit1)));
        }
        (int128 rl, int256 rc) = e.reserve();
        console.log(string.concat("S|Mkt|", vm.toString(rl), "|", vm.toString(rc), "|", vm.toString(e.allocationQ()), "|", vm.toString(e.protocolFeeQ()), "|", vm.toString(e.keeperPayableQ()), "|", vm.toString(e.oiAllLots()), "|", vm.toString(e.marketOrderEpoch())));
        console.log(string.concat("S|Vault|", vm.toString(vault.marketAtoms(address(e))), "|", vm.toString(vault.marketDebitQ(address(e))), "|", vm.toString(vault.recognizedAtoms()), "|", vm.toString(vault.totalFeeEscrowQ())));
    }
}
"""

# Return-type aliases the harness uses (kept out of the f-string above for readability).
ALIASES = """
import {RiskLiquidation} from "../../src/risk/RiskLiquidation.sol";
import {FloorLifecycle} from "../../src/risk/FloorLifecycle.sol";
import {LifecycleMath} from "../../src/math/LifecycleMath.sol";
import {IAccountingPort} from "../../src/interfaces/IAccountingPort.sol";
"""


def harness(sessions: list[list[list[int]]]) -> str:
    consts = {k: v for k, v in globals().items() if re.fullmatch(r"[A-Z_][A-Z_0-9]*", k) and isinstance(v, int)}
    body = HEADER % consts
    body = body.replace('import {RiskFixture} from "../math/B/B011.t.sol";',
                        'import {RiskFixture} from "../math/B/B011.t.sol";' + ALIASES)
    body = (body.replace("RiskLiquidationResult", "RiskLiquidation.LiquidationResult")
                .replace("FloorStatusT", "FloorLifecycle.FloorStatus")
                .replace("InvalidReadinessT", "LifecycleMath.InvalidReadiness")
                .replace("JobProgressT", "IAccountingPort.JobProgress"))
    parts = [body]
    for n, rows in enumerate(sessions):
        L = [f"contract EngineSample{n}Test is EngineSampleBase {{",
             "    function test_engineSample() public {",
             "        // Only the generator runs these long sessions (it lifts forge's gas/memory caps).",
             '        if (!vm.envOr("EROS_ENGINE_SAMPLE", false)) {',
             "            vm.skip(true);",
             "            return;",
             "        }",
             "        _setUp();",
             f"        uint256[9][] memory a = new uint256[9][]({len(rows)});"]
        for i, r in enumerate(rows):
            L.append(f"        a[{i}] = [uint256({r[0]})," + ",".join(str(x) for x in r[1:]) + "];")
        L += ["        for (uint256 i; i < a.length; ++i) _step(i, a[i]);",
              "        _final();", "    }", "}", ""]
        parts.append("\n".join(L))
    return "\n".join(parts)


def run_forge() -> dict[int, list[str]]:
    proc = subprocess.run(["forge", "test", "--match-path", "test/port/EngineSample.t.sol", "-vv"],
                          cwd=ROOT / "contracts", capture_output=True, text=True,
                          env={**os.environ, "FOUNDRY_PROFILE": "ci",
                               # One long session per test: lift forge's per-test gas and memory caps.
                               "FOUNDRY_GAS_LIMIT": "18446744073709551615",
                               "FOUNDRY_MEMORY_LIMIT": "17179869184",
                               "EROS_ENGINE_SAMPLE": "true"})
    if proc.returncode != 0:
        sys.stdout.write(proc.stdout[-6000:] + proc.stderr[-3000:])
        raise SystemExit("forge harness failed")
    out: dict[int, list[str]] = {}
    cur = None
    for line in proc.stdout.splitlines():
        m = re.search(r"Ran \d+ tests? for .*EngineSample(\d+)Test", line)
        if m:
            cur = int(m.group(1))
            out[cur] = []
            continue
        m = re.match(r"\s*([GRXS]\|.*)$", line)
        if m and cur is not None:
            out[cur].append(m.group(1))
    return out


def engine_address() -> str:
    # Deployment order in `_setUp` from the test contract: token (nonce 1), vault, oracle, engine.
    out = subprocess.run(["cast", "compute-address", "0x7FA9385bE102ac3EAc297483Dd6233D62b3e1496", "--nonce", "4"],
                         capture_output=True, text=True, check=True).stdout
    return "0x" + out.strip().split("0x")[-1].lower()


def main(argv: list[str]) -> int:
    sessions = [Script(seed, outcome).build() for seed, outcome in SESSIONS]
    HARNESS.parent.mkdir(parents=True, exist_ok=True)
    HARNESS.write_text(harness(sessions))
    events, errors = abi_tables()
    raw = run_forge()
    data = {"note": "Solidity BookRiskEngine sessions (comparison only). Lines: artifacts/port/CP04/.",
            "t0": T0, "t": T, "sessions": []}
    ART.mkdir(parents=True, exist_ok=True)
    for n, (seed, outcome) in enumerate(SESSIONS):
        lines = normalize(decode(raw[n], events, errors, engine_address()))
        (ART / f"engine_sample_{n}.txt").write_text("\n".join(lines) + "\n")
        data["sessions"].append({"seed": hex(seed), "outcome": outcome, "actions": sessions[n],
                                 "groups": group_hashes(lines), "lines": len(lines)})
    text = json.dumps(data, separators=(",", ":")) + "\n"
    if "--check" in argv:
        same = OUT.exists() and OUT.read_text() == text
        print("Solidity engine sample unchanged" if same else "Solidity engine sample changed")
        return 0 if same else 1
    OUT.parent.mkdir(parents=True, exist_ok=True)
    OUT.write_text(text)
    for n, s in enumerate(data["sessions"]):
        lines = (ART / f"engine_sample_{n}.txt").read_text().splitlines()
        kinds: dict[str, int] = {}
        for l in lines:
            k = l.split("|")[1] if l[0] in "EV" else ("revert" if "|revert|" in l else l[0])
            kinds[k] = kinds.get(k, 0) + 1
        top = sorted(kinds.items(), key=lambda x: -x[1])[:14]
        print(f"session {n}: {len(s['actions'])} actions, {s['lines']} lines; {top}")
        reverts: dict[str, int] = {}
        for l in lines:
            if "|revert|" in l:
                reverts[l.split("|")[3]] = reverts.get(l.split("|")[3], 0) + 1
        print(f"  reverts: {reverts}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
