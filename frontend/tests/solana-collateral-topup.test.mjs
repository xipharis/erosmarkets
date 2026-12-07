import { test } from "node:test";
import assert from "node:assert/strict";
import { planTopUp } from "../src/lib/solana/collateral-topup-core.ts";

// CP14 (owner, 2026-12-06): on Solana the ticket learns how much collateral an order needs from the engine itself:
// it simulates "move X into this market, then previewOrder" and reads the margin back. These journeys drive the
// planner against a small engine model with hand-checked numbers. 1 tUSDC = 1e6 atoms = 1e24 Q.
const USDC = 1_000_000n, Q = 10n ** 24n;

/** Engine model: equity after reservations grows 1:1 with collateral added; the margin need does not depend on cash. */
function engineModel({ equityUsdc, imUsdc, extraGate = 0n, rejectAlways = 0 }) {
  const calls = [];
  const simulate = async (addAtoms) => {
    calls.push(addAtoms);
    const eMinQ = equityUsdc * Q + addAtoms * 10n ** 18n, requiredImQ = imUsdc * Q;
    const ok = rejectAlways === 0 && eMinQ >= requiredImQ && addAtoms >= extraGate;
    return { rejection: rejectAlways, acceptedCapLots: ok ? 100_000n : 50_000n, eMinQ, requiredImQ };
  };
  return { calls, simulate };
}
// 100 claims (100,000 lots) long YES at 0.510; full backing = 100 × 0.51 = 51 tUSDC.
const order = { lots: 100_000n, tick: 510, isBuy: true };

test("increase: the smallest top-up that admits the whole size, plus the 1% buffer, verified by a second simulation", async () => {
  // Equity 10, margin need 30 → 20 short. Simulated with 51 (full backing): slack 61 - 30 = 31 → 51 - 31 = 20.
  // Buffer as the EVM shortfall: 20,000,000 × 101 / 100 + 1 = 20,200,001 atoms.
  const m = engineModel({ equityUsdc: 10n, imUsdc: 30n });
  const r = await planTopUp({ ...order, fresh: false, marketCashAtoms: 0n, budgetAtoms: 949n * USDC }, m.simulate);
  assert.deepEqual(r, { kind: "add", atoms: 20_200_001n });
  assert.deepEqual(m.calls, [51n * USDC, 20_200_001n]);
});

test("increase: a wallet too small for the size is reported, not funded", async () => {
  // Budget 15 tUSDC: 10 + 15 = 25 < 30, and 15 is below full backing, so more collateral could still help.
  const m = engineModel({ equityUsdc: 10n, imUsdc: 30n });
  const r = await planTopUp({ ...order, fresh: false, marketCashAtoms: 0n, budgetAtoms: 15n * USDC }, m.simulate);
  assert.deepEqual(r, { kind: "wallet" });
  assert.deepEqual(m.calls, [15n * USDC]);
});

test("an order the engine refuses even fully backed is left to the order preview's reason", async () => {
  const m = engineModel({ equityUsdc: 10n, imUsdc: 30n, rejectAlways: 3 });
  const r = await planTopUp({ ...order, fresh: false, marketCashAtoms: 0n, budgetAtoms: 949n * USDC }, m.simulate);
  assert.deepEqual(r, { kind: "refused", rejection: 3 });
});

test("increase: when the margin estimate fails another engine check, the smallest admitted amount is searched", async () => {
  // Found on devnet (700 claims at 0.520): margin alone suggested 67.33 tUSDC, the engine admitted the whole size only
  // with more. Model: margin needs 20.200001, but adding at least 25 is required (another engine limit).
  // Bisection between 20.200001 (refused) and 51 (admitted) stops within 1% of 51 (0.51): the answer is admitted,
  // at most 25.51, plus the 1% buffer → at most 25.51 × 1.01 = 25.7651 tUSDC; never above full backing.
  const m = engineModel({ equityUsdc: 10n, imUsdc: 30n, extraGate: 25n * USDC });
  const r = await planTopUp({ ...order, fresh: false, marketCashAtoms: 0n, budgetAtoms: 949n * USDC }, m.simulate);
  assert.equal(r.kind, "add");
  assert.ok(r.atoms >= 25n * USDC && r.atoms <= 25_765_100n, `got ${r.atoms}`);
  assert.ok(m.calls.length <= 9, `bounded work: ${m.calls.length} simulations`);
  assert.equal((await m.simulate(r.atoms)).acceptedCapLots, order.lots, "the returned amount is admitted");
});

