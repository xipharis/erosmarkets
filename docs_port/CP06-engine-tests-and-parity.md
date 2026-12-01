# CP06: Engine program tests and EVM ↔ Solana parity

## Goal
Show at the program level that the Solana engine behaves like the EVM engine across real workflows. Lock that in with a parity harness and CU snapshots that run on every later checkpoint.

## Prerequisites
CP05 done.

## Inputs
- `contracts/test/integration/*` (EndToEnd, CombinedSmoke, RealBookIntegration, IndexRiseCloseProfit, MakerRemainder, FastStartup, ReleaseDefaults, TestnetRiskSmoke), `contracts/test/gates/*`, `contracts/test/invariant/*`
- `contracts/script/LocalBookRiskSmoke.s.sol`, `contracts/script/ExerciseTestnetRiskBook.s.sol`
- `scripts/integration/forge-local-rpc.py`, `scripts/integration/local-stack.py` (how local EVM runs are driven today)

## Tasks
1. **Scenario format.** Define one JSON scenario format that drives both chains: a list of actors, then steps (deposit, place, cancel, observation, advance time/slot, sweep, halt, settle, claim), then the expected checkpoints. Write a Solidity driver (forge script or anvil + `cast`) and a Rust LiteSVM driver that both run a scenario file and dump a normalised state snapshot: per-trader position, cash, margin, orders; reserve; fees; vault atoms; stage; payouts.
2. **`solana/scripts/parity.sh`** runs every scenario on both chains and diffs the normalised snapshots. Any difference fails, except fields listed as chain-specific in `SPEC_DELTAS.md` (ids, slots vs blocks).
3. **Port the integration suites** above as program-level workflow tests. Expected values come from the Python reference or the spec worked examples, never from either implementation.
4. **CU regression.** `solana/scripts/cu-check.sh` compares the current CU per instruction with `solana/snapshots/engine-cu.json`. It fails on any increase above a threshold, which replaces `FORGE_SNAPSHOT_CHECK=true forge test --mc BookGasTest`.
5. **Invariant fuzzing at program level.** Random multi-actor action sequences run through real transactions in LiteSVM, with invariants checked after each transaction: atom conservation across all token accounts, coverage for both outcomes, and book consistency.

## Deliverables
Scenario drivers for both chains, `parity.sh`, `cu-check.sh`, a scenario library (`solana/tests/scenarios/*.json`, at least the ones listed below) and CI wiring of R7 and R8.

## Workflow tests (scenarios)
1. `direct_5x_entry`: the executable direct 5x entry fixture from `risk_spec.md`.
2. `index_rise_close_profit`: a long opens, the index rises, the long closes at a profit, then withdraws.
3. `maker_remainder_and_cancel_all`: partial fills, a resting remainder, cancel-all epochs, stale orders that can't fill.
4. `wind_down_schedule`: crosses T−12.5 h, T−12 h and T−1 h, then halt. Shows rejections and forced reduce-only.
5. `liquidation_cascade_thin_book`: pair-match, then book, then takeover only at equity ≤ 0.
6. `halt_payout_chunks_claim_once`: halt, chunked snapshot and payout preparation, double-claim attempts.
7. `invalid_outcome_settlement`: INVALID price capture and payouts.
8. `fast_startup`: the fast-mark startup path (`FastStartup.t.sol`).
9. `fee_escrow_and_keeper_fees`: fees are reclassified, keeper fees are assigned and withdrawn.

## Exit criteria
- `bash solana/scripts/parity.sh` → 0, all scenarios identical
- `cargo test -p eros-engine-tests` → 0, invariant-fuzz seeds recorded
- `bash solana/scripts/cu-check.sh` → 0
- Standing suite R1–R8 and R12 Journey A pass

## Don't-break rules
The EVM side of the parity harness runs the **unchanged** `contracts/`. If parity fails, fix the Solana side, or prove the EVM behaviour is a bug with a failing test and a `docs/questions/` entry.

## Human inputs needed
None.

## Risks / notes
Normalise the fields that legitimately differ (addresses, ids, slot numbers) in one place, and list them, so the parity diff can't hide a real difference.
