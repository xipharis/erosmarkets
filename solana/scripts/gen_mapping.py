#!/usr/bin/env python3
"""Generate docs_port/MAPPING.md from the compiled EVM ABIs and the curated rules below (CP01).

Usage (from the repo root, after `forge build` in contracts/ and oracle/):
    python3 solana/scripts/gen_mapping.py            # rewrite docs_port/MAPPING.md
    python3 solana/scripts/gen_mapping.py --stdout   # print instead

Every state-changing function and every constructor MUST have an explicit rule in MUTATING or
CTORS; a missing rule is an error, so new EVM behaviour can't slip through unmapped. Views,
events and errors fall back to the documented convention (overview §5) unless a rule says otherwise.
"""
from __future__ import annotations

import glob
import json
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
OVERVIEW = ROOT / "docs_port" / "mapping" / "overview.md"
TARGET = ROOT / "docs_port" / "MAPPING.md"
PROJECTS = ("contracts", "oracle")


# --------------------------------------------------------------------------- contract → program

# contract: (program, default account for no-argument reads, default for owner/address-keyed reads)
CONTRACTS = {
    "BookRiskEngine": ("eros-engine", "`Market`", "`TraderTable` row via `TraderIndex(market, owner)`"),
    "RegistryBookRiskEngine": ("eros-engine", "`Market`", "`TraderTable` row via `TraderIndex(market, owner)`"),
    "CollateralVault": ("eros-engine", "`CollateralVault`", "`VaultAccount(owner)`"),
    "ReserveVault": ("eros-engine", "`ReserveVault` (totals)", "`ReserveVault` holder row (SD-23)"),
    "BackstopPool": ("eros-engine", "`Global` / `BackstopPool`", "`BackstopLedger(market)` (per-market earmark)"),
    "MarketFactory": ("eros-engine", "`Global`", "`Market` PDA `[\"market\", id]`"),
    "EngineCodeStore": ("eros-engine", "n/a", "n/a"),
    "MarginLens": ("SDK", "n/a", "n/a"),
    "NativeOutcomeVault": ("eros-native", "`OutcomeVault`", "SPL token balances"),
    "OutcomeToken": ("SPL Token", "SPL mint", "SPL token account"),
    "ResolutionOracle": ("eros-oracle", "`OracleConfig`", "`Resolution(market_id)`"),
    "MarketRegistry": ("eros-oracle", "`OracleConfig`", "`MarketCore(market_id)`"),
    "BondTreasury": ("eros-oracle", "`Treasury`", "`Treasury` ledgers / `Owed(proposer)`"),
    "KeeperRouter": ("eros-keeper-client", "n/a", "n/a"),
    "RolloverBatcher": ("eros-engine", "n/a", "n/a"),
    "UmaAdapter": ("eros-venue", "`VenueConfig`", "`Assertion`"),
    "ErosSandboxOracle": ("eros-venue", "`VenueConfig`", "`Assertion`"),
    "SpotMarketFactory": ("eros-native", "`NativeConfig`", "`SpotAnchor(market_id)`"),
    "SpotResolutionAnchor": ("eros-native", "`SpotAnchor`", "`SpotAnchor`"),
    "ResolutionEngineStub": ("test stub", "stub state", "stub state"),
    "StubMarketFactory": ("test stub", "stub state", "stub state"),
    "TestUSDC": ("SPL Token + eros-oracle `faucet`", "SPL mint", "SPL token account"),
}
# Libraries contribute only errors; their errors go to the program that uses them.
LIBRARY_PROGRAM = {
    "contracts": "eros-engine (via eros-math / eros-book / eros-risk)",
    "oracle": "eros-oracle",
}
ENGINE_ALIAS = {"RegistryBookRiskEngine": "BookRiskEngine"}

# Notes on read rows (CP12: where the frontend's TypeScript port lives and what it is tested against).
READ_NOTES = {
    ("MarketRegistry", "getQuestion"): 'CP12: `decodeMarketListingText` (`@eros/solana-clients/layouts`); offsets from `client_layouts.rs` (`oracleListingText`)',
    ("MarketRegistry", "getRules"): 'CP12: as getQuestion',
    ("ResolutionOracle", "bondFor"): 'CP12: `bondFor` (`@eros/solana-clients/oracle-views`), vectors `oracle/vectors/bond.json`. Was listed as ported at CP09 but had no TypeScript port until CP12',
    ("ResolutionOracle", "livenessFor"): 'CP12: `livenessFor` / `isWatchdogFresh` (`oracle-views`). Was listed as ported at CP09 but had no TypeScript port until CP12',
    ("ResolutionOracle", "renderClaim"): 'CP12: `renderClaim` / `claimFor` (`oracle-views`), all 27 vectors pass; `{{CHAIN_ID}}` / `{{ORACLE}}` per SD-26. Was listed as ported at CP09 but had no TypeScript port until CP12',
}

# --------------------------------------------------------------------------- explicit rules

