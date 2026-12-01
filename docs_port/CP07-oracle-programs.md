# CP07: Oracle programs (`eros-oracle`, `eros-venue`)

## Goal
Port the resolution system to Solana:
- **`eros-oracle`** covers the registry, the resolution state machine, the bond treasury, the keeper router and the rollover batcher.
- **`eros-venue`**, an Eros-native optimistic assertion venue, replaces UMA OOv3 and the DVM.

Chainlink CRE stays for L1 resolution through its Solana Write capability. AI panel and committee results move to ed25519.

## Prerequisites
CP02 done; this can run in parallel with CP03–CP06. The engine CPI interface (`halt`, `settle`, `settle_invalid`, `sync_resolution`) comes from CP05. Until CP05 lands, use a scripted stub engine program, the equivalent of `oracle/src/testnet/ResolutionEngineStub.sol`.

## Inputs
- `oracle/src/ResolutionOracle.sol`, `MarketRegistry.sol`, `BondTreasury.sol`, `KeeperRouter.sol`, `integration/RolloverBatcher.sol`, `integration/RegistryBookRiskEngine.sol`
- `oracle/src/libraries/*` (FeedSpecLib, ClaimRenderer, BondMath, VoidBound, HostLib, SigLib), `oracle/src/types/OracleTypes.sol`, `oracle/src/interfaces/*`
- `oracle/src/venues/UmaAdapter.sol`, `oracle/src/venues/ErosSandboxOracle.sol`, `oracle/src/interfaces/IAssertionVenue.sol`, `IOptimisticOracleV3.sol`
- `oracle/src/interfaces/IReceiver.sol` (the CRE report receiver); `oracle/workflows/resolution/main.ts`, `oracle/workflows/listen/*`
- `oracle/test/*` (unit, integration, integration-uma, invariant, parity, seam, vectors), `oracle/vectors/*.json`
- `docs/spec/oracle_interface.md`, `docs_oracle/*`
- Chainlink CRE docs: "The Solana Write Capability", "Writing to Solana" (forwarder account order, `remainingAccounts`, compute config, simulation forwarder)

## Tasks
1. **Registry.** `MarketRegistry` becomes registry accounts:
   - a market-core account per market id (FeedSpec, spec hash, allow-list hosts, AI and venue config, question, rules and claim template, stored as bounded byte buffers);
   - category accounts;
   - versioned `Globals` accounts (every version is kept);
   - provider and authRef allowlists;
   - the lister and factory (= engine program) bindings.
   `create_market` CPIs into `eros-engine::create_market`, signing as the registry PDA.
2. **Resolution state machine.** Port it exactly: `initResolution`, early checks, `haltScheduled`, `requestResolution`, L1 panel result and proposal, reviewed proposals, permissionless proposals, assertion, sync, finalize, void, trust sets (create, activate, revoke workflow ids, attestors, committee members and watchdogs), watchdog heartbeats, sim mode (sim forwarder and relayers), and the one-way `lockProduction`. Engine effects go through CPI with the oracle PDA as signer.
3. **Signatures.** Replace EIP-712 digests with a domain-separated digest (program id, cluster tag, version, Borsh payload). Choose SHA-256 or keccak and record the choice in SPEC_DELTAS. Verify by introspecting the Ed25519 precompile instruction in the same transaction: check its program id, offsets, pubkey and message. Port `hashPanelResult`, `hashReviewedProposal` and the committee threshold signatures. Regenerate `oracle/vectors/*.json` equivalents under `solana/programs/eros-oracle/vectors/`, with an independent TS signer as the source of truth.
4. **CRE receiver.** Add an `on_report` instruction that matches the Keystone Forwarder's account order and report format as the CRE Solana docs describe. It checks the forwarder program, the workflow id and owner against the active trust set, and that the report's spec hash equals the registry's. Sim mode accepts the CRE CLI's simulation forwarder only while `sim_mode` is true.
5. **Bond treasury.** SPL ledgers (assertion pool, reward pool, owed balances), commit/fund/return/lose/stuck flows, dispute limits, `skim`. Timelocked withdrawals become a governance multisig and a timelock account.
6. **`eros-venue`.** `assert_outcome(req)`, liveness timer, `dispute_for(payer, disputer)` with a matching bond, `try_settle` after liveness, and an arbiter `resolve` for disputed assertions (the committee/owner multisig, as ErosSandboxOracle does now). Add `status_of`, `market_of`, `minimum_bond` and `bond_currency` views. The interface stays generic, so a third-party venue can be plugged in later.
7. **Keeper router and rollover batcher.** `finalize_many`, `assert_many` and `halt_and_request`, with batch size chosen to fit the transaction size and CU limits (from `CAPACITY.md`). Results are returned per id.
8. **Testnet helpers.** A test USDC mint authority with a faucet instruction (rate-limited), and a stub engine for isolated tests.

## Deliverables
Both programs, their IDLs, the signature vectors, the CU snapshot `solana/snapshots/oracle-cu.json`, and ported test suites (`solana/tests/eros-oracle-tests`).

## Workflow tests
- **Happy-path L1 resolution.** List the market (registry → engine CPI) → scheduled halt → `request_resolution` → a simulated CRE report via the sim forwarder → assertion → liveness passes → finalize → engine `settle` via CPI → payouts available. Run it once for YES and once for NO.
- **Disputed resolution.** An L1 assertion is disputed with a bond → the arbiter resolves against the asserter → bonds move the way `BondTreasury` rules say → the market escalates to L2 (committee reviewed proposal with ed25519 threshold signatures) → finalize.
- **Panel path.** AI panel result signed with ed25519 → accepted. Each of these is rejected: a replayed signature, a signature for another market or cluster, a signer whose attestor was revoked, a "not yet" panel result.
- **Void and INVALID.** The deadline passes with no resolution → `void_market` → the engine settles INVALID. The `minVoidSecs` bounds are respected.
- **Trust-set rotation mid-market.** Revoke a workflow id or attestor while a market is pending. Old reports are refused, and the new set works.
- **Sim-mode lockdown.** `lock_production` permanently disables the sim forwarder and sim relayers.
- **Keeper batch limits.** `finalize_many` with the maximum batch fits in one transaction. One bad id fails alone, not the whole batch.
- **Signature vectors.** The Rust verifier accepts every vector produced by the independent TS signer and rejects mutated ones (one byte flipped in the payload, the pubkey or the domain).

## Exit criteria
- `cd solana && anchor build && cargo test -p eros-oracle-tests` → 0
- CRE sim: run the real CRE CLI simulation (`cre workflow simulate …`) with Solana write to a local validator, and see the report accepted. If the CLI isn't available, mark this `unverified`.
- `oracle-cu.json` committed
- Standing suite R1–R9 and R12 Journey A pass

## Don't-break rules
`oracle/src` and its services stay untouched; they run the live EVM product. All new code lives under `solana/`.

## Human inputs needed
- Approval of SD for UMA → `eros-venue` (the arbiter trust model).
- A CRE account and workflow owner key (for real, not simulated, runs from CP14).
- The arbiter/committee multisig members for devnet.

## Risks / notes
CRE on Solana is write-only for now: no Solana log trigger and no reads. The listener (CP10) must therefore pass the FeedSpec and request into the workflow, and `on_report` must re-verify all of it on-chain. Never trust data that only the off-chain side has checked.
