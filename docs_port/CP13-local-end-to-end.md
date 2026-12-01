# CP13: Local end-to-end stack

## Goal
One command brings up the whole Solana product locally: validator, programs, mint, oracle sim, CRE sim, publisher, keeper, makers, indexer and frontend. It then runs full market lifecycles that a person also checks by clicking through the app.

## Prerequisites
CP10, CP11 and CP12 done.

## Inputs
- `scripts/integration/local-stack.py`, `audit-local-run.py`, `audit-live-run.py`, `export-local-handoff.py`, `gate-record.py`
- `oracle/services/local-integration/*`, `scripts/e2e/run.py`, `scripts/e2e/test_run.py`
- `docs/integration/E2E_TESTING.md`, `docs/integration/REAL_FACTORY_INTEGRATION.md`, `docs/runbooks/lifecycle.md`

## Tasks
1. **`solana/scripts/local_stack.py`** starts a pinned `solana-test-validator` with the programs and any cloned DEX `.so` (CP08). It then initialises `Global`, the registry, the oracle and the venue, mints test USDC, creates trust sets (local keys), lists markets (a Polymarket-referenced market fixture, plus one native market), seeds the reserve, starts every service with local keys, starts the indexer and the frontend, and writes a local manifest.
2. **Scenarios** (`--scenario`): `perp_yes`, `perp_no`, `perp_invalid`, `liquidation`, `disputed_resolution`, `native_market`, `all`. Each drives real services with fast clocks (the listing's short windows) and asserts the final state through the SDK and the indexer.
3. **`solana/scripts/audit_local_run.py`** checks after every run: atom conservation, coverage history (from indexer events), every trader claimed exactly once, no stuck journal entries, and finalized indexer rows matching chain state.
4. **Handoff export.** Port `export-local-handoff.py`.

## Deliverables
The local stack script, the scenario set, the audit script and a runbook (`docs_port/LOCAL_RUNBOOK.md`).

## Workflow tests
- `python3 solana/scripts/local_stack.py --scenario all` runs every scenario with real services, real programs and a real indexer (R11), then the audit.
- **Browser check (required), with `browser-skill`, on the running stack:**
  - Journey A.
  - Journey B: deposit, trade, close and withdraw.
  - Journey C:
    1. Watch a market move through the wind-down banners into halt.
    2. Follow the resolution story (request → assertion → dispute → arbiter → finalize) on `/resolution` and the market page.
    3. Claim the payout and check that a second claim isn't possible.
    4. Native market: split, trade YES, merge, then redeem after resolution.
  - Save screenshots and the console log to `artifacts/port/CP13/browser/`.
- **Chaos pass.** Run `all` while randomly restarting the publisher, keeper, panel runner and indexer. The audit must still pass.

## Exit criteria
- `--scenario all` → 0, and the audit → 0 (log paths recorded)
- The chaos pass → 0
- R12 Journeys A, B and C pass by hand with screenshots (or `unverified (no wallet)` for B and C, with the reason)
- Standing suite R1–R11 pass

## Don't-break rules
The local EVM stack (`scripts/integration/local-stack.py`) still runs. Do one EVM local run in this checkpoint and record it.

## Human inputs needed
The browser test wallet, as in CP12.

## Risks / notes
Make the clocks fast only through listing parameters the spec allows. Never through test-only code paths in the programs.