# (contract, function) -> (Solana target, signer / authority, notes)
MUTATING: dict[tuple[str, str], tuple[str, str, str]] = {
    # ---- engine: trading
    ("BookRiskEngine", "placeOrder"): ("`eros-engine::place_order`", "trader", "Matching bounded by `maxFills`; CU worst case measured in CP05 (SD-03)."),
    ("BookRiskEngine", "batch"): ("`eros-engine::batch`", "trader", "Cancels + places in one ix; size bounded by `maxBatchActions` and the 1232-byte tx (SD-14)."),
    ("BookRiskEngine", "cancel"): ("`eros-engine::cancel`", "order owner", ""),
    ("BookRiskEngine", "cancelAll"): ("`eros-engine::cancel_all`", "trader", "Epoch bump; dead orders stay until reached (same as EVM)."),
    ("BookRiskEngine", "release"): ("`eros-engine::release`", "trader", "Market allocation → `VaultAccount.free_atoms` in the same ix (old `CollateralVault.release` callback inlined, SD-09)."),
    # ---- engine: governance / monitor
    ("BookRiskEngine", "activateMarket"): ("`eros-engine::activate_market`", "`Global.governance`", "Requires a reserve seed when cap > 1x (unchanged)."),
    ("BookRiskEngine", "stageRiskParams"): ("`eros-engine::write_params` (chunks) + `eros-engine::stage_risk_params`", "the listing governance", "The profile does not fit one transaction (SD-22)."),
    ("BookRiskEngine", "requestReduceOnly"): ("`eros-engine::request_reduce_only`", "`listing.monitor`", ""),
    ("BookRiskEngine", "clearReduceOnly"): ("`eros-engine::clear_reduce_only`", "`listing.monitor`", ""),
    ("BookRiskEngine", "raiseHazards"): ("`eros-engine::raise_hazards`", "`listing.monitor`", ""),
    # ---- engine: pricing
    ("BookRiskEngine", "submitObservation"): ("`eros-engine::submit_observation`", "any relayer; source key signs via Ed25519 precompile", "EIP-712 + ECDSA → ed25519 domain digest (SD-08)."),
    ("BookRiskEngine", "activatePricing"): ("`eros-engine::activate_pricing`", "permissionless", "Same-block guard → same-slot guard (SD-01)."),
    ("BookRiskEngine", "samplePerp"): ("`eros-engine::sample_perp`", "permissionless keeper", "Same-block guard → same-slot guard (SD-01)."),
    # ---- engine: keeper work (chunked, cursors)
    ("BookRiskEngine", "liquidate"): ("`eros-engine::liquidate`", "permissionless keeper", "`maxExaminations` bounded by CU; lots per block → per slot (SD-01, SD-03)."),
    ("BookRiskEngine", "beginRollover"): ("`eros-engine::begin_rollover`", "permissionless keeper", ""),
    ("BookRiskEngine", "rollPage"): ("`eros-engine::roll_page`", "permissionless keeper", "`maxAccounts` chunk sized to CU (SD-03)."),
    ("BookRiskEngine", "finishRollover"): ("`eros-engine::finish_rollover`", "permissionless keeper", ""),
    ("BookRiskEngine", "floorSweep"): ("`eros-engine::floor_sweep`", "permissionless keeper", "Chunked by `maxAccounts` (SD-03)."),
    ("BookRiskEngine", "captureInvalidPrice"): ("`eros-engine::capture_invalid_price`", "permissionless", ""),
    ("BookRiskEngine", "prepareSnapshotChunk"): ("`eros-engine::prepare_snapshot_chunk`", "permissionless keeper", "Chunked (SD-03)."),
    ("BookRiskEngine", "preparePayoutChunk"): ("`eros-engine::prepare_payout_chunk`", "permissionless keeper", "Chunked (SD-03)."),
    ("BookRiskEngine", "finishPreparation"): ("`eros-engine::finish_preparation`", "permissionless keeper", ""),
    ("BookRiskEngine", "selectConversionMode"): ("`eros-engine::select_conversion_mode`", "permissionless (state-gated)", ""),
    # ---- engine: resolution authority
    ("BookRiskEngine", "halt"): ("`eros-engine::halt`", "eros-oracle `resolution_signer` PDA (CPI)", ""),
    ("BookRiskEngine", "materializeScheduledHalt"): ("`eros-engine::materialize_scheduled_halt`", "eros-oracle `resolution_signer` PDA (CPI)", ""),
    ("BookRiskEngine", "settle"): ("`eros-engine::settle`", "eros-oracle `resolution_signer` PDA (CPI)", ""),
    ("BookRiskEngine", "settleInvalid"): ("`eros-engine::settle_invalid`", "eros-oracle `resolution_signer` PDA (CPI)", ""),
    # ---- engine: claims and withdrawals
    ("BookRiskEngine", "claimTrader"): ("`eros-engine::claim_trader`", "permissionless (pays the owner)", "`BadState` while claims are closed, as on EVM."),
    ("BookRiskEngine", "redeemReserve"): ("`eros-engine::redeem_reserve`", "permissionless (pays the owner)", "The owner is an unsigned key matched against the `ReserveVault` holder rows; the escrow is always the owner's (owner decision D3)."),
    ("BookRiskEngine", "withdrawKeeper"): ("`eros-engine::withdraw_keeper`", "keeper", ""),
    ("BookRiskEngine", "withdrawTreasury"): ("`eros-engine::withdraw_treasury`", "permissionless (pays `Global.treasury`)", ""),
    # ---- engine: vault callbacks (inlined)
    ("BookRiskEngine", "onAllocate"): ("internal (part of `eros-engine::allocate`)", "n/a", "Vault→engine callback disappears; one program owns both ledgers (SD-09)."),
    ("BookRiskEngine", "onReserveAllocate"): ("internal (part of `eros-engine::allocate` with `reserve = true`)", "n/a", "SD-09."),
    ("BookRiskEngine", "onCashClaim"): ("internal (part of `eros-engine::claim`)", "n/a", "SD-09."),
    # ---- collateral vault
    ("CollateralVault", "deposit"): ("`eros-engine::deposit`", "owner", "SPL `transfer_checked` user → collateral token account; creates `VaultAccount`."),
    ("CollateralVault", "withdraw"): ("`eros-engine::withdraw`", "owner", "SPL `transfer_checked` signed by the `CollateralVault` PDA."),
    ("CollateralVault", "allocate"): ("`eros-engine::allocate` (`reserve = false`) / `eros-engine::allocate_reserve` (`reserve = true`)", "owner", "Also runs the engine side (`onAllocate`/`onReserveAllocate`) in the same ix; `allocate` creates `TraderIndex` and grows the trader table (SD-09, SD-23)."),
    ("CollateralVault", "claim"): ("`eros-engine::claim`", "permissionless (pays the owner)", "Runs `onCashClaim` inline (SD-09); `Unauthorized` while claims are closed, as on EVM (owner decision D2)."),
    ("CollateralVault", "withdrawFees"): ("`eros-engine::withdraw_fees`", "fee owner", ""),
    ("CollateralVault", "registerEngine"): ("internal (part of `eros-engine::create_market`)", "n/a", "A market exists iff its `Market` PDA exists."),
    ("CollateralVault", "release"): ("internal (engine-only)", "n/a", "SD-09."),
    ("CollateralVault", "escrow"): ("internal (engine-only)", "n/a", "SD-09."),
    ("CollateralVault", "addBackingFromEngine"): ("internal (engine-only)", "n/a", "SD-09."),
    ("CollateralVault", "assignKeeperFee"): ("internal (engine-only)", "n/a", "SD-09."),
    ("CollateralVault", "reclassifyFees"): ("internal (engine-only)", "n/a", "SD-09."),
    # ---- reserve vault / backstop
    ("ReserveVault", "notice"): ("`eros-engine::reserve_notice`", "reserve holder", ""),
    ("ReserveVault", "mintSeed"): ("internal (engine-only)", "n/a", "SD-09."),
    ("ReserveVault", "activate"): ("internal (engine-only)", "n/a", "SD-09."),
    ("ReserveVault", "prepare"): ("internal (engine-only)", "n/a", "SD-09."),
    ("ReserveVault", "finish"): ("internal (engine-only)", "n/a", "SD-09."),
    ("ReserveVault", "consume"): ("internal (engine-only)", "n/a", "SD-09."),
    ("BackstopPool", "fund"): ("`eros-engine::backstop_fund`", "`Global.backstop_allocator`", ""),
    ("BackstopPool", "draw"): ("internal (engine-only)", "n/a", "SD-09."),
    # ---- factory / rollover batcher
    ("MarketFactory", "deployMarket"): ("`eros-engine::create_market`", "eros-oracle `registry_signer` PDA (CPI)", "Listing-hash check kept; `CREATE` → PDA + client-created zero-copy accounts (SD-04, SD-05); only the recorded creator may bind them in `init_market_accounts`. CREATED cleanup is registry-only, via oracle governance `abandon_listing` (SD-23)."),
    ("RolloverBatcher", "rollover"): ("`eros-engine::roll_pages`", "permissionless keeper", "Same expectation guards (epoch, work, cursor), `max_pages` bounded by CU."),
    # ---- native
    ("NativeOutcomeVault", "bindMarket"): ("`eros-native::bind_market`", "permissionless", "Checks all eight bindings against read-only oracle MarketCore and LIVE engine Market or SpotAnchor (SD-36)."),
    ("NativeOutcomeVault", "split"): ("`eros-native::split`", "owner", "Collateral in; YES+NO SPL minted by the vault PDA."),
    ("NativeOutcomeVault", "merge"): ("`eros-native::merge`", "owner", "YES+NO burned; collateral out."),
    ("NativeOutcomeVault", "redeem"): ("`eros-native::redeem`", "owner", "Floor of the combined YES/NO value; six-decimal atoms. SD-33/34."),
    ("NativeOutcomeVault", "syncResolution"): ("`eros-native::sync_resolution`", "permissionless", "Read-only engine Market or SpotAnchor finality; INVALID waits for the engine price, or uses the spot anchor's 0.5 WAD."),
    ("OutcomeToken", "mint"): ("SPL `mint_to` signed by the `OutcomeVault` PDA (inside `split`)", "n/a", ""),
    ("OutcomeToken", "burn"): ("SPL `burn` (inside `merge` / `redeem`, or holder self-burn)", "token owner", "Self-burn forfeits redemption; excess collateral stays locked (SD-34)."),
    ("OutcomeToken", "transfer"): ("SPL Token `transfer_checked`", "token owner", "No custom code."),
    ("OutcomeToken", "transferFrom"): ("SPL Token `transfer_checked` by a delegate", "delegate", "No custom code."),
    ("OutcomeToken", "approve"): ("SPL Token `approve`", "token owner", "No custom code."),
    ("OutcomeToken", "permit"): ("dropped", "n/a", "EIP-2612 has no Solana equivalent; the owner signs directly (SD-13)."),
    ("SpotMarketFactory", "deployMarket"): ("`eros-native::create_spot_market`", "eros-oracle `registry_signer` PDA (CPI)", "Creates the SpotAnchor. Client creates real OpenBook markets; governance pins their verified addresses using register_dex_markets (SD-12/35/37)."),
    ("SpotResolutionAnchor", "initialize"): ("internal (part of `create_spot_market`)", "n/a", ""),
    ("SpotResolutionAnchor", "halt"): ("`eros-native::halt`", "eros-oracle `resolution_signer` PDA (CPI)", ""),
    ("SpotResolutionAnchor", "materializeScheduledHalt"): ("`eros-native::materialize_scheduled_halt`", "permissionless at scheduled T", "Returns typed HaltView; no event emitter."),
    ("SpotResolutionAnchor", "settle"): ("`eros-native::settle`", "eros-oracle `resolution_signer` PDA (CPI)", ""),
    ("SpotResolutionAnchor", "settleInvalid"): ("`eros-native::settle_invalid`", "eros-oracle `resolution_signer` PDA (CPI)", ""),
    # ---- oracle: registry
    ("MarketRegistry", "createMarket"): ("`eros-oracle::create_market` (after `stage_listing_chunk` uploads)", "`OracleConfig.lister`", "Listing text exceeds one tx; staged into `MarketText` (SD-15). CPIs `eros-engine::create_market` for perps or `eros-native::create_spot_market` for spot (trailing native event authority; SD-36). Governance `abandon_listing` atomically resets a CREATED listing, retaining the shared Group (SD-23)."),
    ("MarketRegistry", "setAuthRef"): ("`eros-oracle::set_auth_ref`", "governance", ""),
    ("MarketRegistry", "setCategory"): ("`eros-oracle::set_category`", "governance", ""),
    ("MarketRegistry", "setFactory"): ("`eros-oracle::set_factory`", "governance", "Factory = an allowed engine program id."),
    ("MarketRegistry", "setGlobals"): ("`eros-oracle::set_globals`", "governance", "Every version kept as its own `Globals` PDA."),
    ("MarketRegistry", "setLister"): ("`eros-oracle::set_lister`", "governance", ""),
    ("MarketRegistry", "setProvider"): ("`eros-oracle::set_provider`", "governance", "Host string → PDA seeded by its keccak256 (SD-25)."),
    # ---- oracle: resolution
    ("ResolutionOracle", "initResolution"): ("internal (part of `eros-oracle::create_market`)", "n/a", "Registry and oracle share a program."),
    ("ResolutionOracle", "requestEarlyCheck"): ("`eros-oracle::request_early_check`", "`MarketCore.monitor`", ""),
    ("ResolutionOracle", "expireEarly"): ("`eros-oracle::expire_early`", "permissionless", ""),
    ("ResolutionOracle", "haltScheduled"): ("`eros-oracle::halt_scheduled`", "permissionless", "CPIs the engine halt as `resolution_signer`."),
    ("ResolutionOracle", "requestResolution"): ("`eros-oracle::request_resolution`", "permissionless", "Emits `ResolutionRequested` for the CRE listener."),
    ("ResolutionOracle", "escalateToL2"): ("`eros-oracle::escalate_to_l2`", "permissionless", ""),
    ("ResolutionOracle", "openAfterDeadline"): ("`eros-oracle::open_after_deadline`", "permissionless", ""),
    ("ResolutionOracle", "onReport"): ("`eros-oracle::on_report`", "Keystone Forwarder `forwarder_authority` PDA (CPI)", "Pinned forwarder program/state and signer PDA; 64-byte metadata binds workflow ID, owner and optional name (SD-10)."),
    ("ResolutionOracle", "submitPanelResult"): ("`eros-oracle::submit_panel_result`", "any relayer; attestor signs via Ed25519 precompile", "SD-08."),
    ("ResolutionOracle", "submitPanelProposal"): ("`eros-oracle::submit_panel_proposal`", "any relayer; attestor signs via Ed25519 precompile", "SD-08."),
    ("ResolutionOracle", "submitReviewedProposal"): ("`eros-oracle::submit_reviewed_proposal`", "any relayer; committee threshold signs via Ed25519 precompile", "SD-08; at most six signatures, using an address lookup table and compact evidence URI (SD-14, SD-30)."),
    ("ResolutionOracle", "proposePermissionless"): ("`eros-oracle::propose_permissionless`", "proposer (posts bond)", ""),
    ("ResolutionOracle", "assertProposal"): ("`eros-oracle::assert_proposal`", "permissionless", "CPIs `eros-venue::assert_outcome`; bond funded from the treasury ledger."),
    ("ResolutionOracle", "syncAssertion"): ("`eros-oracle::sync_assertion`", "permissionless", "Pulls the venue `Assertion` account (SD-11)."),
    ("ResolutionOracle", "finalizeMarket"): ("`eros-oracle::finalize_market`", "permissionless", "CPIs `settle` / `settle_invalid` as `resolution_signer`."),
    ("ResolutionOracle", "voidMarket"): ("`eros-oracle::void_market`", "permissionless", ""),
    ("ResolutionOracle", "watchdogHeartbeat"): ("`eros-oracle::watchdog_heartbeat`", "watchdog key", ""),
    ("ResolutionOracle", "createTrustSet"): ("`eros-oracle::create_trust_set`", "governance", "Keys are ed25519 pubkeys (SD-08), at most 16 members (SD-27) and threshold at most six (SD-30)."),
    ("ResolutionOracle", "activateTrustSet"): ("`eros-oracle::activate_trust_set`", "governance", ""),
    ("ResolutionOracle", "setSimForwarder"): ("`eros-oracle::set_sim_forwarder`", "governance", "Mock forwarder program + state (CRE simulation)."),
    ("ResolutionOracle", "setSimRelayer"): ("`eros-oracle::set_sim_relayer`", "governance", "`tx.origin` check → relayer must be a tx signer."),
    ("ResolutionOracle", "lockProduction"): ("`eros-oracle::lock_production`", "governance", "One-way, as on EVM."),
    ("ResolutionOracle", "revokeWorkflowId"): ("`eros-oracle::revoke_workflow_id`", "guardian", ""),
    ("ResolutionOracle", "revokeAttestor"): ("`eros-oracle::revoke_attestor`", "guardian", ""),
    ("ResolutionOracle", "revokeCommitteeMember"): ("`eros-oracle::revoke_committee_member`", "guardian", ""),
    ("ResolutionOracle", "revokeWatchdog"): ("`eros-oracle::revoke_watchdog`", "guardian", ""),
    # ---- oracle: treasury
    ("BondTreasury", "deposit"): ("`eros-oracle::deposit`", "anyone", ""),
    ("BondTreasury", "withdraw"): ("`eros-oracle::withdraw`", "configured governance signer", "SD-31: timelock-controlled multisig; controller, threshold and delay verified at CP14."),
    ("BondTreasury", "setLimits"): ("`eros-oracle::set_limits`", "configured governance signer", "SD-31: the same verified timelock-controlled multisig as withdrawals."),
    ("BondTreasury", "skim"): ("`eros-oracle::skim`", "permissionless", ""),
    ("BondTreasury", "claimOwed"): ("`eros-oracle::claim_owed`", "proposer", ""),
    ("BondTreasury", "closeDispute"): ("`eros-oracle::close_dispute`", "permissionless", ""),
    ("BondTreasury", "disputeViaVenue"): ("`eros-oracle::dispute_via_venue`", "the market's watchdog", "CPIs `eros-venue::dispute` as the treasury PDA."),
    ("BondTreasury", "commitListing"): ("internal (part of `eros-oracle::create_market`)", "n/a", "Same program."),
    ("BondTreasury", "fundAssertion"): ("internal (part of `assert_proposal`)", "n/a", ""),
    ("BondTreasury", "onBondReturned"): ("internal (part of `finalize_market` / `void_market`)", "n/a", ""),
    ("BondTreasury", "onBondLost"): ("internal (part of `finalize_market` / `void_market`)", "n/a", ""),
    ("BondTreasury", "markStuck"): ("internal (oracle-only)", "n/a", ""),
    ("BondTreasury", "payProposerReward"): ("internal (part of `finalize_market`)", "n/a", ""),
    ("BondTreasury", "releaseListing"): ("internal (part of `finalize_market` / `void_market` / `abandon_listing`)", "n/a", "Abandon releases only a CREATED listing (SD-23)."),
    # ---- oracle: keeper router
    ("KeeperRouter", "assertMany"): ("`eros-keeper-client::assert_many`", "permissionless keeper", "One signed, confirmed transaction per id; results preserve input order (SD-14)."),
    ("KeeperRouter", "finalizeMany"): ("`eros-keeper-client::finalize_many`", "permissionless keeper", "Independent transactions isolate failed CPIs; per-id status and reverted flag (SD-14)."),
    ("KeeperRouter", "haltAndRequest"): ("`eros-keeper-client::halt_and_request`", "permissionless keeper", "Separate halt and request transactions retain a successful halt if the request fails (SD-14)."),
    # ---- venue
    ("UmaAdapter", "assertOutcome"): ("`eros-venue::assert_outcome`", "eros-oracle PDA (CPI)", "Replaces UMA OOv3 `assertTruth` (SD-11)."),
    ("UmaAdapter", "disputeFor"): ("`eros-venue::dispute`", "eros-oracle treasury PDA (CPI)", "SD-11."),
    ("UmaAdapter", "trySettle"): ("`eros-venue::try_settle`", "permissionless (also oracle CPI)", "SD-11, SD-11a."),
    ("UmaAdapter", "assertionResolvedCallback"): ("dropped (pull model)", "n/a", "`sync_assertion` reads the `Assertion` account (SD-11)."),
    ("UmaAdapter", "assertionDisputedCallback"): ("dropped (pull model)", "n/a", "SD-11."),
    ("ErosSandboxOracle", "pushPriceByRequestId"): ("`eros-venue::arbiter_resolve`", "`VenueConfig.arbiter`", "The arbiter decides a disputed assertion (SD-11)."),
    ("ErosSandboxOracle", "requestPrice"): ("internal (part of `eros-venue::dispute`)", "n/a", "SD-11."),
    ("ErosSandboxOracle", "setRequester"): ("dropped", "n/a", "No separate requester contract on Solana."),
    ("ErosSandboxOracle", "transferOwnership"): ("arbiter multisig membership management", "configured multisig policy", "Venue arbiter key is fixed at initialization; controller membership is external (SD-11, CP14)."),
    ("ErosSandboxOracle", "requestOwnershipHandover"): ("arbiter multisig proposal", "configured multisig policy", "No separate venue handover instruction (SD-11)."),
    ("ErosSandboxOracle", "completeOwnershipHandover"): ("arbiter multisig execution", "configured multisig policy", "No separate venue handover instruction (SD-11)."),
    ("ErosSandboxOracle", "cancelOwnershipHandover"): ("arbiter multisig proposal cancellation", "configured multisig policy", "No separate venue handover instruction (SD-11)."),
    ("ErosSandboxOracle", "renounceOwnership"): ("dropped", "n/a", "An arbiter-less venue would leave disputes unresolvable."),
    # ---- testnet
    ("TestUSDC", "mint"): ("`eros-oracle::faucet` (`testnet` feature)", "anyone, capped by `FAUCET_CAP`", "Mints the configured 6-decimal SPL mint via a faucet PDA; 100,000 USDC per call, no cooldown (SD-29)."),
    ("TestUSDC", "transfer"): ("SPL Token `transfer_checked`", "owner", ""),
    ("TestUSDC", "transferFrom"): ("SPL Token `transfer_checked` by a delegate", "delegate", ""),
    ("TestUSDC", "approve"): ("SPL Token `approve`", "owner", ""),
    ("TestUSDC", "permit"): ("dropped", "n/a", "SD-13."),
    ("ResolutionEngineStub", "initialize"): ("test stub", "n/a", "Test-only (CP07)."),
    ("ResolutionEngineStub", "halt"): ("test stub", "n/a", ""),
    ("ResolutionEngineStub", "materializeScheduledHalt"): ("test stub", "n/a", ""),
    ("ResolutionEngineStub", "settle"): ("test stub", "n/a", ""),
    ("ResolutionEngineStub", "settleInvalid"): ("test stub", "n/a", ""),
    ("ResolutionEngineStub", "setMonitorRestricted"): ("test stub", "n/a", ""),
    ("StubMarketFactory", "deployMarket"): ("test stub", "n/a", ""),
}

