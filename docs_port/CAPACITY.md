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
- Stop at a **maximum of 16,384 live orders per market**. The owner approves or changes this number.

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
| `MarketText` per market (oracle) | up to ≈ 40 KB | claim templates may be up to `MAX_CLAIM_BYTES = 32,768`; current packs are 3.6–4.4 KB. Staged in chunks (SD-15). |
| Program data | **unmeasured.** The EVM engine runtime is 122,737 B; SBF binaries are usually several times larger | a deploy also needs a temporary buffer account of the same size, so budget about 2× program size × 6.96 SOL/MB during deploys (CP14) |

## 3a. Measured kernel compute units (CP02)

Measured by `cargo test -p eros-math-bench --test cu -- --nocapture` after `cargo-build-sbf --tools-version v1.57 --manifest-path tests/math-bench/Cargo.toml`. Run in LiteSVM 0.15.2 with its Agave crates pinned to **4.1.2**, the same runtime as the pinned CLI. Each workload is one instruction in its own transaction (1.4M CU limit requested). The numbers include about 218 CU of entrypoint overhead.

| # | Workload | CU |
|---|---|---|
| 1 | `mul_div` on the 512-bit path | 3,790 |
| 2 | `sqrt_up` of a 255-bit value | 14,983 |
| 3 | `side_margin`, leveraged (10^6 lots, q = 0.6, 29 days) | 43,946 |
| 4 | `side_margin`, 2^40 lots (full-backing path) | 11,051 |
| 5 | `tail` (ε′, Cantelli k) | 11,605 |
| 6 | premium `cumulative`, 3,600 s across a funding stop and a surcharge boundary | 61,010 |
| 7 | array `twap` over 64 samples | 163,966 |
| 8 | `admit`, 3-order book (two side margins + `e_min`) | 89,169 |
| 9 | `safe_taker_cap`, 11 halvings all rejected | 519,032 |
| 10 | fill + both deficits + reserve slacks | 12,183 |
| 11 | liquidation size estimate + bankruptcy tick | 23,302 |
| 12 | `safe_taker_cap`, 41 halvings | **> 1,400,000 (fails)**, see SD-03a |

What this means for CP05:
- A taker examining the default 8 makers, each with an admission check, costs roughly 8 × 90k ≈ 720k CU, so it fits.
- The EVM's 64-maker worst case (≈ 5.8M CU) and the full taker-cap halving search don't fit. SD-03 and SD-03a decide the on-chain bounds.
- The engine must compute TWAPs with the O(1) cumulative form (`twap_from_cum`), never the array scan (#7).
- Build-time finding: the SBF linker reports stack-frame overflows as "Error:" lines but `cargo-build-sbf` still **exits 0**. The bench originally overflowed its 4 KiB frame (4,608 bytes) and failed at runtime with "Access violation in stack frame". CI now fails the SBF job on those messages.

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

Program size: 1,473,856 bytes (`anchor build`). Compute units are per transaction (one program instruction plus a compute-budget instruction), from `solana/snapshots/engine-cu.json` (`cargo test -p eros-engine-tests --test cu`; keys are deterministic so the numbers repeat exactly). The limit is 1,400,000; CI fails on growth above 5%.

| Instruction (scenario) | CU |
|---|---|
| `place_order (worst: 8 fills)` | 1,231,572 |
| `place_order (worst: 2 self + 3 expired + 3 fills)` | 634,369 |
| `place_order` | 209,985 |
| `floor_sweep` | 93,564 |
| `place_order (rest)` | 76,741 |
| `deposit+allocate` | 62,994 |
| `batch` | 58,720 |
| `cancel` | 58,375 |
| `release` | 54,897 |
| `initialize_global` | 52,471 |
| `roll_page` | 40,580 |
| `liquidate` | 39,999 |
| `deposit+allocate_reserve` | 38,085 |
| `cancel_all` | 37,932 |
| `allocate` | 34,109 |
| `finish_rollover` | 31,873 |
| `sample_perp` | 26,333 |
| `prepare_snapshot_chunk` | 26,268 |
| `prepare_payout_chunk` | 24,115 |
| `begin_rollover` | 23,107 |
| `deposit` | 22,760 |
| `init_market_accounts` | 20,918 |
| `claim` | 20,619 |
| `claim_trader` | 20,504 |
| `withdraw_keeper` | 19,950 |
| `materialize_scheduled_halt` | 18,140 |
| `submit_observation` | 16,718 |
| `create_market` | 16,276 |
| `activate_market` | 16,041 |
| `withdraw` | 14,923 |
| `allocate_reserve` | 13,976 |
| `halt` | 13,133 |
| `finish_preparation` | 11,274 |
| `settle` | 10,256 |
| `settle_invalid` | 10,244 |
| `raise_hazards` | 8,938 |
| `stage_risk_params` | 8,858 |
| `redeem_reserve` | 8,850 |
| `write_params` | 8,646 |
| `capture_invalid_price` | 8,427 |
| `withdraw_fees` | 8,357 |
| `clear_reduce_only` | 7,825 |
| `request_reduce_only` | 7,825 |
| `withdraw_treasury` | 6,300 |
| `reserve_notice` | 5,940 |
| `view_claim_atoms` | 5,760 |
| `view_status` | 5,560 |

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
| `finalize_many` (keeper batch of 4, `FINALIZE_BATCH_MAX`) | per `gas.json` | 4 × finalize + CPIs | **medium**: CP07 |

Other runtime limits to design for: 32 KiB default heap (up to 256 KiB on request), 4 KiB stack frames (avoid large values on the stack; zero-copy and `Box`), and a CPI depth of 4 (engine ← oracle ← CRE forwarder is depth 2–3).

## 4. Transaction size (SD-14): 1,232 bytes

Rough byte budgets, assuming one signature (64 B), a 32-byte blockhash and 32 B per account key without lookup tables:

| Transaction | Estimate | Verdict |
|---|---|---|
| `place_order` (~10 accounts, ~32 B args, compute-budget ixs) | ≈ 500 B | fits |
| `batch` at `maxBatchActions` | ≈ 500 B + ~24 B per action | fits for the current maximum; enforce on-chain |
| `create_market` with the listing inline | 3.6–4.4 KB listing pack (up to ~32 KB claim template) | **does not fit** → staged text (SD-15) |
| `submit_reviewed_proposal`, threshold 2 (devnet params) | payload ~200 B + URI ≤ 256 B (`MAX_EVIDENCE_URI_BYTES`) + 2 × ~144 B Ed25519 entries + ~10 accounts | **tight (≈ 1.1 KB)**: needs an address lookup table; the Ed25519 entries should point at the digest in the main instruction instead of copying it |
| `finalize_many` × 4 (`FINALIZE_BATCH_MAX = 4`) | ~6 accounts per market | fits only with a lookup table; CP07 measures |
| `on_report` (CPI from the forwarder; report 256 B v1 + metadata) | built by CRE | CRE decides; the receiver's accounts must be minimal |

## 5. Funding devnet

A devnet deploy needs, before any user activity:
- program rent and the temporary deploy buffer for 4 programs (unmeasured; see §2);
- **≈ 3.8 SOL per market** at the starting size;
- the services' fee runway: priority fees plus base fees per keeper and publisher transaction, measured in CP10.

Devnet airdrops are rate-limited, so the owner should arrange a funded deployer key before CP14.
