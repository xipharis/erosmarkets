# CP02: Math kernel crate (`eros-math`)

## Goal
Port the pure risk math to a `no_std` Rust crate that gives exactly the same results as the Solidity kernel and the Python `Fraction` reference, with the same directed rounding.

## Prerequisites
CP01 done (`MAPPING.md`, `SPEC_DELTAS.md` integer-width entry).

## Inputs
- `contracts/src/math/*.sol`: QMath, MathTypes, RiskTypes, MarginMath, HorizonMath, HazardMath, PricingMath, LiquidationMath, LifecycleMath, OrderAdmissionMath, CoverageMath, LedgerMath, FundingMath, PremiumMath, FeeMath, SettlementMath
- `reference/a/*.py`, `reference/b/*.py`, `reference/common/units.py`, `reference/a/export_vectors.py`, `reference/b/export_vectors.py`
- `contracts/test/math/{A,B}/*`, `contracts/test/math/A/ReferenceVectors.sol`, `contracts/test/invariant/A/IntegratedVectors.sol`
- `docs/spec/risk_spec.md`: units, signed arithmetic, pure functions and conservative arithmetic; `docs/spec/spec_vector_results.json`

## Tasks
1. Choose and pin **one** 256-bit integer crate that is `no_std` and works on SBF, with signed and unsigned types, checked operations and full-width `mul_div`. Use `ruint` or `ethnum`, and record the choice in `TOOLCHAIN.md`. Wrap it in a small `num` module:
   - `floor_div` and `ceil_div` for signed values, `mul_div_down`/`mul_div_up` at full precision, and `sqrt_up`;
   - `abs`, plus the bound checks `position()` (|x| ≤ 2^40) and `cash()` (|x| < 2^180).
   No truncating division is exposed.
2. Port each library module by module, keeping the Solidity names so the mapping stays readable. Constants stay exact: `Q`, `WAD`, `PAYOFF_Q_PER_LOT`, tick bounds, `MAX_POSITION_LOTS` and `CASH_Q_BOUND`.
3. Every domain failure returns `fullBackingRequired` (or the equivalent sentinel), exactly as the spec says: a0+a1 ≥ 1, adverse ≥ ε, ε′ rounding to 0, and missing or expired calibration. x = 0 gives zero margin. Nothing divides by x or by equity.
4. Extend the Python exporters (Python only; the Python code stays the source of truth) with a `--json` mode that writes `solana/crates/eros-math/tests/vectors/*.json`. The output includes the existing integrated traces. Check the JSON files in, together with a SHA-256 manifest.
5. Build a TS port of the preview math (or a WASM build of `eros-math`) for frontend previews. Decide which one in `SPEC_DELTAS.md`. It must pass the same JSON vectors.
6. Record the CU cost of `margin`, `admission`, `liquidation_decision` and `coverage` with a micro-benchmark on SBF (LiteSVM). This feeds CP05's budget.

## Deliverables
`solana/crates/eros-math` (+ `tests/vectors`) · the Python `--json` exporters · the TS/WASM preview math package · a CU micro-benchmark table appended to `CAPACITY.md`.

## Workflow tests (not one test per function)
- **Reference parity, end to end.** For each integrated trace from `reference/a/integrated_traces.py`: paired trade → margin and admission → funding accrual → premium → liquidation decision → terminal payoff in both outcomes. Every intermediate value is compared with the JSON vector, bit-exact.
- **Directed-rounding property tests** (proptest, fixed seed recorded):
  - requirements, hazards, k and adverse probability are never below the exact rational value;
  - ε′ and usable assets/payouts are never above it.
  The exact rational value comes from a generated Python oracle table, never from Rust.
- **Domain-failure workflow.** Sweep calibration inputs across every failure edge and show that admission falls back to full backing, never to a panic and never to a smaller margin.
- **Boundary workflow.** Position at ±2^40 lots, cash near ±2^180 Q, ticks 1 and 999, T − t → 0. Checked overflow must surface as a typed error, never a wrap.
- **Cross-implementation sample.** Run the same random inputs through the Solidity kernel (`forge test` harness writing JSON) and `eros-math`. Results must match. This only compares the two implementations; the expected values still come from the Python vectors above.

## Exit criteria
- `cd solana && cargo test -p eros-math` → 0
- `cargo test -p eros-math --test reference_vectors` → 0, with the vector manifest hash recorded
- `cargo build-sbf -p eros-math` builds (the crate compiles for SBF)
- Preview-math package tests → 0 on the same vectors
- Standing suite R1–R6 and R12 Journey A pass

## Don't-break rules
The Python reference changes only by adding the JSON output. Its existing tests and outputs must be byte-identical (check with `scripts/check-task.sh` on a few tasks).

## Human inputs needed
None, unless the CU benchmark shows 256-bit math can't fit. In that case, propose an i128 narrowing as a spec delta, with proofs of the bounds, and wait for approval.

## Risks / notes
256-bit arithmetic is expensive on SBF. Measure early. Keep hot paths free of heap allocation, and don't pass large structs by value (4 KiB stack frame).