CTORS: dict[str, tuple[str, str]] = {
    "BookRiskEngine": ("`eros-engine::create_market` + `init_market_accounts`", "Constructor checks (cap ≤ 5, `maxTraders` = 1024, dependencies) run in `create_market`."),
    "RegistryBookRiskEngine": ("`eros-engine::create_market`", "Registry binding = the `registry_signer` PDA."),
    "CollateralVault": ("`eros-engine::initialize_global`", "Creates `Global`, `CollateralVault` and its token account."),
    "ReserveVault": ("part of `eros-engine::create_market`", "Reserve totals live in `Market`."),
    "BackstopPool": ("part of `eros-engine::initialize_global`", ""),
    "MarketFactory": ("`eros-engine::initialize_global`", "Code-store hashes → verifiable-build hash in the manifest (SD-04)."),
    "EngineCodeStore": ("dropped", "128 KiB code-size workaround not needed (SD-04)."),
    "NativeOutcomeVault": ("`eros-native::create_outcome_vault`", "Creates the YES/NO mints."),
    "OutcomeToken": ("SPL `initialize_mint` (inside `create_outcome_vault`)", ""),
    "ResolutionOracle": ("`eros-oracle::initialize_oracle`", "`monadChainSelector` → Solana cluster tag (SD-08)."),
    "MarketRegistry": ("`eros-oracle::initialize_oracle`", ""),
    "BondTreasury": ("`eros-oracle::initialize_treasury`", ""),
    "KeeperRouter": ("none (stateless)", ""),
    "UmaAdapter": ("`eros-venue::initialize_venue`", ""),
    "ErosSandboxOracle": ("`eros-venue::initialize_venue`", "Owner → arbiter."),
    "SpotMarketFactory": ("`eros-native::initialize_native`", "Upgrade authority initializes immutable NativeConfig (SD-35)."),
    "SpotResolutionAnchor": ("part of `eros-native::create_spot_market`", ""),
    "ResolutionEngineStub": ("test stub", ""),
    "StubMarketFactory": ("test stub", ""),
    "TestUSDC": ("devnet script: create SPL mint + faucet PDA as mint authority", "CP14."),
}

