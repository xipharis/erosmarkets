# Security review: Solana programs (CP15)

**This is technical validation by the team (the porting agent, with the owner's decisions), not an independent audit.** It does not replace one, and nothing here authorizes mainnet. Whether to commission an independent audit before any mainnet discussion is an open owner decision (CP15 human inputs).

- **Date:** 2026-12-06, on `port/solana` from `b1b1ae3` plus this turn's changes.
- **Scope:** the four programs (`eros-engine`, `eros-oracle`, `eros-venue`, `eros-native`, 146 instructions including the testnet-only `faucet`), the shared crates they run on-chain (`eros-math`, `eros-book`, `eros-risk`, `eros-oracle-core`, `eros-dex`), both Ed25519 introspection decoders, and a check of every earlier EVM audit finding for a Solana equivalent, off-chain ones included.
- **Method:** every program source file was read against the checklist below. The per-instruction inventory in the appendix comes from the committed IDLs. Automated: the workspace lints (`unsafe_code = "forbid"`, clippy `arithmetic_side_effects`, `cast_possible_truncation` and `cast_possible_wrap` denied in every program and crate), clippy and rustfmt, the full Rust workspace (210 tests), the oracle/venue/native journeys, the CU snapshots, and a one-hour-per-target coverage-guided fuzz campaign (`docs_port/TESTING.md`, CP15 fuzzing).

## Findings

| ID | Severity | Where | Finding | Status |
|---|---|---|---|---|
| SR-01 | Medium | `frontend/src/server/solana-indexer-proxy.ts` | The Solana indexer proxy read the whole request body with `request.text()` before checking its size, and with no time limit. One slow or endless upload held a handler and its memory indefinitely. This is the Solana path missing the EVM fixes for PA-05 and DA-05, which the EVM and Solana RPC proxies already have. | **Fixed**: uses the shared bounded reader (64 KiB, 5 s, cancelled on timeout). Test: `the Solana indexer proxy bounds uploads like the RPC proxies (EVM audit PA-05, DA-05)` in `frontend/tests/rpc-proxy.test.mjs`. |
| SR-02 | High | `eros-venue::try_settle`, reached from `eros-oracle::finalize_market` and `void_market` | SD-11a paid a settled bond only into the token account that funded it. An emptied SPL account can be closed (and a keypair account can never be recreated at its address), and the mint can freeze an account. After that, `try_settle` failed for every input. A dispute is impossible after liveness, and the oracle settles the venue before it finalizes or voids. So a permissionless proposer could make a correct proposal from a throwaway account, close it, and leave the market permanently unable to reach Final, with every trader's collateral locked. On EVM the bond is paid to an address, which cannot disappear. | **Fixed** (owner-approved 2026-12-06, SD-11a amendment). The recorded address is still required, so nobody can redirect a payout. If that account is not a live, unfrozen token account of the bond mint, the assertion settles and the payout is held (`Assertion.unpaid`, `PayoutHeld`). `claim_unpaid` releases it only when the winner's own key signs. Test: `closed_funding_account_does_not_block_settlement`. |
| SR-03 | Low | `eros-venue::claim_unpaid` | A PDA winner (the oracle treasury) cannot sign `claim_unpaid`, and the oracle has no instruction that claims for it. Its payout can only be held if the bond mint's freeze authority freezes the treasury's token account. Test USDC has no freeze authority; real USDC does. The market still reaches Final, so the only effect is that the treasury's bond stays in the venue escrow. | Open, pre-mainnet (relevant only with a freezable mint). |
| SR-04 | Medium | `eros-book` generations (SD-05a) | A slot's `u8` generation retires at 255, so a 16,384-slot book can rest about 4.19M orders over its life and then refuses every rest. Besides ordinary use, a deliberate attacker can churn rests and cancels (three places per `batch`) to stop new resting orders in one market. That costs roughly 1.4M transactions. | Open, pre-mainnet. The owner approved the bound for devnet (2026-12-01), and the widening to an 18-bit generation (`gen << 14 \| slot`) is a required pre-mainnet item. |
| SR-05 | Info | `eros-engine::initialize` (SD-19) | The pricing profile is an initialization argument, and `FastTestnet` is accepted on any cluster. | Pre-mainnet deployment check: a mainnet deployment must initialize with `Production` (recorded in SD-19). |
| SR-06 | Info | Upgrade authority (SD-04) | On devnet the upgrade authority is the deployer key, so the programs can be changed by one key. | SD-04, the production policy, stays open until mainnet (owner, 2026-12-06). |

There are **no open high or critical findings.** SR-02 was high and is fixed. SR-04 is the only open medium, and the owner has deferred it to before mainnet.

## Checklist

| Item | Result | Evidence |
|---|---|---|
| Account ownership and discriminators | Pass | Typed accounts (`Account`, `AccountLoader`) check owner and discriminator. Every `UncheckedAccount` is address-pinned (sysvar, program ids, recorded keys), seeds-derived, or checked by hand: owner, then `try_deserialize`, which checks the discriminator. Examples: the venue `Assertion` in the oracle's `VenueAccounts::status` and `close_dispute`, `MarketCore` in native `bind_market`, engine and spot sources in native `with_source`. |
| Signer checks | Pass | Every privileged path checks its role against stored config through `has_one` or `address`: governance, guardian, lister, arbiter, monitor (in the engine), resolution and registry PDAs, and the creator for engine account binding. One-time initializers require the program's upgrade authority through `ProgramData`. The permissionless instructions are listed in the appendix. |
| PDA seeds and canonical bumps | Pass | Seeds with a stored canonical bump (`bump = x.bump`, set from `ctx.bumps` at `init`), or `find_program_address` when checked by hand (oracle groups, auth refs, providers, dispute records; native bindings). |
| Duplicate mutable accounts | Pass | Anchor 1.2.2 rejects duplicate mutable `Account` and `InterfaceAccount` fields, but not `AccountLoader` ones. The engine's zero-copy accounts are pinned to distinct recorded addresses (`MarketCore`: market, traders, observations, reserve; the book). `init_market_accounts` rejects repeated keys (`distinct`) and requires an exact size per kind. No `dup` constraint is used. |
| Remaining accounts | Pass | eros-native rejects any. eros-oracle `create_market` reads the auth-ref and provider PDAs positionally, each re-derived and owner-checked (a foreign account reads as unknown). `on_report` accepts exactly one sim relayer in sim mode and none otherwise. The engine reads no remaining accounts. Its trader-row hints come from `TraderIndex` PDAs and are used only after the row's registered owner matches (`Engine::row_of`). |
| CPI targets pinned; no arbitrary CPI | Pass | Engine: SPL Token and its own event self-CPI only. Oracle: `create_market` CPIs only when the target is `eros_engine::ID` or `eros_native::ID`, even though governance can set `factory` to anything. `abandon_listing` requires `eros_engine::ID`; the venue and token programs are address-checked. Native and venue: SPL Token only. No `invoke` takes a caller-chosen program. |
| PDA signer seeds not reusable by other markets | Pass | `registry_signer` and `resolution_signer` are global oracle PDAs. Every CPI they sign goes to the market recorded in that market's core (`lifecycle.rs:96`: market and program must equal `core.engine` / `core.engine_program`). The engine and native programs re-check the market PDA and its listing. |
| Checked arithmetic; rounding direction | Pass | The arithmetic lints are denied workspace-wide. Rounding directions are the kernel's audited helpers (CP02 directed-rounding tests against the Python reference). The fuzzed engine found no panic and no custody drift. |
| Account close, rent reclaim, revival | Pass | Closes: `close_listing_text`, `abandon_listing` (core, resolution and commitment; the same id may be listed again, as SD-23 intends), `close_dispute` (only once the venue assertion is settled or the market voided), and the engine's `close_created_market` (CREATED only, rent to the creator). Anchor's close reassigns the account to the System program with no data. Every re-creation goes through `init`, which fails on an existing account. |
| Re-initialization blocked | Pass | One-time state uses `init`. `init_if_needed` appears only on governance setters, which are idempotent by design, on per-key counters, and on native `create_spot_market`, which refuses an initialized anchor (`fallback_listed`). |
| SPL Token vs Token-2022 | Pass | Every program uses `anchor_spl::token`. `Program<Token>` or the address constraint pins the SPL Token id, and the typed mint and token accounts require that owner, so Token-2022 mints and accounts are rejected (SD-17). |
| Ed25519 introspection | Pass | Both decoders read the instruction just before the caller and require the precompile program, all three instruction indices equal to `u16::MAX` (this instruction's own data), a 32-byte message equal to the expected digest, and in-bounds offsets. Oracle: every entry is checked, then committee threshold, strictly ascending unique signers and non-revoked members. Engine: exactly one entry, the configured source signer, a strictly increasing sequence and no future timestamp. Fuzzed (`sig_parsers`). |
| Sim mode locked on production configs | Pass | `sim_mode` is set only at initialization, and only when the CRE selector is the devnet selector. `lock_production` turns it off for good, and nothing turns it on again. The sim forwarder path refuses production trust sets. The faucet exists only in the `testnet` feature build; the committed default IDL (`idl/eros_oracle.json`) has no `faucet`. |
| Upgrade authority policy | Devnet only | SR-06 / SD-04. |
| CU-exhaustion griefing | Pass with SR-04 open | Every loop is bounded and measured: taker fills 8, halvings 8 per instruction, liquidation examinations 3, one rollover page per call, sweeps of 32, book capacity of at most 16,384. Every instruction keeps at least 10% headroom (`cu-check.sh`). Sweeps, rollovers and payouts are chunked with cursors (SD-03). Exhausting a book's lifetime generations is SR-04. |

## Earlier EVM audit findings

`docs/integration/PROTOCOL_AUDIT_20261007.md` (PA) and `DEEP_AUDIT_20261007.md` (DA). There is no `contracts/test/audit/findings` directory; `contracts/test/audit/` holds only the spec-vector test.

| Finding | Solana equivalent |
|---|---|
| PA-05, DA-05 (request bodies without deadline or size bound) | RPC proxy: covered (`solana-rpc-proxy.ts` uses `readRpcBody`, at most 6 in flight). Indexer proxy: **missing, fixed as SR-01.** |
| PA-04 (body size checked after buffering) | Same class as SR-01; fixed there. Watchdog source fetches use the shared FeedSpec fetcher (`oracle/packages/feedspec`), unchanged. |
| PA-01, PA-02, PA-06, DA-11 (capped or incomplete indexer pages trusted) | Services read Solana events through the finalized signature scanner (SD-39), whose cursor advances only after a delivery is processed. The frontend reads history through the CP11 indexer with progress (`history.ts`). |
| PA-03, DA-06 (future timestamps or heads accepted) | Engine observations refuse future publish times, non-increasing sequences and backwards observations (`pricing.rs`). Frontend reads refuse a head more than 30 s old or 5 s in the future (`reads.ts`, `pinned-read.ts`). |
| PA-12 (a lost delegated-order response submits twice) | Solana delegated trades go through the transaction journal, and a pending request is reconciled, never resent (`solana-delegation.ts`, SD-38). |
| PA-13 (price history from another engine) | Covered: `solana-price-history.test.mjs` excludes another market's rows. |
| PA-14 (deployment receipt matched to the wrong transaction) | Solana signatures identify the exact transaction (SD-38). Devnet deployment is CP14. |
| DA-13 (expired EARLY panels) | Covered on-chain: `submit_panel_result` and `submit_reviewed_proposal` refuse a past `deadline` (`proposals.rs`). |
| DA-12, DA-15 (provider details in errors) | The Solana proxies return fixed messages. The Solana API routes go through the shared `PublicError` handler. |
| DA-04, PA-07, PA-10 | Shared server and frontend code, unchanged on the Solana build. |
| DA-01–03, DA-07–10, DA-14, DA-16–20, PA-08, PA-09, PA-11, PA-15, PA-16 | EVM-only: Monad RPC polling, the EVM sampler and keeper, gas caps, contract-size CI, Kuru, EVM deployment orchestration. Solana counterparts were rebuilt in CP10–CP13 with their own tests: SD-38/SD-39, the market-ops per-role isolation from CP14, and the CU bounds. |

## Fuzzing

One hour per target, all four in parallel (2026-12-06, 11:44–12:45 IST, `cargo-fuzz` 0.13.1, `nightly-2026-06-05`, `-O`). **No crash, panic, invariant failure or timeout in any target.** `solana/fuzz/artifacts/` is empty, so there are no regression tests to add.

| Target | Runs | Coverage (edges / features) | Corpus | Peak RSS |
|---|---|---|---|---|
| `book_ops` | 1,573,089 | 663 / 4,020 | 1,220 | 316 MB |
| `risk_engine` | 699,204 | 2,252 / 15,050 | 1,173 | 357 MB |
| `oracle_host` | 1,433,578,132 | 88 / 233 | 116 | 502 MB |
| `sig_parsers` | 119,356,588 | 300 / 367 | 46 | 482 MB |

Coverage was still growing slowly for `risk_engine` at the end. A longer run, starting from the saved corpus, is a reasonable step before any mainnet discussion.

## Pre-mainnet items

SR-03, SR-04 (SD-05a widening), SR-05 (Production pricing profile), SR-06 (SD-04), and the owner's decision on an independent audit. Mainnet is not authorized.

## Appendix: instruction inventory (from the committed IDLs)

"PDA-derived" and "address-pinned" count only what the IDL can express. Handler-side checks are described above.

### eros-engine (79 instructions)

| Instruction | Signers | Accounts | Writable | PDA-derived | Address-pinned |
|---|---|---|---|---|---|
| `activate_market` | `governance` | 7 | 4 | 1 | 0 |
| `activate_pricing` | none (permissionless) | 6 | 4 | 1 | 0 |
| `allocate` | `owner` | 11 | 7 | 4 | 1 |
| `allocate_reserve` | `owner` | 8 | 5 | 2 | 0 |
| `backstop_fund` | `allocator` | 12 | 4 | 5 | 2 |
| `batch` | `owner` | 9 | 5 | 2 | 0 |
| `begin_rollover` | none (permissionless) | 6 | 4 | 1 | 0 |
| `cancel` | `owner` | 9 | 5 | 2 | 0 |
| `cancel_all` | `owner` | 9 | 5 | 2 | 0 |
| `capture_invalid_price` | none (permissionless) | 6 | 4 | 1 | 0 |
| `claim` | none (permissionless) | 13 | 7 | 4 | 1 |
| `claim_trader` | none (permissionless) | 13 | 7 | 4 | 1 |
| `clear_reduce_only` | `caller` | 7 | 4 | 1 | 0 |
| `close_created_market` | `authority` | 4 | 2 | 2 | 0 |
| `create_market` | `payer`, `registry` | 5 | 2 | 2 | 1 |
| `deposit` | `owner` | 11 | 5 | 4 | 2 |
| `finish_preparation` | none (permissionless) | 6 | 4 | 1 | 0 |
| `finish_rollover` | none (permissionless) | 6 | 4 | 1 | 0 |
| `floor_sweep` | none (permissionless) | 6 | 4 | 1 | 0 |
| `grow_book` | `payer` | 6 | 3 | 1 | 1 |
| `halt` | `resolution_authority` | 8 | 4 | 2 | 0 |
| `init_market_accounts` | `creator` | 10 | 5 | 3 | 0 |
| `initialize_global` | `payer`, `upgrade_authority` | 11 | 5 | 4 | 3 |
| `liquidate` | `keeper` | 10 | 7 | 2 | 1 |
| `materialize_scheduled_halt` | none (permissionless) | 6 | 4 | 1 | 0 |
| `place_order` | `owner` | 9 | 5 | 2 | 0 |
| `prepare_payout_chunk` | none (permissionless) | 9 | 6 | 4 | 0 |
| `prepare_snapshot_chunk` | none (permissionless) | 6 | 4 | 1 | 0 |
| `raise_hazards` | `caller` | 7 | 4 | 1 | 0 |
| `redeem_reserve` | none (permissionless) | 7 | 4 | 1 | 0 |
| `release` | `owner` | 9 | 5 | 3 | 0 |
| `request_reduce_only` | `caller` | 7 | 4 | 1 | 0 |
| `reserve_notice` | `owner` | 7 | 4 | 1 | 0 |
| `roll_page` | none (permissionless) | 6 | 4 | 1 | 0 |
| `roll_pages` | none (permissionless) | 6 | 4 | 1 | 0 |
| `sample_perp` | none (permissionless) | 7 | 5 | 1 | 0 |
| `select_conversion_mode` | none (permissionless) | 6 | 4 | 1 | 0 |
| `settle` | `resolution_authority` | 8 | 4 | 2 | 0 |
| `settle_invalid` | `resolution_authority` | 8 | 4 | 2 | 0 |
| `stage_risk_params` | `governance` | 8 | 4 | 2 | 0 |
| `submit_observation` | none (permissionless) | 7 | 4 | 1 | 1 |
| `touch` | none (permissionless) | 6 | 4 | 1 | 0 |
| `view_account_risk` | none (permissionless) | 4 | 0 | 1 | 0 |
| `view_accounting_ready` | none (permissionless) | 4 | 0 | 1 | 0 |
| `view_active_profile` | none (permissionless) | 4 | 0 | 1 | 0 |
| `view_all_trader_claims_paid` | none (permissionless) | 4 | 0 | 1 | 0 |
| `view_basis_twap` | none (permissionless) | 4 | 0 | 1 | 0 |
| `view_book_depth` | none (permissionless) | 5 | 0 | 1 | 0 |
| `view_claim_atoms` | none (permissionless) | 4 | 0 | 1 | 0 |
| `view_claimable_atoms` | none (permissionless) | 4 | 0 | 1 | 0 |
| `view_claims_status` | none (permissionless) | 4 | 0 | 1 | 0 |
| `view_conversion_eligibility` | none (permissionless) | 4 | 0 | 1 | 0 |
| `view_coverage_slacks` | none (permissionless) | 4 | 0 | 1 | 0 |
| `view_current_stage` | none (permissionless) | 4 | 0 | 1 | 0 |
| `view_floor_progress` | none (permissionless) | 4 | 0 | 1 | 0 |
| `view_freshness` | none (permissionless) | 4 | 0 | 1 | 0 |
| `view_grace_state` | none (permissionless) | 4 | 0 | 1 | 0 |
| `view_halt_snapshot` | none (permissionless) | 4 | 0 | 1 | 0 |
| `view_index_twap` | none (permissionless) | 4 | 0 | 1 | 0 |
| `view_invalid_window` | none (permissionless) | 4 | 0 | 1 | 0 |
| `view_leverage_caps` | none (permissionless) | 4 | 0 | 1 | 0 |
| `view_liquidation_slot_budget` | none (permissionless) | 4 | 0 | 1 | 0 |
| `view_market_risk` | none (permissionless) | 4 | 0 | 1 | 0 |
| `view_max_redeem` | none (permissionless) | 4 | 0 | 1 | 0 |
| `view_perp_twap` | none (permissionless) | 4 | 0 | 1 | 0 |
| `view_preview_account` | none (permissionless) | 4 | 0 | 1 | 0 |
| `view_preview_order` | none (permissionless) | 4 | 0 | 1 | 0 |
| `view_preview_release` | none (permissionless) | 4 | 0 | 1 | 0 |
| `view_price_ready` | none (permissionless) | 4 | 0 | 1 | 0 |
| `view_risk_context` | none (permissionless) | 4 | 0 | 1 | 0 |
| `view_settlement_status` | none (permissionless) | 4 | 0 | 1 | 0 |
| `view_status` | none (permissionless) | 4 | 0 | 1 | 0 |
| `view_usable_release` | none (permissionless) | 4 | 0 | 1 | 0 |
| `view_warmup_index` | none (permissionless) | 4 | 0 | 1 | 0 |
| `withdraw` | `owner` | 8 | 4 | 4 | 1 |
| `withdraw_fees` | `owner` | 6 | 2 | 3 | 0 |
| `withdraw_keeper` | `keeper` | 12 | 8 | 5 | 1 |
| `withdraw_treasury` | none (permissionless) | 6 | 4 | 1 | 0 |
| `write_params` | `governance` | 4 | 2 | 2 | 1 |

### eros-oracle (46 instructions, testnet IDL: includes `faucet`)

| Instruction | Signers | Accounts | Writable | PDA-derived | Address-pinned |
|---|---|---|---|---|---|
| `abandon_listing` | `governance` | 14 | 7 | 7 | 0 |
| `activate_trust_set` | `governance` | 5 | 1 | 2 | 0 |
| `assert_proposal` | `keeper` | 21 | 7 | 10 | 3 |
| `begin_listing_text` | `lister` | 4 | 2 | 2 | 1 |
| `claim_owed` | `proposer` | 8 | 4 | 3 | 1 |
| `close_dispute` | none (permissionless) | 7 | 3 | 2 | 0 |
| `close_listing_text` | `authority` | 6 | 2 | 2 | 0 |
| `create_market` | `lister` | 18 | 7 | 10 | 1 |
| `create_trust_set` | `governance` | 8 | 4 | 3 | 1 |
| `deposit` | `from` | 7 | 3 | 2 | 1 |
| `dispute_via_venue` | `watchdog` | 15 | 6 | 6 | 3 |
| `escalate_to_l2` | none (permissionless) | 4 | 1 | 2 | 0 |
| `expire_early` | none (permissionless) | 4 | 1 | 2 | 0 |
| `faucet` | none (permissionless) | 5 | 2 | 2 | 1 |
| `finalize_market` | `payer` | 28 | 15 | 7 | 3 |
| `halt_scheduled` | none (permissionless) | 14 | 5 | 4 | 0 |
| `initialize_oracle` | `payer`, `upgrade_authority` | 7 | 2 | 1 | 2 |
| `initialize_treasury` | `governance` | 7 | 3 | 3 | 2 |
| `lock_production` | `governance` | 5 | 1 | 2 | 0 |
| `on_report` | `forwarder_authority` | 9 | 1 | 4 | 1 |
| `open_after_deadline` | none (permissionless) | 4 | 1 | 2 | 0 |
| `propose_permissionless` | `keeper` | 21 | 7 | 10 | 3 |
| `request_early_check` | `monitor` | 12 | 5 | 2 | 0 |
| `request_resolution` | none (permissionless) | 14 | 5 | 4 | 0 |
| `revoke_attestor` | `guardian` | 5 | 1 | 2 | 0 |
| `revoke_committee_member` | `guardian` | 5 | 1 | 2 | 0 |
| `revoke_watchdog` | `guardian` | 6 | 2 | 3 | 0 |
| `revoke_workflow_id` | `guardian` | 5 | 1 | 2 | 0 |
| `set_auth_ref` | `governance` | 6 | 2 | 2 | 1 |
| `set_category` | `governance` | 6 | 2 | 2 | 1 |
| `set_factory` | `governance` | 4 | 1 | 1 | 0 |
| `set_globals` | `governance` | 6 | 3 | 2 | 1 |
| `set_limits` | `governance` | 5 | 1 | 2 | 0 |
| `set_lister` | `governance` | 4 | 1 | 1 | 0 |
| `set_provider` | `governance` | 6 | 2 | 2 | 1 |
| `set_sim_forwarder` | `governance` | 4 | 1 | 1 | 0 |
| `set_sim_relayer` | `governance` | 6 | 2 | 2 | 1 |
| `skim` | none (permissionless) | 4 | 1 | 2 | 0 |
| `stage_listing_chunk` | `lister` | 4 | 2 | 2 | 1 |
| `submit_panel_proposal` | none (permissionless) | 9 | 1 | 4 | 1 |
| `submit_panel_result` | none (permissionless) | 9 | 1 | 4 | 1 |
| `submit_reviewed_proposal` | none (permissionless) | 16 | 5 | 5 | 1 |
| `sync_assertion` | none (permissionless) | 8 | 3 | 2 | 1 |
| `void_market` | `payer` | 28 | 15 | 7 | 3 |
| `watchdog_heartbeat` | `watchdog_key` | 4 | 1 | 1 | 0 |
| `withdraw` | `governance` | 8 | 3 | 3 | 1 |

### eros-native (15 instructions)

| Instruction | Signers | Accounts | Writable | PDA-derived | Address-pinned |
|---|---|---|---|---|---|
| `bind_market` | none (permissionless) | 6 | 1 | 1 | 0 |
| `create_outcome_vault` | `payer`, `governance` | 10 | 5 | 5 | 2 |
| `create_spot_market` | `payer`, `registry` | 7 | 2 | 1 | 1 |
| `halt` | `resolution_authority` | 2 | 1 | 0 | 0 |
| `initialize_native` | `payer`, `upgrade_authority` | 8 | 2 | 1 | 2 |
| `materialize_scheduled_halt` | none (permissionless) | 1 | 1 | 0 | 0 |
| `merge` | `owner` | 12 | 7 | 0 | 1 |
| `redeem` | `owner` | 12 | 7 | 0 | 1 |
| `register_dex_markets` | `payer`, `governance` | 8 | 2 | 1 | 1 |
| `settle` | `resolution_authority` | 2 | 1 | 0 | 0 |
| `settle_invalid` | `resolution_authority` | 2 | 1 | 0 | 0 |
| `split` | `owner` | 13 | 7 | 0 | 1 |
| `sync_resolution` | none (permissionless) | 4 | 1 | 0 | 0 |
| `view_issuance_open` | none (permissionless) | 2 | 0 | 0 | 0 |
| `view_redeem_value` | none (permissionless) | 1 | 0 | 0 | 0 |

### eros-venue (6 instructions)

| Instruction | Signers | Accounts | Writable | PDA-derived | Address-pinned |
|---|---|---|---|---|---|
| `arbiter_resolve` | `arbiter` | 5 | 1 | 1 | 0 |
| `assert_outcome` | `rent_payer`, `payer` | 10 | 4 | 2 | 2 |
| `claim_unpaid` | `winner` | 8 | 3 | 2 | 1 |
| `dispute` | `payer` | 8 | 3 | 2 | 1 |
| `initialize_venue` | `payer`, `upgrade_authority` | 9 | 3 | 2 | 3 |
| `try_settle` | none (permissionless) | 8 | 4 | 2 | 1 |

