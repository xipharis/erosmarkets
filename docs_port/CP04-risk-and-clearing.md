# CP04: Risk and clearing crate (`eros-risk`)

## Goal
Port the whole per-market risk and clearing engine to a pure Rust state machine that runs over `&mut MarketState`. That covers accounting, admission, liquidation, funding and premiums, epochs, pricing ingress, halt, settlement and claims. The same code then runs off-chain in tests and on-chain inside the program (CP05).

## Prerequisites
CP03 done.

## Inputs
- `contracts/src/risk/*.sol` (RiskStorage, ClearingCore, OrderAdmission, OrderRisk, OrderLifecycle, LiquidationEligibility, LiquidationBookAdapter, RiskLiquidation, LiquidationFees, EpochRollover, Floor*, Funding/Premium/Reserve/Takeover/Fee accounting, AccountRegistry, AccountSync, TradePreview, RiskView, MonitorPolicy, RiskLifecycle, RiskContextPort, BookRiskAdapter)
- `contracts/src/engine/RiskAccountingBridge.sol`, `contracts/src/engine/BookRiskEngine.sol`
- `contracts/src/pricing/*` (PriceIngress, ObservationStore, SourceGuards, RiskPricing, BookDepthSampler)
- `contracts/src/settlement/*`, `contracts/src/vaults/*` (ledger logic only), `contracts/src/lens/MarginLens.sol`
- `docs/spec/risk_spec.md` §§ invariants, mutation envelope, lifecycle and liquidation, funding/premium/epochs, coverage pseudocode, oracle/halt/settlement contract
- Tests: `contracts/test/risk/{A,B}`, `contracts/test/integration/*`, `contracts/test/invariant/*`, `contracts/test/gates/G0..G7.t.sol`, `contracts/test/audit/*`

## Tasks
1. **State.** Define `MarketState`, `TraderRow` (one per `RiskStorage.Account`), `Epoch`, `Context`, reserve and fee ledgers, observation store and settlement ledgers, all as Pod structs ready for zero-copy. Note each field's width: keep the Solidity widths unless `SPEC_DELTAS.md` says otherwise.
2. **`Env` trait.** It provides `now()`, `slot()` and the token effects `debit_user`, `credit_user`, `move_to_reserve` and so on. Effects are *recorded* by the state machine and executed by the program after the state change succeeds, so the state machine stays pure. Signature checks happen outside it; the state machine receives verified observations.
3. **Port module by module**, in this order: accounting (ledger, coverage, reserve, fees) → admission + order risk → `BookRiskHooks` implementation (joins `eros-book`) → lifecycle (stages, leverage wind-down: full backing 12.5 h before scheduled end, every account at 12 h, reduce-only in the last hour, then halt) → pricing ingress and guards → liquidation (pair match, then book, then takeover only at equity ≤ 0) → epochs, rollover and floor sweeps → halt, snapshot and payout preparation in bounded chunks → claims.
4. **Ordering.** Keep the "one shared mutation envelope" and the failure and rollback matrix. Any error returns before state is committed; the program relies on transaction atomicity for that.
5. **Bounded work.** Every sweep instruction (rollover, floor, halt, payout preparation) takes a cursor and a maximum chunk size, and never scans more than that.

## Deliverables
`solana/crates/eros-risk`, an `EngineSim` harness that combines book + risk + a mock token ledger, and ported test suites.

## Workflow tests
- **Full market lifecycle, both outcomes.** Seed reserve → activate → several traders deposit → leveraged long and short trades through the book → funding and premium accrue across an epoch rollover → wind-down stages enforced at T−12.5 h, T−12 h and T−1 h → halt → snapshot chunks → payout chunks → each trader claims exactly once. Run it for YES, NO and INVALID. Check total atoms conservation at every step, and that the final payouts equal the Python reference's numbers for the same script.
- **Coverage invariant under stress.** A stateful property test with random trades, price moves, liquidations and rollovers. After every action, R_y ≥ D̄_y + B for y = 0 and y = 1. Admission must refuse exactly the trades that would break it.
- **Liquidation cascade.** A sharp index move pushes several accounts under maintenance margin. Pair-matching resolves what it can, then the book, then takeover only for accounts with equity ≤ 0. Thin liquidity alone never triggers takeover. Per-slot lot budgets are respected across consecutive slots.
- **Stale and adversarial inputs.** Out-of-order observations, a duplicate sequence, a future timestamp and a missing calibration all give full backing. Stale-epoch resting orders can't release margin belonging to a newer epoch. A reduce-only order against a changed position version gets clipped.
- **Gate equivalence.** Port the scenarios in `contracts/test/gates/G0..G7.t.sol` and `contracts/test/integration/EndToEnd.t.sol` as Rust workflow tests with the same fixtures and expected values.
- **Audit regressions.** Every finding in `contracts/test/audit/findings` becomes a Rust regression test that reproduces the original attack and checks the fix holds.

## Exit criteria
- `cd solana && cargo test -p eros-risk` → 0, with property seeds recorded
- The gate-equivalence suite passes, and the gates are listed one by one in the turn log
- The lifecycle workflow matches the reference payouts for YES, NO and INVALID
- Standing suite R1–R6 and R12 Journey A pass

## Don't-break rules
Don't simplify any rule while porting. If a Solidity behaviour looks wrong, write a failing test and log it in `docs/questions/`. Don't "fix" it during the port.

## Human inputs needed
None expected. Escalate if a spec rule turns out impossible within Solana limits.

## Risks / notes
This is the largest checkpoint. Split it into sub-commits per module (`CP04a`, `CP04b`, …), each with its own tests passing.