# Views that compute rather than read a stored field: `view_*` instructions via simulateTransaction,
# plus a TS port where the UI needs them offline (CP02/CP09). Keyed by (contract, function).
COMPUTED_VIEWS: dict[tuple[str, str], str] = {
    ("BookRiskEngine", k): v for k, v in {
        "accountRiskView": "`view_account_risk(trader)`",
        "marketRiskView": "`view_market_risk`",
        "previewAccount": "`view_preview_account(trader)` + `view_usable_release(trader, lo, hi)` (SD-46) + TS port",
        "previewOrder": "`view_preview_order(...)` + TS port",
        "previewRelease": "`view_preview_release(trader, atoms)` + TS port",
        "leverageCaps": "`view_leverage_caps`",
        "coverageSlacks": "`view_coverage_slacks`",
        "currentStage": "`view_current_stage` (time-derived)",
        "riskContext": "`view_risk_context`",
        "activeProfile": "`view_active_profile` (time-derived)",
        "graceState": "`view_grace_state(trader)`",
        "claimableAtoms": "`view_claimable_atoms(owner)`",
        "claimsStatus": "`view_claims_status`",
        "conversionEligibility": "`view_conversion_eligibility`",
        "getHaltSnapshot": "`view_halt_snapshot`",
        "getSettlementStatus": "`view_settlement_status`",
        "invalidWindow": "`view_invalid_window` (time-derived)",
        "liquidationBlockBudget": "`view_liquidation_slot_budget` (SD-01)",
        "warmupIndex": "`view_warmup_index`",
        "freshness": "`view_freshness` (time-derived)",
        "priceReady": "`view_price_ready`",
        "accountingReady": "`view_accounting_ready`",
        "bookDepth": "`view_book_depth` + client scan of the `Book` account",
        "bestBidAsk": "client bitmap scan of the `Book` account (TS)",
        "touch": "client scan of the `Book` account (TS)",
        "indexTwap300": "`view_index_twap(end)` + TS port over `ObservationStore`",
        "perpTwap60": "`view_perp_twap(end)` + TS port over `ObservationStore`",
        "basisTwap900": "`view_basis_twap(end)` + TS port over `ObservationStore`",
        "allTraderClaimsPaid": "`view_all_trader_claims_paid`",
        "floorProgress": "`view_floor_progress`",
        "work": "`Market.work` (account read)",
    }.items()
}
COMPUTED_VIEWS.update({
    ("BondTreasury", "governance"): "`OracleConfig.governance` account read",
    ("BondTreasury", "usdc"): "`OracleConfig.usdc` account read",
    ("BondTreasury", "oracle"): "eros_oracle::ID (the treasury is part of the oracle program)",
    ("BondTreasury", "registry"): "eros_oracle::ID (the registry is part of the oracle program)",
    ("UmaAdapter", "bondCurrency"): "`VenueConfig.bond_mint` account read",
    ("UmaAdapter", "usdc"): "`VenueConfig.bond_mint` account read",
    ("UmaAdapter", "identifier"): "not applicable: no UMA price identifier (SD-11)",
    ("UmaAdapter", "oov3"): "not applicable: eros-venue replaces OOv3 (SD-11)",
    ("UmaAdapter", "oracle"): "eros_oracle::ID (bound through `TrustSet.cfg.venue`)",
    ("UmaAdapter", "treasury"): "the oracle treasury PDA `[\"treasury\"]`",
    ("KeeperRouter", "oracle"): "SDK constant eros_oracle::ID (generated program binding)",
    ("ResolutionOracle", "simModeAllowed"): "OracleConfig.cre_chain_selector == DEVNET_SELECTOR (SD-10)",
    ("MarketRegistry", "getGlobals"): "GlobalsAccount(OracleConfig.globals_version)",
    ("ReserveVault", "maxRedeem"): "`view_max_redeem(owner)`",
    ("NativeOutcomeVault", "redeemValue"): "`eros-native::view_redeem_value` (typed 256-bit atoms, read-only)",
    ("NativeOutcomeVault", "issuanceOpen"): "`eros-native::view_issuance_open` (typed bool, read-only)",
    ("SpotMarketFactory", "registry"): "registry_signer PDA derived from NativeConfig.oracle_program",
    ("SpotResolutionAnchor", "factory"): "eros_native::ID (the atomic initializer, SD-36)",
    ("SpotResolutionAnchor", "getHaltSnapshot"): "SpotAnchor halt fields; economic time is listing.scheduled_t and spot OI/accounting fields are zero",
    ("SpotResolutionAnchor", "getSettlementStatus"): "SpotAnchor halt/finality fields; final outcome enables claims and completes accounting; phase LIVE / HALTED / READY follows halted and finality; INVALID price is INVALID_PRICE_WAD",
    ("SpotResolutionAnchor", "marketRiskView"): "Clock unix time as asOfTime; every other risk field is zero, including halted (EVM parity)",
    ("SpotResolutionAnchor", "activeProfile"): "constant zero (spot has no perp risk profile)",
    ("OutcomeToken", "name"): "client manifest metadata (SD-36)",
    ("OutcomeToken", "symbol"): "client manifest metadata (SD-36)",
    ("OutcomeToken", "vault"): "SPL mint authority = canonical OutcomeVault PDA",
    ("OutcomeToken", "marketId"): "OutcomeVault.market_id, checked against the YES/NO mint PDA",
    ("OutcomeToken", "isYes"): "mint key equals OutcomeVault.yes",
    ("MarketRegistry", "minVoidSecs"): "SDK (pure arithmetic over `Globals`)",
    ("ResolutionOracle", "renderClaim"): "SDK claim renderer (vectors from `oracle/vectors/claim.json`)",
    ("ResolutionOracle", "hashPanelResult"): "SDK ed25519 digest helper (SD-08)",
    ("ResolutionOracle", "hashReviewedProposal"): "SDK ed25519 digest helper (SD-08)",
    ("ResolutionOracle", "domainSeparator"): "SDK domain constant (program id + cluster tag, SD-08)",
    ("ResolutionOracle", "eip712Domain"): "dropped (EIP-712, SD-08)",
    ("ResolutionOracle", "supportsInterface"): "dropped (ERC-165 is EVM-only; forwarder CPIs `on_report`)",
    ("ResolutionOracle", "getL1Job"): "`Resolution` + `MarketCore` account reads",
    ("ResolutionOracle", "bondFor"): 'SDK, pure over `Resolution` (trust set, `oiHaltLots`), `MarketCore.uma` and `VenueConfig.minimum_bond`',
    ("ResolutionOracle", "livenessFor"): 'SDK, pure over `Resolution` (proposed, path), `MarketCore.uma`, and watchdog freshness (`Watchdog.last_heartbeat`, `TrustSet.watchdog_revoked`, `Globals.heartbeat_max_age_secs`)',
    ("ResolutionOracle", "watchdogOf"): "`TrustSet` account read",
    ("UmaAdapter", "statusOf"): "`Assertion` account read",
    ("ErosSandboxOracle", "requestId"): "SDK (pure)",
    ("ErosSandboxOracle", "getPrice"): "`Assertion` account read",
    ("ErosSandboxOracle", "hasPrice"): "`Assertion` account read",
    ("ErosSandboxOracle", "owner"): "`VenueConfig.arbiter` account read (SD-11)",
    ("ErosSandboxOracle", "requester"): "dropped: permissionless bonded assertions; no requester contract (SD-11)",
    ("ErosSandboxOracle", "ownershipHandoverExpiresAt"): "external arbiter multisig proposal state (CP14; SD-11)",
    ("OutcomeToken", "DOMAIN_SEPARATOR"): "dropped (EIP-2612, SD-13)",
    ("OutcomeToken", "nonces"): "dropped (EIP-2612, SD-13)",
    ("TestUSDC", "DOMAIN_SEPARATOR"): "dropped (EIP-2612, SD-13)",
    ("TestUSDC", "nonces"): "dropped (EIP-2612, SD-13)",
})

