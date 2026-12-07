# Capacity and budget estimates (CP01)

These are **estimates** to plan account layouts and catch limits early. CP02 measures compute units, and CP03–CP05 set the final layouts. Everything here is recomputed when those numbers exist, and anything still unmeasured says so.

Rent-exemption formula: `(bytes + 128) × 6,960 lamports`, i.e. 3,480 lamports/byte-year × 2 years, about **6.96 SOL per MB**. Rent is a refundable deposit, recovered when an account is closed. The figures below come from `python3` with `fractions.Fraction`; the commands are in the CP01 turn log.

## 1. Per-market accounts (`eros-engine`)

**Measured in CP03** (compile-time asserts in `eros-book/src/types.rs`): `Order` 88 B, `Level` 24 B (the u96 size is stored as two u64 words, and there's no `used` flag), `BookHeader` incl. both 16-word bitmaps 272 B, levels 48,000 B. So the book's fixed part is **48,272 B**, not the 64,320 B estimated below.
- Book at 1,024 orders: **138,384 B ≈ 0.964 SOL** rent.
- Book at 16,384 orders (the approved maximum): **1,490,064 B ≈ 10.37 SOL**.

The rows below are the CP01 estimates, kept for reference.

| Account | Layout (from the EVM structs) | Size | Rent |
|---|---|---|---|
| `Book` header + bitmaps + levels | header 64 B; bitmaps 2 sides × 4 × 32 B = 256 B; levels 1000 × 2 × 32 B = 64,000 B (`Level`: head u32, tail u32, size u128 for EVM u96, used; padded 25→32) | 64,320 B | fixed part of the book |
| `Book` order slab | `Order` = 88 B (owner u32, size u64, next u32, prev u32, tick u16, flags u8, gen u8, reduceVersion u64, marketEpoch u64, accountEpoch u64, **expiry slot u64** (SD-01), feeCapQ u256) | 88 B / order | 0.000612 SOL / order |
| ↳ book at 1,024 orders | | 154,432 B | 1.076 SOL |
| ↳ book at 4,096 orders | | 424,768 B | 2.957 SOL |
| ↳ book at 16,384 orders | | 1,506,112 B | 10.483 SOL |
| ↳ book at 65,536 orders | | 5,831,488 B | 40.588 SOL |
| `TraderTable` row | `RiskStorage.Account` 424 B (Value 48 + Orders 128 + six 256-bit fields 192 + seven u64 56) + 232 B (owner 32, frozen value 48, rawClaimQ 32, traderAtoms 32, keeperQ 32, claimAtoms 32, grace 2×u64 16, flags 8) | 656 B / trader | 0.004566 SOL / trader |
| ↳ table at 64 traders | | 42,048 B | 0.294 SOL |
| ↳ table at 1,024 traders (v1 maximum) | | 671,808 B | 4.677 SOL |
| `ObservationStore` | 3 series × 1,024 `Cum` × 112 B (`t` u64, priceWad i256, valid, cumIntegral i256, cumCovered u256 = 105 → 112) + 256 B source states | 344,320 B | 2.397 SOL |
| `Market` header (PDA) | listing, profile, epoch, funding/premium, reserve and fee ledgers, stage, halt/settlement/claims state | target ≤ 8 KiB, so it can be created by CPI (≤ 10 KiB); measured in CP05 | ≈ 0.058 SOL |

**Totals**
- A market started at 1,024 orders and 64 traders: **548,992 B ≈ 3.82 SOL** rent.
- Fully grown (16,384 orders and 1,024 traders): **2,530,432 B ≈ 17.6 SOL**.

**Proposed policy** (SD-05/SD-06; the slab maximum needs owner approval):
- Create each market with a 1,024-order slab and a 64-row trader table.
- Grow the table by one row on each trader's first `allocate`, paid by that trader (~0.0046 SOL).
- Grow the slab in steps of up to 10 KiB (≈ 116 orders) with a permissionless `grow_book`, paid by the caller.
- Stop at a **maximum of 16,384 live orders per market**, approved by the owner on 2026-11-29.
- Lifetime: with a `u8` generation a 16,384-slot book rests about 4.19M orders over its life, then refuses every rest (SD-05a). Widening the generation is required before mainnet.

## 1a. Measured risk-engine layouts (CP04, `eros-risk::state`)

Sizes are from `core::mem::size_of` of the Pod structs. Rent is `(bytes + 128) × 6,960` lamports.

| Account | Size | Rent | Notes |
|---|---|---|---|
| `Market` header | 9,048 B | ≈ 0.064 SOL | Above the 8 KiB target: two `RiskParams` copies (active and staged, 2,952 B each, because of the 32-bin envelopes) make up 6,640 B. Fine for a CPI-created account (≤ 10 KiB). CP05 may move the params into their own account. |
| `TraderRow` | 896 B / trader | | accounting 400 B + risk 320 B + settlement 176 B (the CP01 estimate was 656 B) |
| ↳ table at 1,024 traders | 917,504 B | ≈ 6.39 SOL | |
| `ObsStore` (3 × 1024 checkpoints of 112 B + INVALID record) | 344,304 B | ≈ 2.40 SOL | matches the CP01 estimate |
| `ReserveVault` (256 holders × 144 B) | 36,912 B | ≈ 0.26 SOL | |

## 2. Global accounts

| Account | Size | Notes |
|---|---|---|
| `Global`, `CollateralVault`, `BackstopPool` | < 1 KiB each | PDAs |
| `VaultAccount` per user | < 200 B | rent ≈ 0.002 SOL, paid by the user on first deposit |
| `TraderIndex` per (market, user) | < 100 B | rent ≈ 0.0016 SOL, paid on first `allocate` |
| `MarketText` per market (oracle) | staged payload at most 64 KiB, plus account header | claim templates may be up to `MAX_CLAIM_BYTES = 32,768`; current packs are 3.6–4.4 KB. Tests stage 768-byte chunks within the transaction packet limit (SD-15). |
| Program data | **unmeasured.** The EVM engine runtime is 122,737 B; SBF binaries are usually several times larger | a deploy also needs a temporary buffer account of the same size, so budget about 2× program size × 6.96 SOL/MB during deploys (CP14) |

## 3a. Measured kernel compute units (CP02)

Measured by `cargo test -p eros-math-bench --test cu -- --nocapture` after `cargo-build-sbf --tools-version v1.57 --manifest-path tests/math-bench/Cargo.toml`. Run in LiteSVM 0.15.2 with its Agave crates pinned to **4.1.2**, the same runtime as the pinned CLI. Each workload is one instruction in its own transaction (1.4M CU limit requested). The numbers include about 218 CU of entrypoint overhead.

| # | Workload | CU |
|---|---|---|
| 0 | baseline (entrypoint only) | 218 |
| 1 | mul_div, 512-bit path | 3786 |
| 2 | sqrt_up of a 255-bit value | 21644 |
| 3 | side_margin, leveraged path (1e6 lots, q=0.6, 29 days) | 28385 |
| 4 | side_margin, 2^40 lots | 8994 |
| 5 | tail (eps', Cantelli k) | 7612 |
| 6 | premium cumulative, 3600 s across stop + surcharge | 41610 |
| 7 | twap over 64 samples | 28103 |
| 8 | admit: 3-order book (two side margins + e_min) | 55977 |
| 9 | safe_taker_cap: 2^10 request, 11 halvings all rejected | 330419 |
| 10 | fill + both deficits + reserve slacks | 5051 |
| 11 | liquidation: size estimate + bankruptcy tick | 19511 |
| 12 | safe_taker_cap: 2^40 request, 41 halvings (over 1.4M CU before the CP06 fast paths) | 1210893 |
| 13 | safe_taker_cap: 64 halvings with a resting ask (over 1.4M CU) | >1400000 |

The CP06 arithmetic fast paths bring the 41-halving case below 1.4M CU. The 64-halving case with a resting ask still exhausts the budget (SD-03a). These are isolated kernel workloads; full instructions also pay for account checks, matching and events. The engine keeps the approved 8-halving bound.

SBF builds must also be scanned for stack-frame overflow: `cargo-build-sbf` can report it while exiting 0. The engine uses cumulative TWAPs; case 7 benchmarks the separate array scan.

## 3b. Measured engine program (CP05, `eros-engine` on LiteSVM 0.15.2 / Agave 4.1.2)

Account sizes as built (discriminator and 40-byte header included; rent at 6,960 lamports per byte, 128-byte overhead):

| Account | Bytes | Rent (SOL) |
|---|---|---|
| `Market` PDA (header + `eros_risk::Market` 9,248 B) | 9,488 | 0.067 |
| `Book`, 16,384 slots (SD-05 max) | 1,490,112 | 10.37 |
| `Book`, 256 slots (48,320 + 88 per slot) | 70,848 | 0.494 |
| `TraderTable`, 1,024 rows (928 B per row, grows per registration) | 950,320 | 6.62 |
| `ObservationStore` | 344,352 | 2.40 |
| `ReserveVault` (256 holders) | 45,152 | 0.315 |

Historical CP05 program size: 1,734,944 bytes. The audit handoff corrected the later baseline to **1,777,224 bytes**; the fresh deep-audit build is **1,723,520 bytes** (`anchor build`). Compute units are per transaction (one program instruction plus a compute-budget instruction), from `solana/snapshots/engine-cu.json` (`cargo test -p eros-engine-tests --test cu`; keys are deterministic so the numbers repeat exactly). The limit is 1,400,000; CI fails on growth above 5%. The worst cases include the leveraged shapes and the 32-account sweeps; the bounds they set are SD-03a–SD-03d.

### Current deep-audit snapshot (2026-12-01)

| Case | CU |
|---|---|
| 5 cancels + 3 leveraged places, 6 fills and 8 shared halvings | 1,242,890 |
| Leveraged order, 8 fills + 8 halvings | 1,227,904 |
| Liquidation, pair skipped + 3 book examinations | 1,175,835 |
| Liquidation, successful pair + 3 book examinations | 756,506 |
| Floor sweep, 32 actual takeovers | 371,100 |
| Rollover, 4 pages of 32 positions | 1,124,684 |

The 107 measured instruction/scenario entries in `engine-cu.json` cover all 79 instructions. `view_usable_release` (SD-46) runs at most 16 release-search steps per call; its leveraged worst case is 872,583 CU, under the 1,260,000 CU the read adapters simulate views with. The maximum leaves **11.22% headroom**; the guard requires at least 10% as well as no increase above snapshot +5%. The assertion-instrumented SBF run is separate and is not used for these measurements.

### Historical CP05 measurements (before the CP06 optimisation)

| Instruction (scenario) | CU |
|---|---|
| `place_order (leveraged: 4 fills + 1 halving)` | 1,334,025 |
| `liquidate (leveraged: pair skipped + 1 book examination)` | 1,318,434 |
| `floor_sweep (32 accounts)` | 838,286 |
| `place_order (worst: 4 fills)` | 635,631 |
| `view_preview_account` | 570,014 |
| `prepare_snapshot_chunk (32 accounts)` | 489,733 |
| `roll_page` | 488,824 |
| `roll_page (32 accounts)` | 488,792 |
| `place_order (take)` | 436,682 |
| `place_order (leveraged: 1 self + 3 expired)` | 429,904 |
| `place_order (worst: 1 self + 1 expired + 2 fills)` | 409,636 |
| `prepare_payout_chunk (32 accounts)` | 233,986 |
| `place_order (quote)` | 219,094 |
| `place_order` | 205,633 |
| `place_order (rest)` | 169,108 |
| `cancel` | 113,910 |
| `floor_sweep` | 91,194 |
| `roll_pages` | 83,518 |
| `sample_perp` | 82,161 |
| `deposit+allocate` | 68,833 |
| `batch` | 56,439 |
| `release` | 54,097 |
| `initialize_global` | 52,424 |
| `prepare_snapshot_chunk` | 41,271 |
| `finish_rollover` | 39,290 |
| `liquidate` | 38,815 |
| `deposit+allocate_reserve` | 38,044 |
| `cancel_all` | 36,751 |
| `view_preview_order` | 34,483 |
| `allocate` | 34,062 |
| `begin_rollover` | 31,661 |
| `backstop_fund` | 31,563 |
| `view_preview_release` | 30,015 |
| `prepare_payout_chunk` | 24,100 |
| `deposit` | 22,722 |
| `init_market_accounts` | 20,900 |
| `claim` | 20,576 |
| `claim_trader` | 20,465 |
| `withdraw_keeper` | 19,925 |
| `activate_pricing` | 18,395 |
| `materialize_scheduled_halt` | 17,759 |
| `submit_observation` | 16,951 |
| `create_market` | 16,252 |
| `activate_market` | 15,623 |
| `withdraw` | 14,889 |
| `view_account_risk` | 14,266 |
| `allocate_reserve` | 13,973 |
| `halt` | 12,914 |
| `view_book_depth` | 12,253 |
| `finish_preparation` | 11,271 |
| `view_market_risk` | 10,674 |
| `view_risk_context` | 10,529 |
| `view_leverage_caps` | 10,471 |
| `view_warmup_index` | 10,412 |
| `view_current_stage` | 10,305 |
| `settle` | 10,250 |
| `settle_invalid` | 10,240 |
| `stage_risk_params` | 9,159 |
| `raise_hazards` | 8,928 |
| `redeem_reserve` | 8,843 |
| `grow_book` | 8,819 |
| `write_params` | 8,625 |
| `capture_invalid_price` | 8,424 |
| `view_index_twap` | 8,421 |
| `withdraw_fees` | 8,335 |
| `view_coverage_slacks` | 8,286 |
| `clear_reduce_only` | 7,815 |
| `request_reduce_only` | 7,813 |
| `view_perp_twap` | 6,400 |
| `view_basis_twap` | 6,390 |
| `withdraw_treasury` | 6,293 |
| `reserve_notice` | 5,924 |
| `view_settlement_status` | 5,858 |
| `view_claimable_atoms` | 5,819 |
| `view_claim_atoms` | 5,760 |
| `view_halt_snapshot` | 5,655 |
| `view_max_redeem` | 5,628 |
| `view_grace_state` | 5,615 |
| `view_status` | 5,556 |
| `view_active_profile` | 5,548 |
| `view_floor_progress` | 5,534 |
| `view_invalid_window` | 5,525 |
| `view_liquidation_slot_budget` | 5,520 |
| `view_freshness` | 5,515 |
| `view_accounting_ready` | 5,509 |
| `view_price_ready` | 5,509 |
| `view_claims_status` | 5,506 |
| `view_all_trader_claims_paid` | 5,499 |
| `view_conversion_eligibility` | 5,498 |

Findings:
- **Worst-case taker:** eight filled makers cost 1,231,572 CU, about 150k per fill, leaving ~12% under the 1.4M transaction limit. It fits (no `maxFills` delta proposed), but the per-fill cost should come down before mainnet is discussed. The mixed shape (2 self-trades and 3 expired makers ahead of 3 fills) costs 633,216.
- **Events:** that trade emits 150 engine events (as on EVM). They are batched into ~6 KB event CPIs flushed mid-instruction (SD-18), so the 32 KiB heap is never at risk whatever the event volume.
- **Bounded work on a leveraged market (CP05, 2026-11-30; `cu.rs`):** one leveraged fill ≈ 268k CU (1x ≈ 150k), one taker-cap halving ≈ 54k CU when IM binds.

  | Worst case | CU | Bound |
  |---|---|---|
  | `place_order`, 4 leveraged fills + 1 halving | 1,344,534 | `maxFills` = 4 (SD-03b), halvings = 1 (SD-03a) |
  | `place_order`, own order + 3 expired makers (leveraged) | 434,366 | |
  | `place_order`, 4 fills (1x) | 646,026 | |
  | `liquidate`, pair skipped + 1 book examination (leveraged) | 1,324,654 | 1 examination (SD-03c) |
  | `place_order`, 2 halvings needed → rejected | 186,137 | |
  | `floor_sweep`, 32 accounts (1x, no takeover) | 840,240 | page 32 |
  | `prepare_snapshot_chunk`, 32 accounts | 489,473 | page 32 |
  | `roll_page`, 32 accounts | 488,530 | page 32 |
  | `prepare_payout_chunk`, 32 accounts | 233,978 | page 32 |

  The owner's option (c) (2026-11-30): these bounds now, the per-fill and per-close cost optimised in CP06 to raise them.
- **Registration:** the 1,024th trader's first allocation (deposit + allocate in one transaction, full owner scan) costs 82,620 CU.

## 3. Compute budget (SD-03): EVM gas as a guide (superseded for the kernel by §3a)

Solana caps a transaction at **1,400,000 CU**. Gas and CU don't convert, so the table ranks risk using the EVM measurements; CP02 (micro-benchmarks) and CP05 (per instruction) replace the "risk" column with measured CU.

| Instruction | EVM measurement | Work scales with | Risk of exceeding 1.4M CU |
|---|---|---|---|
| `place_order`, taker, one fill | 70,992 gas (`BookGas.json`) | 1 maker × margin kernel (256-bit) | low |
| `place_order`, 4 fills over 2 levels | 132,861 gas | 4 makers | low–medium |
| `place_order` at default `maxFills = 8` | not snapshotted | 8 makers, each running the full admission math | **medium**: measure first in CP05 |
| `place_order`, 64 failing makers | 1,273,137 gas | 64 examinations (the max the EVM test uses) | **high**: the on-chain maximum will likely be lower than 64 (SD-03a if so) |
| resting placement (fresh / recycled slot) | 89,398 / 74,765 gas | constant | low |
| `cancel` | 59,792 gas | constant | low |
| `batch` cancel+replace | 136,263 gas | `maxBatchActions` | low–medium |
| `liquidate` | not snapshotted | `maxExaminations` + pair matching | **medium**: CP05 |
| `roll_page`, `floor_sweep`, `prepare_*_chunk` | not snapshotted | `maxAccounts` per call | chunk size set from measurement (CP05) |
| `submit_observation` | not snapshotted | one ed25519 check by introspection + ring update | low |
| oracle `on_report` | 113,254 gas (`oracle/deployments/gas.json`) | constant + registry reads | low |
| oracle `finalize_market` | per `gas.json` | CPI into the engine `settle` | low–medium |
| `finalize_many` (keeper client) | per `gas.json` | one confirmed transaction per market | CP07: independent per-item failure, no on-chain batch cap (SD-14) |

Other runtime limits to design for: 32 KiB default heap (up to 256 KiB on request), 4 KiB stack frames (avoid large values on the stack; zero-copy and `Box`), and a CPI depth of 4 (engine ← oracle ← CRE forwarder is depth 2–3).

## 4. Transaction size (SD-14): 1,232 bytes

Rough byte budgets, assuming one signature (64 B), a 32-byte blockhash and 32 B per account key without lookup tables:

| Transaction | Estimate | Verdict |
|---|---|---|
| `place_order` (~10 accounts, ~32 B args, compute-budget ixs) | ≈ 500 B | fits |
| `batch` at `maxBatchActions` | ≈ 500 B + ~24 B per action | fits for the current maximum; enforce on-chain |
| `create_market` with the listing inline | 3.6–4.4 KB listing pack (up to ~32 KB claim template) | **does not fit** → staged text (SD-15) |
| `submit_reviewed_proposal`, threshold 2 | 1,175 bytes, including a 23-byte evidence URI and compute budget | fits a signed legacy transaction; 3 signatures need 1,285 bytes (SD-14) |
| `submit_reviewed_proposal`, threshold 6 | 1,232 bytes with a 69-byte URI, shared digest and one address lookup table | signed v0 transaction executes at the exact packet limit; 7 signatures do not fit even with a 1-byte URI. Thresholds above 6 are rejected (SD-30). |
| `finalize_many` (client) | one transaction per id; largest keeper-journey packet 1,013 bytes | each item confirms independently; a failed CPI cannot undo another market (SD-14) |
| `on_report` (CPI from the forwarder; 114-byte Borsh payload) | 259-byte raw report: 109-byte CRE header/metadata + 32-byte account hash + four-byte length + payload | real CRE CLI local broadcast passes the 265-byte report limit with default limits enabled; official mock-forwarder journeys enforce 1,232-byte signed packets (SD-10) |

Reviewed-proposal URI budgets for the measured account set are below. Each extra signature adds 110 bytes (14 offset bytes, a 32-byte key and a 64-byte signature); all signatures share one digest. Sizes include the payer signature, compute budget and complete transaction encoding. The v0 column uses a per-market address lookup table containing the static instruction accounts, as in `threshold_packet_bound_with_lookup_table`.

| Threshold | Maximum URI bytes, legacy | Maximum URI bytes, v0 with lookup table |
|---|---:|---:|
| 1 | 190 | 256 |
| 2 | 80 | 256 |
| 3 | does not fit | 256 |
| 4 | does not fit | 256 |
| 5 | does not fit | 179 |
| 6 | does not fit | 69 |

The 256-byte on-chain URI cap is unchanged (SD-30). Clients need a lookup table above two signatures, and also for longer URIs below that threshold. Changes to the account list or transaction composition require remeasuring the signed packet.

## 5. Funding devnet

A devnet deploy needs, before any user activity:
- program rent and the temporary deploy buffer for 4 programs (unmeasured; see §2);
- **≈ 3.8 SOL per market** at the starting size;
- the services' fee runway: priority fees plus base fees per keeper and publisher transaction, measured in CP10.

Devnet airdrops are rate-limited, so the owner should arrange a funded deployer key before CP14.

## Native complete sets and OpenBook (CP08)

NativeConfig and NativeDexMarkets each allocate 105 bytes, OutcomeVault 403 bytes, and SpotAnchor 658 bytes, including Anchor discriminators. Classic SPL mints are 82 bytes and token accounts 165 bytes. The configured issuance cap remains at most 1e30 atoms; SPL independently limits operations, balances and supplies to u64. Amounts are six-decimal atoms, with one YES plus one NO backed by one collateral atom. External burns and donations may leave locked excess backing (SD-33/34).

Each pinned OpenBook market has an 848-byte market account, two 90,952-byte book sides and a 91,288-byte event heap, plus two token vaults. The devnet rent queries recorded for SD-12 total 1.4169607 SOL for both markets before trader accounts, Eros mints/accounts and transaction fees. This is observed devnet rent, not the older CP01 estimate formula. The complete existing 1,024 node slots per side are read without a new depth limit. Base lots are 1,000 atoms and quote lots one atom; OpenBook’s eight-event consume limit and i64 quantity fields are existing protocol limits (SD-37). No public-devnet spending was performed.

The native instruction CU table records the latest real-program workflow maxima, checked against `solana/snapshots/native-cu.json`. It includes all 15 native instructions and four oracle spot CPI paths, compares each at +5%, and enforces at least 10% transaction headroom below 1.4M CU. Engine CU limits and its snapshot are unchanged.

Measured native CU (CP08 deep-audit rerun, 2026-12-01; fresh pinned Agave 4.1.2 SBF workflows):

| Instruction | CU | Headroom below 1.4M |
|---|---:|---:|
| `eros_native::bind_market` | 35,142 | 97.49% |
| `eros_native::create_outcome_vault` | 44,612 | 96.81% |
| `eros_native::create_spot_market` | 35,872 | 97.44% |
| `eros_native::halt` | 6,245 | 99.55% |
| `eros_native::initialize_native` | 11,598 | 99.17% |
| `eros_native::materialize_scheduled_halt` | 6,079 | 99.57% |
| `eros_native::merge` | 29,714 | 97.88% |
| `eros_native::redeem` | 31,233 | 97.77% |
| `eros_native::register_dex_markets` | 17,181 | 98.77% |
| `eros_native::settle` | 6,064 | 99.57% |
| `eros_native::settle_invalid` | 6,057 | 99.57% |
| `eros_native::split` | 33,442 | 97.61% |
| `eros_native::sync_resolution` | 16,768 | 98.80% |
| `eros_native::view_issuance_open` | 12,263 | 99.12% |
| `eros_native::view_redeem_value` | 5,462 | 99.61% |
| `eros_oracle::create_market_spot` | 128,480 | 90.82% |
| `eros_oracle::finalize_market_spot` | 69,585 | 95.03% |
| `eros_oracle::halt_scheduled_spot` | 34,857 | 97.51% |
| `eros_oracle::void_market_spot` | 49,609 | 96.46% |

Largest complete native-suite transaction: **128,630 CU**, **90.81% headroom**. The oracle/venue suite covers 51 instructions and peaks at **114,640 CU** (**91.81% headroom**); engine worst case remains **1,242,890 CU** (**11.22% headroom**). All snapshots pass their existing +5% tolerances; none was rewritten. No bound was lowered to obtain these results.

The private-validator service round passes with both pinned official OpenBook source builds (SD-12). Its 20 recorded transactions (18 CLI writes plus two fixture collateral-funding transfers) total **553,543 CU** in the macOS-artifact run and **531,583 CU** in the Linux-artifact run; the keeper's second write performs different work. FOK arbitrage is the largest in both at **85,895 CU** (**93.86% headroom**). Each service receipt also asserts the existing 1,260,000-CU ceiling for 10% headroom. The 19 native instruction measurements above match exactly across the two artifacts.

## CP09 client capacity verification

CP09 changes no program bounds, economics, account allocation policy or CU snapshot. The dedicated validation run of `bash solana/scripts/cu-check.sh` passes the existing +5% tolerances: engine **1,242,890 CU / 11.22% headroom**, oracle/venue **114,640 / 91.81%** across 51 paths, and native **128,630 / 90.81%** across 19 paths. The Anchor, math/crate, testnet, forwarder and memo SBF logs contain zero frame-overflow diagnostics. The generated account-layout bridge is checked against compiler-derived Rust sizes/offsets.

The shared Solana adapter checks complete signed v0 packet size against **1,232 bytes** and uses real ALT contents when supplied. SDK signature/URI limits remain SD-30's existing bounds. The CP09 validator fixture extends only its temporary native ProgramData allocation by the loader's existing **10,240-byte minimum**, then verifies the entire unchanged ELF hash plus the separately allocated zero padding. This is a loader-verification fixture, not a change to program or market bounds.

The final dedicated real-validator adapter journey confirms eight transactions at **10,170 / 22,723 / 34,333 / 52,790 / 30,274 / 37,675 / 14,886 / 36,014 CU**, maximum **52,790 / 96.23% headroom**. The SDK panel transaction uses **23,360 CU** and the three-signature reviewed proposal **66,747 CU / 95.23% headroom**. With a 256-byte evidence URI, the complete signed reviewed packet is **1,520 bytes without an ALT** (refused), and **1,089 bytes with its actual activated ALT** (accepted). These measurements do not replace the standing leveraged worst cases above. Exact commands and coverage are recorded in the CP09 validation receipt.

## CP10 service fee accounting

CP10 changes no program, canonical IDL, account capacity, instruction bound or CU snapshot. Service transactions simulate unsigned messages against the existing 1,400,000-CU maximum, apply the explicitly configured integer margin, and refuse a request that cannot fit. The final signed message is priced by RPC; the priority fee is capped by the operator's per-unit, per-transaction and remaining aggregate allowance. Required configuration also supplies a transaction-count cap and minimum SOL reserve. These are operator spending budgets, not new protocol fees or changed program limits (SD-38).

Reservations are durable before sending and remain charged against the configured budget after expiry; this intentionally understates remaining allowance. Runway uses integer lamports and explicit transactions-per-hour estimates. No service transfers funds to replenish another role. The example supervisor has zero allowances and must be configured explicitly before it can sign. Runtime simulation and local workflow measurements do not replace the existing CU snapshots. Production provider pricing, history retention and live service runway remain unverified without the requested provider credentials.
