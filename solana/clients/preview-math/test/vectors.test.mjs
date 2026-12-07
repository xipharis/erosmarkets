// The preview package must give the same answers as the on-chain kernel on the same vectors (CP02).
// Expected values: the Python reference (vectors/*.json) and, for bit-exactness, the recorded
// Solidity kernel outputs (solidity_sample.json). Run `npm run build` first.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { initSync, sideMargin, deriveStage, bankruptcyTick, sizeEstimateLots, twap, settlementPreview, admit } from "../pkg/eros_math_wasm.js";

const here = (p) => fileURLToPath(new URL(p, import.meta.url));
initSync({ module: readFileSync(here("../pkg/eros_math_wasm_bg.wasm")) });
const vec = (n) => JSON.parse(readFileSync(here(`../../../crates/eros-math/tests/vectors/${n}.json`), "utf8"));
const call = (fn, input) => JSON.parse(fn(JSON.stringify(input)));
const B = (x) => BigInt(x);

const env = { hSecs: [1_000_000_000_000], sigmaWad: ["0"], validFrom: 0, validUntil: "18446744073709551615" };
const fixture = (cap) => ({
  h0Secs: 300, absorptionClaimsPerMin: 1000, queueSecs: 0,
  hazard0WadPerDay: "100000000000000", hazard1WadPerDay: "100000000000000",
  epsilonWad: "10000000000000000", gammaWad: "1500000000000000000", sWad: "5000000000000000",
  lambdaWadPerClaim: "1000000000000", template: "SCHEDULED", calibrated: true, deploymentCapX: cap,
  realized: env, templateEnv: env,
});

function assertUpper(got, ref, what) {
  assert.ok(got >= ref, `${what}: ${got} below reference ${ref}`);
  const tol = ref / 10n ** 12n > 1000n ? ref / 10n ** 12n : 1000n;
  assert.ok(got - ref <= tol, `${what}: ${got} too far above ${ref}`);
}

test("margin matches the Python reference within T-1 (fixture profile)", () => {
  for (const [k, r] of vec("b").margin.entries()) {
    const m = call(sideMargin, { absLots: String(r[0]), isLong: r[1], qWad: r[2], secsToT: String(r[3]), nowTs: 0, profile: fixture(5) });
    if (r[6]) {
      assert.ok(m.fullBacking, `margin #${k} full backing`);
      assert.equal(m.imQ, r[5], `margin #${k} IM = worst loss`);
    } else {
      assertUpper(B(m.mmQ), B(r[4]), `margin #${k} MM`);
      assertUpper(B(m.imQ), B(r[5]), `margin #${k} IM`);
    }
  }
});

test("margin is bit-identical to the Solidity kernel on 400 random profiles", () => {
  const templates = ["SCHEDULED", "CONTINUOUS", "DEADLINE", "UNSCHEDULED"];
  for (const [k, [r, out]] of vec("solidity_sample").margin.entries()) {
    const e = { hSecs: [r[17]], sigmaWad: [r[18]], validFrom: 0, validUntil: r[19] };
    const profile = {
      h0Secs: r[5], absorptionClaimsPerMin: r[6], queueSecs: r[7], hazard0WadPerDay: r[8], hazard1WadPerDay: r[9],
      epsilonWad: r[10], gammaWad: r[11], sWad: r[12], lambdaWadPerClaim: r[13], template: templates[Number(r[14])],
      deploymentCapX: r[15], calibrated: r[16] === "1", realized: e, templateEnv: e,
    };
    const m = call(sideMargin, { absLots: r[0], isLong: r[1] === "1", qWad: r[2], secsToT: r[3], nowTs: r[4], profile });
    assert.deepEqual([m.mmQ, m.imQ, m.worstQ, m.fullBacking ? "1" : "0", String(m.reason), m.capX], out, `margin #${k}`);
  }
});