# Account-keyed reads with arguments (everything else with arguments must be listed here).
KEYED_READS: dict[tuple[str, str], str] = {
    ("ResolutionOracle", "getResolution"): "`Resolution(market_id)`; `assertionVenue` is zero when `attempts == 0`, otherwise `eros-venue::ID` (SD-11)",
    ("BackstopPool", "spentAtoms"): "constant zero (the engine never calls backstop draw; no stored counter)",
    ("BookRiskEngine", "account"): "`TraderTable` row via `TraderIndex(market, owner)`",
    ("BookRiskEngine", "frozen"): "`TraderTable` row (frozen value)",
    ("BookRiskEngine", "keeperQ"): "`TraderTable` row / `VaultAccount(keeper)`",
    ("BookRiskEngine", "rawClaimQ"): "`TraderTable` row",
    ("BookRiskEngine", "traderAtoms"): "`TraderTable` row",
    ("BookRiskEngine", "traderClaimed"): "`TraderTable` row",
    ("BookRiskEngine", "registered"): "existence of `TraderIndex(market, owner)`",
    ("BookRiskEngine", "participantId"): "`TraderIndex(market, owner).id`",
    ("BookRiskEngine", "traderIdOf"): "`TraderIndex(market, owner).id`",
    ("BookRiskEngine", "participants"): "`TraderTable.rows[i].owner`",
    ("BookRiskEngine", "traderIdAt"): "`TraderTable.rows[i]`",
    ("BookRiskEngine", "reservation"): "`TraderTable` row (reservation)",
    ("BookRiskEngine", "getLevel"): "`Book.levels[tick][side]`",
    ("BookRiskEngine", "getOrder"): "`Book.orders[slot]` (generation checked)",
    ("BookRiskEngine", "ringCount"): "`ObservationStore` ring header",
    ("BookRiskEngine", "sourceState"): "`ObservationStore` source state",
    ("BookRiskEngine", "epoch"): "`Market.epoch`",
    ("BookRiskEngine", "observationDigest"): "SDK ed25519 observation digest (SD-08); no on-chain view",
    ("MarketFactory", "engineOf"): "existence of `Market` PDA `[\"market\", id]`",
    ("ReserveVault", "holders"): "`ReserveVault.holders[i]` (SD-23)",
    ("CollateralVault", "marketAtoms"): "`Market(engine)`.custody.market_atoms (SD-23)",
    ("CollateralVault", "marketDebitQ"): "`Market(engine)`.custody.market_debit_q (SD-23)",
    ("CollateralVault", "keeperPoolQ"): "`Market(engine)`.custody.keeper_pool_q (SD-23)",
    ("CollateralVault", "claimAtoms"): "the owner's trader, reserve-holder or treasury entitlement in `Market(engine)` (SD-23)",
    ("BondTreasury", "balanceOf"): "`Treasury` ledger balance (assertion / reward pool)",
    ("MarketRegistry", "globalsAt"): "`GlobalsAccount(version)` PDA",
    ("MarketRegistry", "authRefKnown"): "`AuthRef(auth_ref).known`",
    ("MarketRegistry", "category"): "`Category(category_id)`",
    ("MarketRegistry", "getAllowList"): "`MarketText(market_id)` listing pack",
    ("MarketRegistry", "getClaimTemplate"): "`MarketText(market_id)` listing pack",
    ("MarketRegistry", "getQuestion"): "`MarketText(market_id)` listing pack",
    ("MarketRegistry", "getRules"): "`MarketText(market_id)` listing pack",
    ("ResolutionOracle", "isSimRelayer"): "`SimRelayer(key).allowed`",
    ("BondTreasury", "outstanding"): "`Commitment(market_id).outstanding[attempt]`",
    ("BondTreasury", "fundedTotal"): "`Commitment(market_id).funded_total`",
    ("BondTreasury", "disputes"): "`DisputeRecord(assertion_id)`",
    ("BondTreasury", "owed"): "`Owed(proposer).amount`",
    ("BondTreasury", "committedListing"): "`Commitment(market_id).amount`",
    ("MarketRegistry", "providerAllowed"): "existence of `Provider(keccak256(host))` PDA",
    ("ResolutionOracle", "trustSet"): "`TrustSet(id)` PDA",
    ("ResolutionOracle", "isMemberRevoked"): "`TrustSet(id)` revocation bitmap",
    ("StubMarketFactory", "engineOf"): "test stub",
}


