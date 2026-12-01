# CP01: Inventory and EVM → Solana mapping

## Goal
Produce two complete reference documents that every later checkpoint builds against:
- `MAPPING.md`, which says where every piece of EVM behaviour goes on Solana;
- `SPEC_DELTAS.md`, which lists every place the chain forces a different mechanism, with the economics unchanged.

## Prerequisites
CP00 done.

## Inputs
- Engine: `contracts/src/**` (Book, engine, risk, math, pricing, settlement, vaults, factory, native, lens, interfaces)
- Oracle: `oracle/src/**` (ResolutionOracle, MarketRegistry, BondTreasury, KeeperRouter, integration/RolloverBatcher, venues/UmaAdapter + ErosSandboxOracle, native, libraries, testnet)
- Specs: `docs/spec/risk_spec.md`, `docs/spec/book_interface.md`, `docs/spec/oracle_interface.md`, `docs/spec/implementation_plan.md`
- Off-chain consumers: `frontend/src/abi`, `oracle/packages/oracle-sdk/src`, `packages/risk-sdk/src`, `oracle/indexer/config.yaml`, `oracle/indexer/schema.graphql`

## Tasks
1. **Contract inventory.** For every contract, abstract contract and library, record its lines of code, its state, its external/public functions, its events and errors, and who may call each function.
2. **`MAPPING.md`.** Fill in one table per contract with these columns:

   | EVM item | Solana target (program · account · instruction/event/error) | Signer/authority | Accounts touched | Notes |

   It must cover:
   - **Per-market engine** (`BookRiskEngine` with all its abstract bases). Its target is the `eros-engine` program with per-market accounts:
     - `Market` holds the header, risk globals, pricing state and settlement state.
     - `Book` holds the zero-copy CLOB.
     - `TraderTable` holds up to 1024 zero-copy trader rows.
     - `TraderIndex` is a PDA (market, owner) that stores the trader id.
     - Vault PDAs come with SPL token accounts.
   - **Factory.** `MarketFactory`, `EngineCodeStore` and `EngineCodeParts` become the single deployed program plus a `create_market` instruction. Keep the listing-hash check. Record the program's verifiable-build hash in place of `creationCodeHash` and `codehash`.
   - **Vaults.** `CollateralVault`, `ReserveVault` and `BackstopPool` become PDA-owned token accounts with their ledgers. ERC-20 `transferFrom` becomes SPL `transfer_checked` signed by the user.
   - **Views** become plain account reads decoded by generated clients. Views that compute something (`previewAccount`, `accountRiskView`, `marketRiskView`, `leverageCaps`, `MarginLens`) become `view_*` instructions run through `simulateTransaction` that return data, plus a TS port of the same math for UI previews. The TS port must be checked against the same vectors.
   - **Oracle.** Every `IResolutionOracle`, `IMarketRegistry`, `IBondTreasury` and `IKeeperRouter` function, `IReceiver.onReport` (CRE), `IAssertionVenue` (UMA adapter → `eros-venue`), plus the native contracts.
   - **Events.** Every event becomes an Anchor event emitted with `emit_cpi!`, because plain logs can be truncated. The indexer and services depend on these.
3. **`SPEC_DELTAS.md`.** Give each delta an ID (`SD-01` …) with these fields: EVM behaviour, Solana behaviour, reason, alternatives, chosen conservative option, affected spec section, tests that cover it, and the human approval needed (yes/no). At minimum it covers:
   - `block.number` → slot: order `expiryBlock`, same-block sample guard, `maxLiqLotsPerBlock`.
   - `block.timestamp` → `Clock::unix_timestamp`. Write down its drift properties and the guard: the time never moves backwards inside the program, and economic time is clamped the way the spec requires.
   - MIP-8 "never return to zero" storage tricks are dropped. Account-sized fixed capacities replace them, with each capacity chosen and justified.
   - The 128 KiB code limit and EngineCodeStore are no longer needed. Note the program-size and upgrade-authority policy.
   - Gas becomes compute units. There is a per-transaction cap. Watch the matching loop and `maxFills`, the heap frame and the 4 KiB stack frame.
   - Transaction size is 1232 bytes. Clients use address lookup tables, and batch sizes for the keeper router and payout chunks are derived from this limit.
   - The reentrancy `lock` becomes Solana's CPI reentrancy rules. Note any remaining same-instruction ordering hazards.
   - `msg.sender` becomes an explicit signer, and allowlists become signer-pubkey checks.
   - EIP-712 + ECDSA (price observations, panel results, reviewed proposals, committee signatures) becomes ed25519 over a domain-separated digest. The digest is built from the program id, cluster, version and Borsh-encoded payload, and checked with Ed25519-precompile introspection.
   - UMA OOv3 + DVM becomes `eros-venue` with an arbiter multisig. This is a **trust-model change** and needs human approval.
   - CRE: the EVM forwarder becomes the Keystone Forwarder program on Solana. No log trigger exists, so the listener feeds the workflow.
   - Kuru becomes a Solana DEX (CP08).
   - Integer width: keep 256-bit types for exact parity. Note `CASH_Q_BOUND = 2^180` and that any narrowing needs approval.
4. **Capacity and budget estimates.** Estimate account sizes (book levels + order slab, 1024-row trader table, observation store) and their rent. Estimate CU per instruction, comparing gas from `contracts/snapshots/BookGas.json` and `oracle/deployments/gas.json` against the Solana CU cap. Flag every instruction that might not fit in one transaction and propose how to bound it: chunked instructions with resumable cursors, the pattern the engine already uses for payout and snapshot preparation.

## Deliverables
`docs_port/MAPPING.md`, `docs_port/SPEC_DELTAS.md` and `docs_port/CAPACITY.md`, committed.

## Workflow tests
- **Coverage check script** (`solana/scripts/check_mapping.py`). It parses every external/public function, event and error from `contracts/src` and `oracle/src` (via `forge inspect … abi`) and fails if any of them is missing from `MAPPING.md`. It runs in CI from now on, so later checkpoints can't drop behaviour silently.
- **Delta cross-reference check.** Every `SD-xx` must name at least one test ID. The check fails while any of those tests doesn't exist; it is allowed to fail until the checkpoint that owns the test, and must pass by CP15.

## Exit criteria
- `python3 solana/scripts/check_mapping.py` → 0
- The standing suite R1–R4 and R12 Journey A pass (EVM unchanged)

## Don't-break rules
Documentation and scripts only. No program code yet.

## Human inputs needed
Approval or rejection of each delta marked "human approval needed": at minimum the UMA → `eros-venue` trust change and any capacity choice that limits users (orders per book, traders per market).

## Risks / notes
The engine is one large contract built from many abstract bases. Map behaviour by module (`risk/*.sol`), not by inheritance chain, so CP04 can port it module by module.