test("stages, bankruptcy ticks, TWAPs and size estimates match the reference", () => {
  const b = vec("b");
  for (const [k, r] of b.stage.entries()) {
    const s = call(deriveStage, { nowTs: r[0], scheduledT: r[1], haltAt: r[2], monitorRestricted: r[3], claimsReady: false });
    assert.deepEqual([s.stage, s.fullBackingByTime, s.fundingFrozen], [r[4], r[5], r[6]], `stage #${k}`);
  }
  for (const [k, r] of b.bankruptcy.entries()) {
    const t = call(bankruptcyTick, { xLots: String(r[0]), closeLots: String(r[1]), cashQ: r[2], qWad: r[3], feeQ: r[4], threshold: r[5] });
    assert.equal(t.tick, r[7] ? r[6] : null, `bankruptcy #${k}`);
  }
  for (const [k, r] of b.twap.entries()) {
    const samples = r[0].map(([t, priceWad, valid]) => ({ t, priceWad, valid }));
    const w = call(twap, { samples, windowEnd: r[1], windowSecs: r[2], staleSecs: 30 });
    assert.equal(w.available, r[3], `twap #${k} available`);
    assert.equal(w.coveredSecs, String(r[5]), `twap #${k} coverage`);
    if (w.available) assert.equal(w.twapWad, r[4], `twap #${k} value`);
  }
  for (const [k, r] of b.estimate.entries()) {
    const e = call(sizeEstimateLots, { imQ: r[0], emQ: r[1], xLots: String(r[2]), sWad: "5000000000000000", lambdaWadPerClaim: "1000000000000" });
    assert.equal(e.fullClose, r[4], `estimate #${k}`);
    assert.ok(B(e.lots) >= B(r[3]) && B(e.lots) <= B(r[3]) + 1n, `estimate #${k}: ${e.lots} vs ${r[3]}`);
  }
});

test("settlement payouts match the reference exactly", () => {
  for (const [k, r] of vec("a").ledger.entries()) {
    const s = call(settlementPreview, { lots: r[1], cashQ: r[0], priceWad: r[2] });
    assert.equal(s.payoutAtoms, r[4], `payout #${k}`);
  }
});

test("admission previews never admit what the reference finds unsafe", () => {
  const b = vec("b");
  const UNIT = 1000n * 10n ** 18n;
  let admitted = 0;
  for (const [k, [bi, x, cash, refOk, refSafe]] of b.admission.entries()) {
    const orders = b.admission_books[bi].map(([isBid, lots, tick]) => ({ isBid, lots: String(lots), tick, feeCapQ: "0" }));
    let bidValue = 0n, askValue = 0n, askLots = 0n;
    for (const o of orders) {
      const v = B(o.lots) * BigInt(o.tick) * 10n ** 18n;
      if (o.isBid) bidValue += v; else { askValue += v; askLots += B(o.lots); }
    }
    const e0 = B(cash) - bidValue;
    const e1 = B(cash) + UNIT * BigInt(x) - UNIT * askLots + askValue;
    const coverage = { d0Q: String(e0 < 0n ? -e0 : 0n), d1Q: String(e1 < 0n ? -e1 : 0n), deficitCapQ: String(2000n * 10n ** 24n), marketOk: true };
    const r = call(admit, { cashQ: cash, lots: String(x), orders, qWad: "600000000000000000", secsToT: 3600, nowTs: 0, profile: fixture(5), coverage });
    if (r.ok) {
      admitted += 1;
      assert.ok(refOk && refSafe, `admission #${k}: preview admits an unsafe set`);
    }
  }
  assert.ok(admitted > 0, "vectors must include admitted states");
});

test("errors surface as typed kernel errors, not wrong numbers", () => {
  assert.throws(() => sideMargin(JSON.stringify({ absLots: String(2n ** 40n + 1n), isLong: true, qWad: "500000000000000000", secsToT: 1, nowTs: 0, profile: fixture(5) })), /MathError::BadUnits/);
  assert.throws(() => sideMargin("{not json"), /bad JSON/);
});