# Events renamed or merged on Solana (SD-18); every other event keeps its name.
EVENTS: dict[tuple[str, str], tuple[str, str]] = {
    ("BookRiskEngine", "OrderAmendedDown"): ("not emitted: EVM `_riskAmendDown` has no caller", ""),
    ("BookRiskEngine", "OrdersInvalidated"): ("`eros-engine` event `AllOrdersCancelled`", "Merged with the book's cancel-all event (SD-18)."),
    ("BondTreasury", "BondReturned"): ("`eros-oracle` event `BondBooked`", "`how` = 0 (SD-18)."),
    ("BondTreasury", "BondLost"): ("`eros-oracle` event `BondBooked`", "`how` = 1 (SD-18)."),
    ("BondTreasury", "BondStuck"): ("`eros-oracle` event `BondBooked`", "`how` = 2 (SD-18)."),
    ("BondTreasury", "RewardOwed"): ("`eros-oracle` event `RewardPaid`", "`owed` = true (SD-18)."),
    ("CollateralVault", "FeesReclassified"): ("`eros-engine` event `VaultFeesReclassified`", "The vault is the engine program (SD-09); renamed from the engine's own `FeesReclassified` (SD-43)."),
    ("BondTreasury", "AssertionFunded"): ("`eros-oracle` event `AssertionFunded`", "No `venue` field: one pinned venue (SD-18)."),
    ("UmaAdapter", "VenueAsserted"): ("`eros-venue` event `AssertionMade`", "SD-11."),
    ("UmaAdapter", "VenueDisputed"): ("`eros-venue` event `AssertionDisputed`", "SD-11."),
    ("UmaAdapter", "VenueResolved"): ("`eros-venue` event `AssertionSettled`", "SD-11."),
}