test("the search never returns more than full backing, and a fresh trade's total follows the amount found", async () => {
  // Fresh 5×: leverage asks 11.11 (see below), the extra limit needs 40 of the 51 full backing.
  const m = engineModel({ equityUsdc: -1n, imUsdc: 8n, extraGate: 40n * USDC });
  const r = await planTopUp({ ...order, fresh: true, leverage: 5, markWad: 5n * 10n ** 17n, marketCashAtoms: 0n, budgetAtoms: 949n * USDC }, m.simulate);
  assert.ok(r.atoms >= 40n * USDC && r.atoms <= 51n * USDC, `got ${r.atoms}`);
  assert.equal(r.requiredAtoms, r.atoms);
});

test("first trade at 5×: about a fifth of the value plus the spread, from the engine's margin, with the 1% buffer", async () => {
  // Mark 0.50: notional 100 × 0.50 = 50; spread loss 100 × (0.51 - 0.50) = 1.
  // By leverage: (50 + 5 × 1) / 5 = 11. By margin: IM 8 + 1 = 9. Need max = 11 → 11,000,000 + 110,000 = 11,110,000 atoms.
  // Equity after adding 11.11 is 11.11 - 1 (spread) = 10.11 ≥ 8, so the verification admits it.
  const m = engineModel({ equityUsdc: -1n, imUsdc: 8n });
  const r = await planTopUp({ ...order, fresh: true, leverage: 5, markWad: 5n * 10n ** 17n, marketCashAtoms: 0n, budgetAtoms: 949n * USDC }, m.simulate);
  assert.deepEqual(r, { kind: "add", atoms: 11_110_000n, requiredAtoms: 11_110_000n });
  assert.deepEqual(m.calls, [51n * USDC, 11_110_000n]);
});

test("first trade at 5× where the margin requirement is larger than a fifth of the value", async () => {
  // IM 12: by margin 12 + 1 = 13 > 11 by leverage → 13,000,000 + 1% = 13,130,000 atoms by the leverage formula.
  // The engine's slack gives the same 13 short, buffered as the EVM shortfall: 13,000,000 × 101 / 100 + 1 = 13,130,001.
  // The larger wins, and the amount added is exactly the total needed (nothing was in the market).
  const m = engineModel({ equityUsdc: -1n, imUsdc: 12n });
  const r = await planTopUp({ ...order, fresh: true, leverage: 5, markWad: 5n * 10n ** 17n, marketCashAtoms: 0n, budgetAtoms: 949n * USDC }, m.simulate);
  assert.deepEqual(r, { kind: "add", atoms: 13_130_001n, requiredAtoms: 13_130_001n });
  assert.deepEqual(m.calls, [51n * USDC, 13_130_001n], "the amount added is the amount simulated");
});

test("first trade at 2× with collateral already in the market: only the difference comes from the wallet", async () => {
  // By leverage: (50 + 2 × 1) / 2 = 26; by margin 8 + 1 = 9 → 26,000,000 + 260,000 = 26,260,000 atoms needed.
  // 5 tUSDC already in the market → 21,260,000 from the wallet. Model equity counts the existing 5 (5 - 1 spread = 4).
  const m = engineModel({ equityUsdc: 4n, imUsdc: 8n });
  const r = await planTopUp({ ...order, fresh: true, leverage: 2, markWad: 5n * 10n ** 17n, marketCashAtoms: 5n * USDC, budgetAtoms: 949n * USDC }, m.simulate);
  assert.deepEqual(r, { kind: "add", atoms: 21_260_000n, requiredAtoms: 26_260_000n });
  assert.equal(r.atoms, r.requiredAtoms - 5n * USDC, "what the ticket adds (required minus cash) is what was verified");
  assert.equal(m.calls.at(-1), r.atoms);
});

test("a sell (short YES) sizes full backing on the NO side: 100 × (1 - 0.51) = 49", async () => {
  const m = engineModel({ equityUsdc: 10n, imUsdc: 30n });
  await planTopUp({ lots: 100_000n, tick: 510, isBuy: false, fresh: false, marketCashAtoms: 0n, budgetAtoms: 949n * USDC }, m.simulate);
  assert.equal(m.calls[0], 49n * USDC);
});

test("collateral already covers the margin: nothing to add, and no zero-amount move is simulated", async () => {
  // Found on devnet: an account already admitted for the size. Equity 40 ≥ 30 → slack at 51 is 61 > 51 → add 0.
  const m = engineModel({ equityUsdc: 40n, imUsdc: 30n });
  const r = await planTopUp({ ...order, fresh: false, marketCashAtoms: 0n, budgetAtoms: 949n * USDC }, m.simulate);
  assert.deepEqual(r, { kind: "add", atoms: 0n });
  assert.deepEqual(m.calls, [51n * USDC]);
});
