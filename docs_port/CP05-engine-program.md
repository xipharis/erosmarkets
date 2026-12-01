# CP05: Engine program (`eros-engine`, Anchor)

## Goal
Wrap `eros-book` and `eros-risk` in an Anchor program. One deployed program serves every market; each market is a set of accounts. The program handles token custody, signers and authorities, events, compute budget and transaction-size limits.

## Prerequisites
CP04 done. `CAPACITY.md` has CU and account-size estimates.

## Inputs
- `docs_port/MAPPING.md` (engine, vault and factory sections), `docs_port/SPEC_DELTAS.md`, `docs_port/CAPACITY.md`
- `contracts/src/factory/MarketFactory.sol`, `contracts/src/vaults/*`, `contracts/src/interfaces/IMarketConfig.sol`, `IAccountingPort.sol`, `IResolutionIngress.sol`, `IPriceSource.sol`
- `contracts/script/DeployTestnetRiskBook.s.sol`, `contracts/script/ExerciseTestnetRiskBook.s.sol` (operational flows to reproduce)

## Tasks
1. **Accounts** (PDA seeds written in `MAPPING.md`):
   - `Global`: governance, collateral mint, treasury, oracle program id, version.
   - `Market` (zero-copy): listing, listing hash, risk globals, stage, pricing, settlement.
   - `Book` (zero-copy) and `TraderTable` (zero-copy, 1024 rows).
   - `TraderIndex` PDA (market, owner) holding the trader id.
   - Collateral vault (one per `Global`), plus per-market reserve vault, backstop, claim escrow and fee ledgers, each with SPL token accounts owned by PDAs.
   - Large accounts are created by the client with `SystemProgram.createAccount` (up to 10 MB) in the same transaction as `init_market_accounts`, which uses `#[account(zero)]`. Check the owner, size and discriminator of every one.
2. **Instructions.** Map every external function in `MAPPING.md`:
   - Factory: `create_market` (replaces deployMarket; registry-only via the oracle program's PDA signer or the configured lister; checks the listing hash).
   - Activation and calibration: `activate_market`, `activate_pricing`, `stage_risk_params`, `warmup_index`.
   - Vaults: `deposit`, `withdraw`, `allocate`, `release`.
   - Trading: `place_order`, `cancel`, `cancel_all`, `request_reduce_only`, `clear_reduce_only`.
   - Keeper paths: `touch`, `samplePerp` / `bookDepth` capture, `submit_observation` (ed25519 introspection), rollover/floor/halt sweeps with cursors, `liquidate`, `merge`/takeover, `prepare_snapshot_chunk`, `prepare_payout_chunk`.
   - Oracle-only: `halt`, `settle`, `settle_invalid`, `sync_resolution`. Each checks that the oracle program's PDA signed via CPI.
   - Claims and redemption: `claim_trader`, `claim`, `redeem_reserve`, `withdraw_fees`, `withdraw_keeper`, `withdraw_treasury`.
   - Views: `view_*` instructions that return data via `set_return_data`.
3. **Account checks on every instruction.** Owner, signer, PDA seeds and bump, `has_one` relations, mint and decimals, no duplicate mutable accounts, and validation of remaining accounts. Deny by default.
4. **Effects.** Run the `Env` effects that `eros-risk` recorded, as SPL `transfer_checked` CPIs signed by the vault PDAs, only after the state update succeeded.
5. **Events.** `emit_cpi!` for every event in `MAPPING.md`, with names and fields kept, and addresses as Pubkeys.
6. **Compute.** Measure every instruction's CU. Place-order matching runs at `maxFills` = the current default (8) with worst-case makers. If any instruction is over budget, first optimise (zero-copy, no heap allocation, fewer 256-bit operations). Only then propose a lower default as a spec delta. Clients set ComputeBudget limits and priority fees, and request a larger heap frame where it's needed.
7. **Upgrade policy.** Upgradeable on devnet, with the authority recorded. `SPEC_DELTAS.md` describes how this replaces the immutable code-hash guarantees.

## Deliverables
`solana/programs/eros-engine`, its IDL, `CAPACITY.md` updated with measured CU per instruction, and a CU snapshot file `solana/snapshots/engine-cu.json`.

## Workflow tests
These run under LiteSVM, and the full suite is CP06. This checkpoint needs:
- **Market bootstrap journey.** Init global → create market (listing-hash check) → create large accounts → seed reserve → activate. Every wrong-authority, wrong-PDA, wrong-mint and re-initialisation attempt must fail with the expected error.
- **Trader money journey.** Deposit → allocate → rest a quote → get filled by a taker → cancel the remainder → release → withdraw. SPL balances and engine ledgers agree after every step. Atom totals across vault, reserve, fees and users stay constant.
- **Account-substitution attacks.** For every instruction, a table of malicious account swaps: another market's book, a fake vault, a user token account with the wrong mint, the same account passed twice, an unsigned owner. All must fail. Generate the table from the IDL so new instructions are covered automatically.
- **Worst-case CU.** A book shaped so that `place_order` examines `maxFills` makers with failing checks and self-trades in front. It must finish under the configured CU limit, and the result is written to the snapshot.

## Exit criteria
- `cd solana && anchor build` → 0, program size recorded
- `cargo test -p eros-engine-tests` (bootstrap, money journey, substitution table, worst-case CU) → 0
- `solana/snapshots/engine-cu.json` committed, with every instruction under its configured limit
- Standing suite R1–R7 and R12 Journey A pass

## Don't-break rules
No economics live in the program layer. It only does account plumbing around `eros-risk`. If you feel the need to change `eros-risk` here, reopen CP04 tests first.

## Human inputs needed
Approval of any spec delta raised by the CU measurement, such as the `maxFills` default.

## Risks / notes
Every trade write-locks the market's accounts, so trades on one market run one after another, as on EVM. Batch keeper work so it doesn't starve traders. Plain log events can be truncated, which is why `emit_cpi!` is required.