# --------------------------------------------------------------------------- ABI loading

def load_abis():
    """Return {contract: {"project", "path", "items": [...]}} for deployable src/ contracts."""
    contracts: dict[str, dict] = {}
    missing = [p for p in PROJECTS if not glob.glob(str(ROOT / p / "out" / "*" / "*.json"))]
    if missing:
        raise SystemExit(f"no forge artifacts in {missing}; run `forge build` there first")
    for project in PROJECTS:
        for f in sorted(glob.glob(str(ROOT / project / "out" / "*" / "*.json"))):
            data = json.loads(Path(f).read_text())
            target = (data.get("metadata") or {}).get("settings", {}).get("compilationTarget", {})
            if not target:
                continue
            path, name = next(iter(target.items()))
            if not path.startswith("src/"):
                continue
            if len((data.get("bytecode") or {}).get("object", "0x")) <= 2:
                continue  # abstract contracts and interfaces: covered through their deployable child
            abi = data.get("abi") or []
            if not abi:
                continue
            contracts[name] = {"project": project, "path": f"{project}/{path}", "abi": abi}
    return contracts


def _sig(item):
    return ",".join(i["type"] for i in item.get("inputs", []))


def items_of(contract: dict):
    """Unique (kind, name, item) triples; functions/events/errors deduplicated by name."""
    seen = set()
    out = []
    for item in contract["abi"]:
        kind = {"function": "fn", "event": "event", "error": "error", "constructor": "ctor"}.get(item["type"])
        if kind is None:
            continue
        name = item.get("name", "constructor")
        if (kind, name) in seen:
            continue
        seen.add((kind, name))
        out.append((kind, name, item))
    return out


# --------------------------------------------------------------------------- classification

def snake(name: str) -> str:
    s = re.sub(r"(?<=[a-z0-9])([A-Z])", r"_\1", name)
    return s.lower()


def classify(contract: str, project: str, kind: str, name: str, item: dict) -> tuple[str, str, str]:
    """Return (target, signer, notes). Raises for an unmapped state-changing function."""
    key_contract = ENGINE_ALIAS.get(contract, contract)
    program, read_default, keyed_default = CONTRACTS.get(contract, (LIBRARY_PROGRAM[project], "n/a", "n/a"))

    if kind == "ctor":
        if contract not in CTORS:
            raise KeyError(f"constructor of {contract} has no CTORS rule")
        target, notes = CTORS[contract]
        return target, "deployer / governance", notes

    if kind == "fn":
        mut = item["stateMutability"]
        if mut in ("nonpayable", "payable"):
            rule = MUTATING.get((key_contract, name)) or MUTATING.get((contract, name))
            if rule is None:
                raise KeyError(f"state-changing {contract}.{name} has no MUTATING rule")
            return rule
        if (key_contract, name) in COMPUTED_VIEWS or (contract, name) in COMPUTED_VIEWS:
            return COMPUTED_VIEWS.get((key_contract, name)) or COMPUTED_VIEWS[(contract, name)], "read", READ_NOTES.get((contract, name), "")
        if name.isupper() or re.fullmatch(r"[A-Z][A-Z0-9_]*", name):
            return f"IDL constant `{name}`", "read", ""
        if mut == "pure":
            return "SDK function (shared vectors); internal where used on-chain", "read", ""
        if (key_contract, name) in KEYED_READS:
            return f"account read: {KEYED_READS[(key_contract, name)]}", "read", READ_NOTES.get((contract, name), "")
        if item.get("inputs"):
            first = item["inputs"][0]["type"]
            if first == "address":
                return f"account read: {keyed_default}", "read", ""
            if first == "bytes32" and program in ("eros-oracle", "eros-venue", "eros-native"):
                return f"account read: {keyed_default}", "read", ""
            if program.startswith("SPL") or program == "SDK":
                return f"{program}", "read", ""
            raise KeyError(f"view {contract}.{name}({_sig(item)}) has arguments but no KEYED_READS/COMPUTED_VIEWS rule")
        if program.startswith("SPL"):
            return f"{program} (standard read)", "read", ""
        return f"account read: {read_default}.{snake(name)}", "read", ""

    if kind == "event":
        if (key_contract, name) in EVENTS:
            target, notes = EVENTS[(key_contract, name)]
            return (f"{target} (`emit_cpi!`)" if target.startswith("`") else target), "", notes
        if contract == "ErosSandboxOracle":
            if name.startswith("Ownership"):
                return "external arbiter multisig events (CP14)", "", "SD-11."
            event = {"PricePushed": "AssertionResolved", "PriceRequested": "AssertionDisputed"}[name]
            return f"`eros-venue` event `{event}` (`emit_cpi!`)", "", "SD-11."
        if program.startswith("SPL"):
            return "SPL Token program logs (no custom event)", "", ""
        if program == "test stub":
            return "test stub", "", ""
        return f"`{program}` event `{name}` (`emit_cpi!`)", "", ""

    # errors
    if contract == "NativeOutcomeVault" and name in {"Reentrancy", "ShortTransfer", "ZeroReceiver"}:
        return "runtime CPI / classic SPL token account constraints", "", "No unreachable custom variant (SD-36)."
    if contract == "SpotResolutionAnchor" and name == "AlreadyInitialized":
        return "`eros-native` error `MarketExists`", "", "Atomic factory initialization (SD-36)."
    if contract == "OutcomeToken" and name in {"InvalidPermit", "PermitExpired", "Permit2AllowanceIsFixedAtInfinity"}:
        return "dropped with EVM permit mechanisms", "", "SD-13/36."
    if (contract, name) == ("CollateralVault", "Reentrant"):
        return "Solana runtime: a program cannot be re-entered through another program's CPI (`ReentrancyNotAllowed`)", "", "No custom variant; the vault is the engine program (SD-09)."
    if (contract, name) == ("BondTreasury", "AlreadyCommitted"):
        return "Anchor initialization constraint on the unique market commitment", "", "SD-18; the internal function only receives fresh accounts."
    if contract == "ErosSandboxOracle":
        if name in {"NoHandoverRequest", "NewOwnerIsZeroAddress"}:
            return "external arbiter multisig policy", "", "SD-11."
        if name == "AlreadyInitialized":
            return "Anchor initialization constraint", "", ""
        if name == "NoPrice":
            return "account read: unresolved `Assertion`", "", "SD-11."
        mapped = {"AlreadyAnswered": "NotResolvable", "NotRequested": "NotResolvable", "Unauthorized": "Unauthorized"}[name]
        return f"`eros-venue` error `{mapped}`", "", "SD-11."
    if (contract, name) == ("KeeperRouter", "ZeroAddress"):
        return "not applicable: program id comes from the generated binding", "", ""
    if (contract, name) == ("TestUSDC", "AboveFaucetCap"):
        return "`eros-oracle` error `AboveFaucetCap`", "", ""
    if (contract, name) == ("TestUSDC", "MainnetRefused"):
        return "faucet instruction absent without the `testnet` build feature", "", "SD-29."
    if program.startswith("SPL"):
        return "SPL Token program error", "", ""
    if program == "test stub":
        return "test stub", "", ""
    if program == "SDK":
        return "SDK error", "", ""
    return f"`{program.split(' ')[0]}` error `{name}`", "", ""


# --------------------------------------------------------------------------- rendering

def render() -> str:
    contracts = load_abis()
    lines = [OVERVIEW.read_text().rstrip(), "", "## Part 2: per-contract tables (generated)", "",
             "Generated by `solana/scripts/gen_mapping.py` from the forge artifacts. Item ids are "
             "`<kind> <Contract>.<name>`; `check_mapping.py` matches on them.", ""]
    total = 0
    for name in sorted(contracts, key=lambda n: (contracts[n]["project"], n)):
        c = contracts[name]
        rows = items_of(c)
        if not rows:
            continue
        program = CONTRACTS.get(name, (LIBRARY_PROGRAM[c["project"]],))[0]
        lines += [f"### {name}", "", f"Source: `{c['path']}` → **{program}**", "",
                  "| EVM item | Solana target | Signer / authority | Notes |", "|---|---|---|---|"]
        for kind, item_name, item in rows:
            target, signer, notes = classify(name, c["project"], kind, item_name, item)
            label = f"{item_name}({_sig(item)})" if kind in ("fn", "ctor", "event") else item_name
            lines.append(f"| `{kind} {name}.{item_name}` {label if kind != 'error' else ''} | {target} | {signer} | {notes} |"
                         .replace("  |", " |"))
            total += 1
        lines.append("")
    lines.append(f"_{total} EVM items mapped._")
    return "\n".join(lines) + "\n"


def main(argv: list[str]) -> int:
    text = render()
    if "--stdout" in argv:
        sys.stdout.write(text)
    else:
        TARGET.write_text(text)
        print(f"wrote {TARGET.relative_to(ROOT)}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
