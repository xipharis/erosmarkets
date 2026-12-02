# Spec deltas: where Solana forces a different mechanism

Every place the port can't do exactly what the EVM code does is listed here. **Economics never change**: units (Q, lots, ticks), DEC-01..DEC-14, rounding directions and the invariants in `docs/spec/risk_spec.md` stay exactly as they are. A delta changes *mechanism* only, unless it's marked as needing owner approval.

Each delta lists the tests that must prove it, by test-function name, together with the checkpoint that writes them. `python3 solana/scripts/check_deltas.py` requires unique headings in numeric/suffix order and reports which named tests exist yet. It fails for a missing test once its owning checkpoint is `done`; future checkpoints remain pending until CP15, when `--strict` must pass.

Status values: `proposed` (chosen by the agent, conservative, no approval needed) · `needs-approval` (waits for the owner; work that depends on it is blocked) · `approved` / `rejected` (owner decision, with date).

---

### SD-01 · Block number → slot
- **EVM:** an order's `expiryBlock` (executable while `block.number <= expiryBlock`), the same-block guards in `samplePerp`/`activatePricing` (`SameBlockBookSample`), and `maxLiqLotsPerBlock` / `liquidationBlockBudget`.
- **Solana:** use `Clock::slot` in all three. Expiry is stored as `u64` slots (EVM used `u32` blocks, but Solana slot numbers are already ~4e8 and grow ~2.5/s). Sampling allows at most one book sample per slot. The liquidation budget is per slot.
- **Reason:** Solana has no block number; the slot is the unit of block production.
- **Alternatives:** unix timestamps (rejected: several slots share a second, which would weaken the per-block guards); the block height from `getBlockHeight` (rejected: not available on-chain).
- **Chosen:** slots, same semantics. A user-facing "expires in N blocks" becomes N slots; the UI shows time using ~400 ms per slot.
- **Spec:** book_interface (order expiry); risk_spec "Liquidation algorithm and failure rules"; `BookDepthSampler`.
- **Tests:** `order_expiry_is_inclusive_of_expiry_slot` (CP03), `second_book_sample_in_same_slot_is_rejected` (CP05), `liquidation_lots_budget_resets_each_slot` (CP04).
- **Approval:** no. **Status:** proposed.

### SD-02 · `block.timestamp` → `Clock::unix_timestamp` with a monotonic guard
- **EVM:** `block.timestamp` never goes backwards between blocks. Stages (T−12.5 h, T−12 h, T−1 h, halt), freshness, funding accrual, liveness and deadlines all read it.
- **Solana:** `Clock::unix_timestamp` is a stake-weighted estimate. It is close to wall time, but strict monotonicity across slots isn't something the program should rely on.
- **Chosen:** each `Market` (and each oracle `Resolution`) stores `last_economic_time`. Every mutating instruction uses `now = max(clock.unix_timestamp, last_economic_time)` and writes it back; read-only views derive the same monotonic time without persisting it. Observation checks are unchanged (`FutureTimestamp` if `observedAt > now`; `BackwardsObservation`/`BadTimestampOrder` as before). A clock that moves backwards therefore can't reopen a stage or reverse accrual.
- **Alternatives:** trust the raw clock (rejected: a regression could re-enable trading after a stage boundary); slot-derived time (rejected: slot duration varies).
- **Spec:** risk_spec "Time-derived rules and bounded reconciliation", "Separate clocks and one immutable economic halt".
- **Tests:** `clock_regression_cannot_reopen_wind_down_stage` (CP04), `funding_accrual_never_negative_under_clock_regression` (CP04).
- **Approval:** no. **Status:** proposed.

### SD-03 · Gas → compute units; bounded work per instruction
- **EVM:** the work in one call is bounded by caller parameters (`maxFills`, `maxExaminations`, `maxAccounts`, `maxPages`) and by gas. Worst measured case: a taker examining 64 failing makers costs 1,273,137 gas (`contracts/snapshots/BookGas.json`).
- **Solana:** at most 1.4M compute units per transaction (requested with ComputeBudget), a 32 KiB default heap (up to 256 KiB on request) and 4 KiB stack frames.
- **Chosen:** keep every bound as a parameter, with the same meaning. CP02 and CP05 measure CU per unit of work, and each bound gets an on-chain maximum that fits with a margin. The engine default `maxFills = 8` is kept if it fits. **Lowering any default or maximum below its EVM value needs owner approval**, recorded as a sub-delta (SD-03a, …) with the measurement. Hot paths avoid heap allocation; large structs are zero-copy or boxed.
- **Spec:** book_interface (bounded match); risk_spec "Halt work: constant-size freeze, later bounded account work".
- **CP05, measured:** see SD-03b (taker examinations) and SD-03c (liquidation examinations). Sweeps keep the EVM page of 32: measured on a 1x market with 34 positions, `floor_sweep` 840,240 CU, `prepare_snapshot_chunk` 489,473, `roll_page` 488,530, `prepare_payout_chunk` 233,978 (`every_instruction_fits_and_matches_the_snapshot`). The floor sweep's takeover branch (leveraged deficient accounts) was absent from that measurement and the original CP06 fuzz generator. The deep-audit fix adds a measured takeover workflow to `every_instruction_fits_and_matches_the_snapshot`; the fuzz generator now also sends floor sweeps across the floor boundary.
- **CP06 CU optimisation (2026-11-30, owner: "I want this optimization to happen"). This is not a delta: every result is bit-identical, and no stored width changes.**
  - (1) `_pricingContext` is memoised per instruction from the end of `risk_begin_action`. Every method that writes one of its inputs empties the memo. Debug builds recompute and assert equality on each hit. CI also rebuilds the SBF engine with `--config 'profile.release.package.eros-risk.debug-assertions=true'` and runs the engine workflows against that artifact. The `EROS_MEMO_SBF` test run verifies that the assertion text exists in the artifact and grants 4× CU for recomputation overhead; normal release workflows and CU snapshots retain the real 1.4M limit. Assertions are enabled for the risk crate because enabling them in Anchor's generated account deserializers exceeds the SBF stack limit.
  - (2) `eros_math::num` computes divide, remainder, multiply, `mul_div`, `mul_div_up` and `sqrt` natively when the operands fit 64 or 128 bits, and does 64-bit-limb long division when only the divisor fits 64 bits. Otherwise it uses the 256/512-bit path. Unsigned division and Rust's truncating signed division are the same operation at every width, and `i128::MIN / -1` takes the 256-bit path. The proptest `fast_paths.rs` checks every width mix against the 256/512-bit operations.
  - Measured (`engine-cu.json` rewritten):

    | Case | Before | After |
    |---|---|---|
    | Leveraged 4 fills + 1 halving | 1,334,025 CU | 556,382 CU |
    | Leveraged liquidation, 1 examination | 1,318,434 CU | 656,873 CU |
    | `roll_page` (32 accounts) | 488,824 CU | 281,222 CU |
    | `floor_sweep` (32 accounts) | 838,286 CU | 357,488 CU |

  - With the costs this low, the owner raised the bounds on 2026-11-30:
    - `maxFills` 4 → 8 (SD-03b)
    - halvings 1 → 8 per instruction (SD-03a)
    - liquidation examinations 1 → 3 (SD-03c)
    - rollover pages 2 → 4 (SD-03d)
    - new batch bounds (SD-03e)
- **CP07 final snapshot:** the approved work bounds are unchanged. Fresh SBF measurements are 1,228,275 CU for the single order (12.27% headroom), 1,176,058 for liquidation (16.00%), 1,194,476 for the batch (14.68%) and 1,125,273 for four 1x rollover pages (19.62%; one page per call since the deep audit, SD-03d). `cu-check.sh` now enforces at least 10% headroom as well as snapshot +5%; it also covers all 51 oracle/venue instructions, whose largest measured transaction is 114,644 CU (deep-audit rerun, 2026-12-01).
- **Tests:** `every_instruction_fits_and_matches_the_snapshot` (CP05), `excessive_fill_and_liquidation_budgets_are_refused` (CP06).
- **Approval:** the owner approved the measured bounds on 2026-11-30 (SD-03a–e). **Status:** approved.

### SD-03a · The taker-cap halving search doesn't fit one transaction (measured in CP02)
- **EVM:** `OrderAdmissionMath.safeTakerCap` halves an order up to 64 times, running a full admission check each time (two side margins plus `e_min`), until a size passes. Gas grows with the number of halvings, but the call completes.
- **Solana (measured, `tests/math-bench`, Agave 4.1.2 runtime via LiteSVM 0.15.2):**
  - one admission check ≈ 89,000 CU;
  - one halving ≈ 47,000 CU (11 halvings = 519,032 CU);
  - a 2^40-lot request that needs 41 halvings **exceeded the 1.4M CU transaction cap** in CP02. After the CP06 fast paths it costs 1,210,999 CU on its own (case 12 of `every_kernel_workload_fits_and_reports_compute_units`, now asserted to fit). The deep-audit rebuild measures 1,210,893 CU. The added 64-halving workload (case 13, a resting ask and coverage rejection above the margin domain) exhausts 1.4M CU; its native run confirms exactly 64 halvings. The on-chain cap stays 8 halvings, because a taker also fills.
- **Options for CP05:**
  - (a) Cap on-chain halvings at what fits (≈ 20 after the instruction's other work). Larger requests are rejected with `BelowMinSize` if no size passes within the cap.
  - (b) The client computes the safe size off-chain with the same kernel (the preview package) and submits it. On-chain, the program checks that one size (one admission, ≈ 89k CU) plus at most a few halvings.
  - (c) Keep 64 halvings and split the work over several transactions (rejected: an order's admission must be atomic).
- **Chosen:** (a). The economics are unchanged: every size that executes still has the all-prefix proof. Only the automatic down-sizing range shrinks.
- **Spec:** risk_spec "Admission, maintenance and per-account concentration"; book_interface (taker permit).
- **CP06, parity:** `known_divergence_taker_bounds` pins the remaining halving difference: an 896,000,000-lot request needs 9 halvings, so EVM fills 1,750,000 lots and Solana rejects with no state change. `raised_work_bounds` covers an 8-maker sweep and a 3-place batch whose places consume 3 + 3 + 2 halvings; all state columns match EVM.
- **Tests:** `every_instruction_fits_and_matches_the_snapshot` (CP05: its journey `oversized_taker_request_rejected_or_downsized_within_budget` downsizes 2^30 − 1 lots by exactly 8 halvings and rejects 2^31 − 1), `batch_places_share_the_halving_budget` (CP06). Parity: `known_divergence_taker_bounds` (896,000,000 lots need 9 halvings: EVM fills 1,750,000; Solana rejects).
- **Approval:** **yes**. On 2026-11-29 the owner chose **(a)**: keep automatic down-sizing on-chain, but cap the number of halvings at what fits in one transaction, alongside the rest of the instruction's work. **CP05 measured (2026-11-30, SBF build in LiteSVM):** one halving costs ≈ 54k CU when IM binds (≈ 8k when the deficit cap binds); with `maxFills` = 4 leveraged fills (SD-03b) a taker costs 1,288,905 CU with no halving and 1,344,534 CU with one, and fails with two. **The cap is 1** (`MAX_HALVINGS`, `state.rs`). A request that finds no passing size within it is rejected with the reason its last size failed (as EVM `_halve`; `BelowMinSize` only when the size falls below the minimum), not shrunk further. Clients size orders with the preview kernel (SD-20). **CP06 (2026-11-30):** after the CU optimisation (SD-03 note) a halving costs ≈ 37k CU. **The cap is 8 halvings per instruction**, shared by every place of a batch (SD-03e). 8 leveraged fills plus 8 halvings measure 1,228,221 CU (12% headroom). The owner approved 8 on 2026-11-30, which replaces the CP05 value of 1. **Status:** approved.


### SD-03b · Taker examinations: `maxFills` = 8 on-chain (measured)
- **EVM:** `BookRiskEngine` opens its book with `_initBook(8)`: a taker examines at most 8 makers.
- **Solana (measured in CP05, SBF build in LiteSVM, Agave 4.1.2):** on a 1x market a fill costs ≈ 150k CU (8 fills 1,229,528 CU). On a leveraged market (calibrated 5x profile) a fill re-runs the maker and taker margin and coverage checks and costs ≈ 268k CU: 4 fills 1,244,439–1,288,905 CU, 5 or more exceed the 1.4M CU transaction limit.
- **Chosen:** CP05 opened every book with `max_fills = 4`. **CP06: the EVM value 8** (`DEFAULT_MAX_FILLS`), now that a leveraged fill costs ≈ 104k CU (8 fills + 8 halvings: 1,228,221 CU). A taker asking for more is refused with the book's `BadMaxFills`, as on EVM. A batch has its own fill bound (SD-03e). The economics are unchanged: a taker's remainder rests (LIMIT) or is dropped (IOC) as for any other bound, and the next transaction continues.
- **Alternatives:** keep 8 and let leveraged takers fail (rejected: a max-work order must fit); optimise the per-fill cost first (deferred to CP06 by the owner).
- **Spec:** risk_spec "Time-derived rules and bounded reconciliation" (64 examinations), book_interface (bounded match).
- **Tests:** `every_instruction_fits_and_matches_the_snapshot` (CP05), `every_recorded_event_reaches_a_flushed_batch_in_order` (CP05). Parity: `known_divergence_taker_bounds` (a 5-maker sweep, now identical on both chains).
- **Approval:** yes. On 2026-11-30 the owner chose option (c): lower to 4 now, and optimise the per-fill cost in CP06 to raise it back. After the optimisation the owner approved the EVM value, 8 (2026-11-30). The bound is no longer below EVM. **Status:** approved.

### SD-03c · Liquidation examinations: at most 3 per call on-chain (measured)
- **EVM:** `liquidate(…, maxExaminations, …)` accepts up to `MAX_EXAMINED` = 64, and the production book bounds the forced IOC at its `maxFills` = 8.
- **Solana (measured in CP05):** a leveraged liquidation that checks a pair and closes into the book costs 1,324,654 CU at one examination and exceeds 1.4M CU at two.
- **Chosen:** the program refuses `max_examinations > 3` (`MAX_LIQ_EXAMINATIONS`; 1 in CP05) with the engine's `BadWorkBudget`, before any work. **CP06 measured:** each examination that closes costs ≈ 260k CU. Three closing examinations measure 1,176,049 CU (16% headroom), and four exceed the limit (1,438,760). The call stays resumable: a keeper sends one liquidation per maker. Eligibility, pair-then-book-then-takeover order, prices and fees are unchanged.
- **Alternatives:** keep 64/8 and let calls fail (rejected); optimise the per-close cost first (deferred to CP06).
- **Spec:** risk_spec "Liquidation algorithm and failure rules".
- **Tests:** `every_instruction_fits_and_matches_the_snapshot` (CP05), `a_keeper_with_no_deposit_liquidates_then_withdraws_its_fee` (CP05). Parity: `known_divergence_liquidation_examinations` (four examinations close 2,000 lots against four bids on EVM and are refused with `BadWorkBudget` on Solana).
- **Approval:** yes. On 2026-11-30 the owner chose option (c): lower the cap now, and optimise the per-close cost in CP06. After the optimisation the owner approved 3 (2026-11-30). **Status:** approved.

### SD-03d · Rollover batch: one page per `roll_pages` call (measured)
- **EVM:** `RolloverBatcher.rollover(…, maxPages)` accepts 1..=32 pages of 32 participants per call.
- **Solana (measured in CP05):** one page of 32 participants with positions costs 488,530 CU (`every_instruction_fits_and_matches_the_snapshot`); two full pages of 32 cost 661,568 CU without positions (`roll_pages_leaves_the_same_market_state_as_single_steps`). Two pages with positions plus begin and finish ≈ 1.05M CU; three exceed the 1.4M CU limit.
- **Chosen:** `roll_pages` accepts `max_pages` = 1 (`MAX_ROLL_PAGES`; 2 in CP05, 4 in CP06; `InvalidBounds` beyond), with the EVM helper's (epoch, work, cursor) guards (`StaleSnapshot`) and progress checks (`InvalidProgress`). A rollover of 1,024 participants takes 32 calls instead of 1; each resumes from the cursor. **CP06 measured:** 4 full pages of 32 1x participants holding positions cost 1,125,273 CU. **Deep audit (2026-12-01):** one page of 32 leveraged participants costs up to 885,932 CU, so two such pages need about 1.77M CU and the 4-page bound could fail on a leveraged market. Stopping early on a CU budget is not possible: `sol_remaining_compute_units` is behind a runtime feature that is not active on mainnet (nor in LiteSVM's mainnet set). One page per call measures 900,680 CU on the leveraged market (`roll_pages (leveraged market, max pages)`, 35% headroom). The single-step `begin_rollover`/`roll_page`/`finish_rollover` are unchanged.
- **Alternatives:** keep 32 and let large batches fail (rejected).
- **Spec:** risk_spec "Epoch rollover is a real state" (bounded sweep); MAPPING `RolloverBatcher`.
- **Tests:** `roll_pages_batches_a_rollover_under_stale_snapshot_guards` (CP05), `roll_pages_leaves_the_same_market_state_as_single_steps` (CP05).
- **Approval:** yes: a maximum below the EVM value (SD-03 rule). The owner approved 2 pages per call on 2026-11-30, then 4 after the CP06 optimisation (2026-11-30), then 1 after the deep audit's leveraged measurement (2026-12-01). **Status:** approved

### SD-03e · Batch bounds: at most 3 places and 6 fill steps per `batch`, sharing one halving budget (measured)
- **EVM:** `Book.batch` bounds a batch at `maxBatchActions = min(maxFills, 32)` actions and the places' `maxFills` sum at `maxFills`. Each place runs its own admission, with up to 64 halvings.
- **Solana (measured in CP06, after the CU optimisation):**
  - With `maxFills` = 8 and 8 halvings, a batch could still examine 8 makers and halve 8 times per place, and each place's admission adds ≈ 86k CU.
  - 4 places × 2 fills + 8 halvings measure 1,486,415 CU, over the limit; 4 places with 4 halvings each measure 1,477,249.
- **Chosen (owner, 2026-11-30, option A):**
  - `batch` takes at most 3 places (`MAX_BATCH_PLACES`), and the places that can match may examine at most 6 makers in total (`MAX_BATCH_FILLS`, the sum of their `max_fills`; post-only places count none, as the book's `requestedSteps`).
  - All places of one instruction share `MAX_HALVINGS` = 8: a place finds whatever budget the earlier places left, and is rejected for its last size's reason if no size passes within it.
  - Both bounds refuse with `BadArgument` before any work. A single `place_order` keeps 8 fills and 8 halvings.
  - The full 8-action worst case includes 5 cancels before 3 places × 2 fills + 8 halvings: **1,242,890 CU** (11.22% headroom, deep-audit rebuild). The earlier 1,194,416 CU measurement omitted the cancels.
- **Alternatives:** (B) 4 places, 6 fills and 4 halvings per batch (1,134,988 CU); keep 4 places with 6 fills and 8 halvings (1,280,895 CU, under 10% headroom).
- **Spec:** book_interface (batch); risk_spec "Admission, maintenance and per-account concentration" (the halving search).
- **Tests:** `max_size_batch_fits_one_transaction` (CP06: 5 cancels + 3 places fit; a 4th place, a 7th fill step and a 9th action are refused), `batch_places_share_the_halving_budget` (CP06), `every_instruction_fits_and_matches_the_snapshot` (CP06: the batch at its bounds).
- **Approval:** **yes**, the owner chose option A on 2026-11-30. **Status:** approved.

### SD-04 · Code-store factory and code hashes → one program, verifiable builds, upgrade authority
- **CP09 verification:** manifest v2 requires independent cluster/genesis, canonical program IDs, exact ELF SHA-256/lengths, upgrade authorities and ALT addresses. It checks program/ProgramData loader owners, variants and PDA, including the fixed 45-byte header's reserved optional-authority field. Hash the complete pinned ELF including trailing zeroes; separately allocated tail bytes must all be zero. Account owners/discriminators, PDA/mint/configuration/ALT identities and finalized slot/blockhash are reread. The live fixture extends native ProgramData through the official loader to exercise padding. Local build receipts are not public reproducible-build attestations; CP14 retains that obligation. `manifest_verifier_rejects_program_hash_mismatch` is this SD-04 obligation (called SD-03 in the CP09 owner checklist).
- **EVM:** each market is a new contract created from code split across `EngineCodeStore` + `EngineCodeStoreTail` (Monad's 128 KiB limit). `MarketFactory` checks the creation-code hash; the manifest pins each contract's `codehash`.
- **Solana:** one deployed `eros-engine` program serves every market. `create_market` creates accounts, not code. The manifest pins each program's **verifiable-build hash** and **upgrade authority** instead of a `codehash`.
- **Trust difference:** an EVM market's code can never change. A Solana program can be upgraded by its upgrade authority. **Chosen:** upgradeable on devnet, with the authority recorded in the manifest and moved to the owner's multisig (CP14). Freezing (`--final`) or a timelocked upgrade policy is an owner decision before any mainnet discussion (CP15).
- **Spec:** risk_spec "Custody and isolation"; deployment manifest.
- **Tests:** `create_market_rejects_listing_hash_mismatch` (CP05), `manifest_verifier_rejects_program_hash_mismatch` (CP09).
- **Approval:** yes, for the production upgrade policy (not needed for devnet work). **Status:** needs-approval (production policy only).

### SD-05 · Order book storage: fixed-capacity slab in a keypair account
- **EVM:** `Book.orders` is a growable array (24-bit slots, ~16.7M) on Monad's page-priced storage, laid out so slots never return to zero (MIP-8).
- **Solana:** the book is one zero-copy account: bitmaps, 1000×2 levels and an order slab with a free list and per-slot generation. Order ids stay `gen << 24 | slot`. The account is created by the client at a keypair address, because a PDA can't be created above 10 KiB in one instruction.
- **Chosen:**
  - Start with a modest capacity and **grow the slab with `realloc` on demand** (permissionless `grow_book`, paid by the caller, ≤ 10 KiB per instruction), up to a maximum.
  - A full book returns `BookFull`, the existing error. It never panics.
  - The MIP-8 "never return to zero" tricks are dropped: rent is paid once per account, and per-slot writes cost no extra.
  - Proposed numbers are in `CAPACITY.md`.
- **Alternatives:** one PDA per order (rejected: matching would need every maker's account listed in the transaction).
- **Spec:** book_interface (order ids, generations, `BookFull`).
- **Tests:** `retired_generation_slot_is_never_reissued` (CP03), `book_full_returns_typed_error_and_keeps_state` (CP03), `grow_book_preserves_live_orders_and_ids` (CP05).
- **Approval:** yes, for the **maximum** live-order capacity, because it is a user-visible limit the EVM book doesn't have. The owner approved a **maximum of 16,384 live orders per market** on 2026-11-29 (`CAPACITY.md` §1). **Status:** approved.

### SD-05a · Lifetime resting-order cap per book (u8 generation)
- **EVM:** an order id is `gen << 24 | slot` with a 24-bit slot space and growable storage, so a book can rest about 4.3B orders over its life.
- **Solana:** `Order.gen` is a `u8` and a slot retires once its generation reaches `MAX_GEN` (255), so ids are never reissued. A 16,384-slot book (the SD-05 maximum) can therefore rest about **16,383 × 256 ≈ 4.19M orders over its whole life**. After that every resting remainder fails `BookFull`, with no recovery. A maker requoting about 1.6 times a second exhausts it within a 30-day market.
- **Why:** the generation keeps stale ids from cancelling or filling a newer order in a recycled slot; retiring at `MAX_GEN` is what makes an id unique for the book's life.
- **Planned fix (required before mainnet):** widen the generation into the spare id bits. Slots fit in 14 bits (≤ 2^14), so `gen << 14 | slot` gives an 18-bit generation (≈ 1.07B lifetime rests per book), with an id-format delta and a migration note for clients.
- **Tests:** `retired_generation_slot_is_never_reissued` (CP03: exhausts every generation of a two-slot book and asserts `BookFull`).
- **Approval:** the owner approved this bound for devnet on 2026-12-01, with the widening as a required pre-mainnet item (CP15). **Status:** approved.

### SD-06 · Trader table: up to 1024 rows in one zero-copy account
- **EVM:** per-trader state lives in mappings keyed by address (`RiskStorage.Account`, frozen values, claims, keeper Q, reservations); `maxTraders = 1024` in v1.
- **Solana:** a `TraderTable` keypair account with one row per trader id, plus a `TraderIndex` PDA `(market, owner) → id`. Matching can touch any maker's row without listing it in the transaction, as on EVM. The table grows by one row (≈ 656 B) on each trader's first `allocate`, and that trader pays the rent.
- **Spec:** risk_spec "Authoritative state", "Canonical state names and counter widths".
- **Tests:** `first_allocate_registers_trader_and_grows_table` (CP05), `trader_1025_is_rejected_like_evm` (CP05).
- **Approval:** no (the 1024 limit is unchanged). **Status:** proposed.

### SD-07 · Observation rings in their own account
- **EVM:** `ObservationStore` keeps 3 series × 1024 cumulative checkpoints in storage mappings.
- **Solana:** same rings, in an `ObservationStore` zero-copy keypair account (~344 KB, `CAPACITY.md`). Ring length 1024 is unchanged, so the TWAP windows (60/300/900 s) behave identically.
- **Tests:** `twap_windows_match_reference_after_ring_wrap` (CP04).
- **Approval:** no. **Status:** proposed.

### SD-08 · EIP-712 + ECDSA → ed25519 over a domain-separated digest
- **CP09 SDK:** panel, reviewed-proposal and observation digests use canonical generated Borsh codecs and match the existing CP07 vectors. Kit message signers produce ed25519 signatures; the SDK builds the same-instruction shared-digest precompile layout, sorts raw public keys and refuses duplicate keys/different digests. Real validator transactions consume these SDK signatures. FeedSpec hashing/encoding remains ABI + Keccak; Solana signing and base58 claim rendering do not change that algorithm.
- **EVM:** price observations (`submitObservation`), panel results, panel proposals, reviewed proposals and committee signatures are EIP-712 typed data signed with secp256k1 and recovered with `ecrecover`. The domain includes `chainId`; CRE reports carry `monadChainSelector`.
- **Solana:**
  - Signers hold **ed25519** keys.
  - The signed message is `sha256(domain || borsh(payload))`, where `domain = sha256("eros:" || purpose || program_id || cluster_tag || version)`.
  - Verification introspects the **Ed25519 precompile** instruction in the same transaction, checking the exact instruction index, offsets, public key and message bytes.
  - Committee signers must be strictly ascending by their 32-byte public keys. After precompile verification, committee validation preserves EVM error names and precedence: `NotEnoughSignatures`, `SignersNotSorted`, then `NotCommitteeMember` for an unknown/revoked member (the key is logged). Invalid cryptography is rejected by the precompile before the oracle runs.
  - `monadChainSelector` becomes the Solana cluster tag for EIP-712 domains, and the **CRE Solana chain selector** for CRE reports (devnet `16423721717087811551`, per the CRE Solana guide, updated 2026-10-19).
  - `solana/scripts/oracle_sig_vectors.ts` independently encodes the Borsh payload/domain and signs with Node Ed25519; public vectors are stored under `solana/programs/eros-oracle/vectors/`. Rust checks exact digests, real precompile acceptance and mutations of payload/key/domain/offsets.
- **Alternatives:** keep secp256k1 through the `secp256k1_recover` syscall (rejected: non-native keys and wallets, higher CU, and no benefit once the services are re-keyed anyway).
- **CP04/CP05 implementation:** for price observations, `domain = sha256("eros:" || "observation" || program_id || cluster_tag || version)` with version 1 as u32 little-endian, and the signed message is `sha256(domain || payload)`, the payload being the observation's fixed 280-byte encoding (equal to the Borsh encoding of `ObservationArgs`, and carrying the market id). The cluster tag is `Global.cluster_tag`, set by `initialize_global` from its argument (nonzero; from the deployment manifest, never a constant in code). The engine stores the domain when the market is created and derives the message itself; `submit_observation` refuses any signed digest that is not this observation's own (`BadSignature`), and the program verifies the ed25519 signature over the same bytes (`BadSignatureInstruction` otherwise). Both use `eros_risk::pricing::{observation_domain, observation_message}`.
- **Tests:** `observation_signed_for_other_market_or_cluster_is_rejected` (CP05), `a_signed_panel_result_routes_post_t_markets` (CP07), `reviewed_proposals_require_ordered_active_committee_signers` (CP07), `independent_ts_signatures_bind_payload_key_domain_and_offsets` (CP07), `a_signature_over_any_other_observation_or_market_is_refused` (CP04).
- **Approval:** no. **Status:** proposed.

### SD-09 · Vault ↔ engine callbacks become single instructions; reentrancy lock
- **EVM:** `CollateralVault.allocate` calls `engine.onAllocate`, `claim` calls `engine.onCashClaim`, and the engine calls back `release`, `escrow`, `assignKeeperFee`, `reclassifyFees`, `addBackingFromEngine`. `ReserveVault` and `BackstopPool.draw` are engine-only. Both sides use `nonReentrant` / `lock`.
- **Solana:** the vault ledgers and the engine live in one program, so each pair becomes **one instruction** that updates both ledgers in the same order the EVM call chain did. Solana forbids re-entering a program through CPI (except self-recursion), so the reentrancy locks become unnecessary. A defensive `Market.in_action` flag remains for the book→risk hook sequence.
- **Tests:** `allocate_updates_vault_and_market_ledgers_atomically` (CP05), `deposit_allocate_trade_release_withdraw_conserves_atoms` (CP05).
- **Approval:** no. **Status:** proposed.

### SD-10 · CRE `onReport`: authenticated forwarder and workflow on Solana
- **EVM:** `onReport(metadata, report)` authenticates the forwarder and pinned workflow ID/owner/name. The sim path checks the mock forwarder plus an allowlisted `tx.origin`.
- **Solana:** the receiver takes forwarder state and signer authority first, then its own accounts. It pins both the state key and its owner program, and verifies authority PDA `["forwarder", state, receiver_program]`. A different state initialized on the same forwarder cannot authenticate.
- **Verified metadata:** the pinned upstream Keystone source passes `raw_report[45..109]`. Those 64 bytes are workflow ID `[0..32]`, name `[32..42]`, owner `[42..62]` and report ID `[62..64]`. The receiver checks the first three against the market's pinned trust set and its live workflow slots. It requires exactly 64 bytes (EVM accepts at least 62), matching the Solana forwarder contract. Sources: [forwarder call](https://github.com/smartcontractkit/chainlink-solana/blob/a4c4e8a1be29faf2045bfdbb649587cd62fb6dea/contracts/programs/keystone-forwarder/src/lib.rs#L293-L298), [metadata fields](https://github.com/smartcontractkit/chainlink-solana/blob/a4c4e8a1be29faf2045bfdbb649587cd62fb6dea/contracts/programs/keystone-forwarder/src/utils.rs#L30-L39).
- **Report:** the bare 114-byte Borsh `ReportV1` carries version, cluster selector, market id, outcome, observed-at time, value hash and spec hash. It omits the explicit oracle program id: the forwarder's signed account hash includes its authority PDA, derived from the receiver program id; the receiver independently verifies that signer for `crate::ID`. Changing the target program and its authority without changing the signed envelope fails `InvalidAccountHash`. Chain selector and market id remain explicit and checked. `evidence_hash` is keccak256 of the exact 114-byte payload, excluding the envelope; this replaces EVM ABI report encoding. Sources: [signed account-hash verification](https://github.com/smartcontractkit/chainlink-solana/blob/a4c4e8a1be29faf2045bfdbb649587cd62fb6dea/contracts/programs/keystone-forwarder/src/lib.rs), [receiver authority constraint](https://github.com/smartcontractkit/chainlink-solana/blob/a4c4e8a1be29faf2045bfdbb649587cd62fb6dea/contracts/programs/keystone-forwarder/src/context.rs).
- **Measured CRE limit:** the initial 146-byte payload produced a 291-byte raw report and the real CLI rejected it against the 265-byte Solana chain-write limit. The compact format is 259 bytes: 109 bytes of CRE header/metadata + 32-byte account hash + four-byte payload length + 114-byte payload. The actual CLI broadcast passes with its default limits enabled; no limit was disabled or raised.
- **Simulation:** only an oracle initialized with devnet CRE selector `16423721717087811551` starts with simulation enabled. Local fixtures use the same selector. Other selectors start sealed. The program cannot read a genesis hash, so the upgrade authority must supply the correct deployment-manifest selector. Governance pins a mock program/state pair and `["sim_relayer", transmitter]` entries. The mock strips CPI signer flags; the receiver therefore checks the top-level mock report instruction's signed transmitter through the instructions sysvar. The pinned trust set must be non-production. `lock_production` requires an active production set with a live workflow, clears the mock pair, and permanently disables the sim setters; repeated locking is harmless.
- **Tests:** `simulated_yes_and_no_finalize_via_the_engine` (CP07), `disputed_cre_no_is_rejected_then_two_committee_members_finalize_yes` (CP07), `pinned_workflow_rotation_and_all_report_fields_gate_the_proposal` (CP07), `lock_requires_current_live_production_workflow_and_permanently_seals_sim_settings` (CP07), `deployment_without_devnet_selector_starts_with_sim_sealed` (CP07). Real engine, SPL and oracle/venue SBF; the transport is Chainlink's official mock forwarder built from the source revision above with a pinned lockfile. Production metadata rejection tests use unsigned mock metadata; they do not claim a production DON signature.
- **Real CRE CLI:** after the owner refreshed authentication, `solana/scripts/cre/simulate.sh` → 0 on 2026-11-30. It builds/typechecks the workflow, exports a pending market, starts Agave 4.1.2 and runs CRE v1.36.0 `workflow simulate --broadcast` with default limits enabled. The oracle accepts the local broadcast and its full resolution-account data matches the expected proposal. The CLI requires a disposable EVM identity even for this Solana-only workflow; no EVM transaction is sent. Production DON delivery remains a deployment check, not a claim of this simulation.
- **Approval:** **yes**. During the CP07 deep-audit fix, the owner approved omitting the oracle id from `ReportV1` and relying on the forwarder's signed account hash and receiver-specific authority PDA. This replaces the EVM payload's explicit oracle-id check (`BadReport(3)`); local broadcast verification alone was not approval of that trust binding. **Status:** approved.

### SD-11 · UMA OOv3 + DVM → `eros-venue` optimistic venue (trust-model change)
- **EVM:**
  - Assertions go to UMA's Optimistic Oracle v3 through `UmaAdapter` (bond, liveness, dispute).
  - In production, UMA token-holders vote on disputes through the DVM.
  - On testnet, `ErosSandboxOracle` (owner = team multisig) already answers disputes.
  - UMA calls back `assertionResolvedCallback` / `assertionDisputedCallback`.
- **Solana:**
  - UMA isn't available on Solana. `eros-venue` keeps the `IAssertionVenue` surface (`assert_outcome`, `dispute`, `settle_assertion`, `status_of`, `minimum_bond`, `bond_currency`).
  - The final arbiter of a disputed assertion is the **Eros arbiter multisig**, the same as today's testnet sandbox.
  - The oracle **pulls** assertion state in `sync_assertion`, so the callbacks disappear.
  - The bond flows through `BondTreasury` are unchanged.
- **Trust difference:** this matches the current testnet, but it is weaker than production UMA (a team multisig instead of a token-holder vote). The interface stays generic, so a third-party venue can replace it later.
- **Options researched (2026-11-29, owner asked for something similar to UMA on Solana):**
  - **No UMA deployment on Solana, and no Solana-native optimistic oracle with token-holder arbitration**, was found.
  - Switchboard and Pyth are data/price feeds, not dispute arbitration.
  - WAGR (wagr.fi) advertises a "UMA-style" Solana standard, but its status couldn't be verified.
  - Polymarket's published V2 design keeps UMA on an EVM chain (Polygon) as the resolution hub and moves results across chains through Chainlink CCIP. That is a pattern, not a Solana UMA.
  - On testnets, UMA's own sandbox settles disputes through `MockOracleAncillary`, which anyone can push to. That is why `ErosSandboxOracle` exists, so **real token-holder arbitration isn't available on any testnet** whichever option is chosen.
  - Viable choices:
    - **(A)** `eros-venue` with OOv3 semantics and the Eros arbiter multisig. Same trust as today's Monad testnet; one chain.
    - **(B)** a UMA hub on an EVM chain, with settled outcomes relayed to `eros-oracle` by Chainlink CRE (EVM log trigger → Solana write, both CRE capabilities). This gives real UMA DVM arbitration on mainnet, but adds a second chain, relay latency and EVM-side bonds, and it is still sandbox-arbitrated on testnet.
- **CP07 (piece 6), as built:**
  - `assert_outcome` is permissionless, as OOv3 `assertTruth`: any payer funds a bond of at least `minimum_bond`. The oracle trusts only the assertion ids it records itself.
  - The id is `keccak256(market_id ‖ signed_bond_payer ‖ nonce_u64_le)`. The nonce is chosen by the caller; the oracle uses the market's zero-based assertion attempt, with the treasury PDA as payer for team proposals and the proposing signer for permissionless ones. There is no shared assertion counter or venue-config write lock. Binding to the signed payer prevents another payer from reserving the id by copying an unsigned `asserter` key. The assertion account's initialization prevents reuse of a payer/market/nonce tuple.
  - `dispute`: anyone, with a matching bond, before liveness ends.
  - `arbiter_resolve`: the arbiter only.
  - `try_settle` never fails on an assertion it cannot settle yet. Undisputed after liveness, the bond goes back to the asserter. Disputed and resolved, the winner gets 2 × bond less the burned share of the loser's (OOv3 `burnedBondPercentage`, 50%), which is burned from the SPL mint supply (owner decision, SD-28).
  - The arbiter key is bound once at initialization. The deployment binds a multisig controller whose membership/proposals are managed externally (CP14), as the oracle's governance signer delegates treasury timelocks to its controller. EVM `Ownable` handover functions/events do not exist in the venue itself; changing to a different controller address requires an upgrade. The keypair fixtures prove signer enforcement, not a deployed multisig/timelock policy.
  - EVM sandbox price-request/answer events become `AssertionDisputed`/`AssertionResolved`; reads use the assertion's disputed, resolved and truthful fields. There is no separate requester contract or callback.
- **Tests:** `undisputed_assertion_settles_after_liveness` (CP07), `disputed_assertion_resolved_by_arbiter_moves_bonds` (CP07), `non_arbiter_cannot_resolve_dispute` (CP07), `a_true_assertion_finalizes_the_market_and_returns_the_bond` (CP07: an interleaved assertion cannot invalidate the prepared oracle transaction; truthful dispute returns the team bond and surplus).
- **Approval:** **yes**. On 2026-11-29 the owner chose **(A) only, for now**: `eros-venue` with OOv3 semantics and the Eros arbiter multisig. (B) isn't planned; any later change is a new owner decision. **Status:** approved.

### SD-11a · Bonds are paid back only to the funding token account
- **EVM:** OOv3 lets the payer name another `asserter`/`disputer` and pays the winner's address.
- **Solana:** a PDA winner (the oracle treasury) owns any token account created for it, so a permissionless settlement could pay its winnings into a stray account it owns but no instruction spends from, leaving the ASSERTION ledger above the balance forever.
- **Chosen:** the payer is the asserter (or disputer), and the venue records the token account that funded each bond. `try_settle` pays only the winner's recorded account; any other is refused with `BadArgument`. The oracle already funds team bonds and watchdog disputes from the canonical treasury token account.
- **Tests:** `a_watchdog_dispute_left_unanswered_ends_in_void_with_a_stuck_bond` (CP07: a stray treasury-owned account is refused, the canonical one is paid).
- **Approval:** the owner asked for this fix on 2026-12-01 (deep audit H1). **Status:** approved.

### SD-12 · Kuru spot books → a Solana order-book DEX (native market)
- **EVM:** native YES/NO ERC-20s trade on Kuru books; an off-chain publisher reads the YES book and signs observations checked by the engine's SourceGuards.
- **Chosen (owner approved 2026-12-01):** OpenBook v2 through its pinned IDL and account layouts, with a new `eros-dex` adapter using the existing workspace dependencies. Do not add either published DEX Rust crate or change the Eros workspace's Anchor/Agave/platform-tools pins. Keep publisher-signed observations (SD-32). No Eros fallback program is selected.
- **Evidence checked 2026-12-01 (Asia/Kolkata), read-only:** the program ids below were extracted from the upstream `declare_id!` constants, not entered by hand. Raw CLI/RPC responses, upstream files, registry metadata and isolated dependency-resolution failures are retained under `artifacts/port/CP08/evidence/`. The CLI is Agave 4.1.2 and Anchor is 1.2.2. No devnet transaction was sent and no SOL was spent.

  | Criterion | Phoenix Legacy | OpenBook v2 |
  |---|---|---|
  | Devnet deployment | `PhoeNiXZ8ByJGLkxNfZRnkUfjvmuYqLR89jjFHGqdXY`; `solana program show -u devnet` succeeds, last deploy slot **259977660**, data length **1,882,608 B**. A finalized transaction at slot **528073776** contains successful Phoenix invocations. | `opnb2LAfJYbRMAHHvqjCwQxanZn7ReEHp1k81EohpZb`; the same CLI check succeeds, last deploy slot **282042596**, data length **2,059,776 B**. A finalized transaction at slot **526927835** contains successful OpenBook invocations. |
  | Rust crate / maintained interface | Published `phoenix-v1 =0.2.4` (2023-07-31), SDK `@ellipsis-labs/phoenix-sdk@2.0.3` (2024-04-28). Repository is unarchived; HEAD `6ae54af5f07f4d0ae8430b08cbe81d10432cd34c` updates security documentation on 2026-10-09, while the last IDL change is 2023-07-31. Active maintenance of the spot interface is **not established**. | Published `openbook-v2 =0.1.0` (2024-06-04), SDK `@openbook-dex/openbook-v2@0.2.10` (2024-06-17). Repository is unarchived; HEAD `f3e17421e675b083b584867594bf3cf4f675d156` is dated 2024-06-23 and the last IDL change is 2024-06-17. The repository's recent push timestamp is not evidence of a recent default-branch code release. Active maintenance is **not established**. |
  | Compatibility with exact workspace pins | A full scratch copy of the workspace plus `phoenix-v1 =0.2.4` fails `cargo metadata` (101): its exact `bytemuck =1.13.0` conflicts with `=1.25.2`. The pinned instruction definitions and zero-copy layout provide a crate-free alternative. | The same check with `openbook-v2 =0.1.0` fails (101): its Anchor 0.27 / Solana 1.14 dependency tree conflicts at `curve25519-dalek` with the pinned Agave 4.1.2 tree. Upstream HEAD instead uses Anchor 0.29 / Solana ~1.17.1; it is not the published crate. The implemented IDL/layout adapter uses current workspace types without either old dependency tree; the SBF build and real-program LiteSVM lifecycle pass with Anchor 1.2.2 / Agave 4.1.2 / platform-tools v1.57. |
  | Permissionless creation / devnet rent | The initializer accepts arbitrary classic SPL mint pairs and has no protocol listing charge. Smallest supported layout (512 bids, 512 asks, 128 seats) is **84,944 B**; market plus two 165 B token vaults costs **0.22056935 SOL**, or **0.4411387 SOL** for YES and NO markets. Maker seats require market-authority approval (or an additional seat-manager program), a trust/operational difference needing approval. | `create_market` accepts arbitrary distinct classic SPL mints. Order and event-consumption administrators can be absent; no protocol listing charge is present. Market **848 B**, two book sides **90,952 B each**, event heap **91,288 B**, two token vaults **165 B each** cost **0.70848035 SOL**, or **1.4169607 SOL** for the YES and NO markets. |
  | CPI-free and off-chain book reads | A 576 B market header followed by the fixed-layout FIFO trees; upstream `load_with_dispatch` and SDK `deserializeMarketData` read account bytes directly. | The market binds separate bids/asks accounts; `BookSide::iter_valid` and the SDK `BookSide` read their fixed layouts directly. A finalized devnet scan returned **1,581** market-sized accounts; **128** matched six decimals on both mints with no order/consume administrator and no oracle. The sampled `PM-2-YES` market has valid OpenBook-owned 90,952 B book accounts with 9 bid leaves and 8 ask leaves. This is account-layout evidence, not a CP08 lifecycle pass. |

- **Pinned sources:** [Phoenix source and IDL](https://github.com/Ellipsis-Labs/phoenix-v1/tree/6ae54af5f07f4d0ae8430b08cbe81d10432cd34c), [Phoenix initializer](https://github.com/Ellipsis-Labs/phoenix-v1/blob/6ae54af5f07f4d0ae8430b08cbe81d10432cd34c/src/program/processor/initialize.rs), [Phoenix SDK 2.0.3](https://www.npmjs.com/package/@ellipsis-labs/phoenix-sdk/v/2.0.3); [OpenBook source and IDL](https://github.com/openbook-dex/openbook-v2/tree/f3e17421e675b083b584867594bf3cf4f675d156), [OpenBook create-market account constraints](https://github.com/openbook-dex/openbook-v2/blob/f3e17421e675b083b584867594bf3cf4f675d156/programs/openbook-v2/src/accounts_ix/create_market.rs), [OpenBook initializer](https://github.com/openbook-dex/openbook-v2/blob/f3e17421e675b083b584867594bf3cf4f675d156/programs/openbook-v2/src/instructions/create_market.rs), [OpenBook SDK 0.2.10](https://www.npmjs.com/package/@openbook-dex/openbook-v2/v/0.2.10). Rust package versions were read from the crates.io API.
- **Rent scope:** amounts above are the live devnet `getMinimumBalanceForRentExemption` responses, not CAPACITY's historical CP01 formula. They exclude Eros accounts, mints, trader accounts/seats, transaction fees and priority fees. OpenBook also specifies a **500-lamport event-heap penalty** for applicable taking transactions. The owner approved the local fee/administrator/lot/layout policy in SD-37; public-devnet spending remains unapproved. Rent recovery depends on the DEX's close authority and account-close conditions.
- **Implementation route:** pin the OpenBook IDL/layout at the source SHA above and the TS SDK at exactly 0.2.10; create the two markets with client instructions and validate/store their addresses from chain state. Use integer lot units (1,000 base atoms, 1 quote atom) so a tick is 0.001 and one lot at tick p costs p collateral atoms. The owner approved these existing unit conventions and the local policy in SD-37.
- **Original CP08 real-program evidence:** the exact devnet dump was fetched read-only; its hash/slot/size remain under `devnet_reference` in `solana/tests/fixtures/openbook-pin.json`. The ignored binary was never committed. Fresh real-SBF LiteSVM lifecycle tests pass for YES and INVALID, with real OpenBook creation, fills, engine observations, oracle settlement and redemption. This verifies the exercised layout/instruction subset against the deployed executable, despite the devnet `anchor idl fetch` timeout (124); it does not establish compatibility for every SDK instruction. The same lifecycle also passes on four private Agave 4.1.2 ledgers (YES/INVALID × linked-perp/spot-only): 283 confirmed program transactions, eight redemptions and four perp claims. Actual Clock crosses the unchanged program deadlines via rooted snapshots; all eight warps preserve genesis and observed account state. Receipt hashes and exact signatures are retained in `artifacts/port/CP08/runner/native-validator-results.json`. Neither direct Rust crate is linked; the pinned-layout crate and workspace build pass. The owner accepted the legacy-interface maintenance caveat. Public-devnet spending or committing the binary requires separate approval.
- **CP08 deep-audit fixture correction (owner approved 2026-12-01):** the actual CLI FOK round exposed that the devnet dump rejects the SDK’s FillOrKill variant with Anchor 102. Local integration now uses the unchanged official source/tag `f3e17421e675b083b584867594bf3cf4f675d156` / v0.2.10, built with `enable-gpl`, the upstream Cargo.lock, platform-tools v1.37 (Rust/Cargo 1.68.0), fixed source-revision/ref environment and remapped source/cache paths. The release's macOS and Linux compiler distributions produce different, independently reproducible ELFs; `openbook-pin.json` records the exact hash/size pairs for `darwin-arm64` and `linux-x86_64`. `fetch_dex.sh` selects the verified native build host, checks the lock, IDL and executable pins, rejects stack-frame overflow and invokes the legacy compiler directly without changing the managed Eros v1.57 toolchain. Fixture readers accept only the two recorded hash/size pairs. The old devnet binary remains documented as a reference; the source build is an actual OpenBook implementation, not a mock. Public deployment and committing the binary remain unapproved. CP14 must establish a deployed executable with this interface before using FOK services publicly.
- **Tests:** `native_lifecycle_yes_and_invalid` (CP08), `thin_or_crossed_dex_book_is_refused_by_guards` (CP08).
- **Approval:** **yes**. On 2026-12-01 the owner approved OpenBook v2 via the pinned IDL/layout and SDK 0.2.10, including the legacy-interface caveat, for local integration. Public-devnet spending and committing the binary remain separate decisions. **Status:** approved.

### SD-13 · EIP-2612 `permit` and ERC-20 approvals
- **EVM:** `TestUSDC` and `OutcomeToken` support `permit`; users `approve` the vault and then call `deposit`.
- **Solana:** SPL tokens. The owner signs the instruction that moves their tokens (`transfer_checked` CPI with the user as signer), so neither `approve` nor `permit` is needed for deposits. `permit`, `nonces` and `DOMAIN_SEPARATOR` are dropped. Delegation (`approve`) is still available through the SPL Token program.
- **Tests:** `deposit_requires_owner_signature_not_allowance` (CP05), `vault_binding_and_token_substitutions` (CP08).
- **Approval:** no. **Status:** proposed.

### SD-14 · 1232-byte transactions: batches, signature bundles and account lists
- **CP09 adapter:** v0 wire size is checked after signing. Oversized bundles require an ALT or shorter valid URI/signature bundle. The live SDK workflow creates/extends an ALT, waits for activation and submits three reviewed signatures with a 256-byte URI; the no-ALT packet is refused. Existing six-signature/69-byte URI and on-chain bounds are unchanged.
- **EVM:** `batch(cancels, places)`, `KeeperRouter.finalizeMany/assertMany(ids[])` and `submitReviewedProposal(sigs[])` take unbounded calldata.
- **Solana:**
  - A transaction is at most 1232 bytes: signatures, account keys and instruction data together.
  - Clients use **address lookup tables** for fixed accounts.
  - Batch maxima are derived from the byte budget and enforced on-chain with a typed error. `batch` is already bounded by `maxBatchActions`.
  - Committee signatures share one 32-byte digest in one Ed25519 instruction; each additional signature needs 110 bytes (14-byte offsets, 32-byte public key and 64-byte signature).
  - Keeper routing lives in `eros-keeper-client`: one independently signed/confirmed transaction per id, with an ordered result for each. Solana CPI errors abort the entire transaction, so an on-chain wrapper cannot emulate EVM try/catch.
- **CP05, measured:** the book bounds a batch at `maxBatchActions = min(maxFills, 32)` (as EVM), so with `maxFills` = 4 (SD-03b) a batch held 4 actions; a 4-place batch was 642 bytes and 248,217 CU, and a fifth action was refused (`BatchActionLimit`). The program's former `MAX_BATCH` (16) was a redundant instruction-data bound and is removed by the deep-audit fix.
- **CP06:** `maxFills` is 8, so a batch holds 8 actions (as EVM), of which at most 3 places with 6 fill steps in all (SD-03e). The largest batch, 5 cancels and 3 places, fits 1,232 bytes. The CP05 open case, a batch of crossing leveraged orders that did not fit one transaction, is closed by SD-03e. The deep-audit measurement includes all 5 cancels and costs 1,242,890 CU; the earlier 1,194,416 measurement omitted them.
- **CP07, measured (`threshold_packet_bound_with_lookup_table`):** signed wire sizes include the fee-payer signature, compute-budget instruction, precompile and complete proposal/account list. The address lookup table is created and extended through the real program.
  - With a 23-byte evidence URI, legacy 2/3-signature transactions are 1,175/1,285 bytes; v0 with a lookup table and 6/7 signatures is 1,186/1,296 bytes.
  - Even a 1-byte URI needs 1,274 bytes for 7 signatures. Six signatures with a 69-byte URI fit exactly 1,232 bytes and execute successfully; longer URIs need fewer signatures (a 256-byte URI fits 4 with a lookup table).
  - `create_trust_set` rejects thresholds above 6 as `BadTrustSet(6)`, approved by the owner (SD-30). Clients must choose an evidence URI and account lookup table that fit the actual transaction.
  - SD-30 and `CAPACITY.md` give the exact URI budget for each threshold; an ALT is required above two signatures. Signature membership/order tests belong to SD-08; `threshold_packet_bound_with_lookup_table` proves size.
- **CP07 keeper:** `finalize_many`, `assert_many` and `halt_and_request` invoke the existing individual instructions in separate transactions. Confirmed reverts retain EVM status/boolean semantics; uncertain RPC submission is a separate error to reconcile before retrying. Other transactions can interleave, and each item has its own signature/fee/confirmation. The deep-audit rerun's largest keeper submission is 1,013 bytes and largest transaction 87,042 CU. No on-chain batch-size cap is added. The engine owns `roll_pages` (four pages then; one since the deep audit, SD-03d).
- **Tests:** `max_size_batch_fits_one_transaction` (CP05), `each_market_commits_independently_and_failed_request_preserves_halt` (CP07), including a real failed venue CPI followed by a successful different market, `threshold_packet_bound_with_lookup_table` (CP07).
- **Approval:** only if a batch limit lands below what current services use. **Status:** proposed.

### SD-15 · Listing text staged into an account before `create_market`
- **EVM:** `MarketRegistry.createMarket` takes the whole listing in calldata (question, rules, claim template, allow-list, FeedSpec). Real listing packs are 3.6–4.4 KB (`oracle/listings/*/pack.json`).
- **Solana:** that doesn't fit one transaction. The lister writes the text into a `MarketText` PDA with `stage_listing_chunk(offset, bytes)` calls, then `create_market` checks the staged bytes' hash against the listing's spec hash before creating anything. A partial or mismatched stage can't create a market.
- **CP07 (piece 1c):**
  - The staged bytes are the whole Borsh `ListingPack` (`eros-oracle` `listing.rs`):
    - the fixed `MarketInput` fields
    - the text (question, rules, claim template, allow-list, FeedSpec)
    - the engine listing (EVM `createMarket(m, engineListing, …)` calldata)
  - `create_market(market_id, text_hash, book_capacity)` lists only if `keccak256` of the staged bytes equals `text_hash` and the pack names that market (`TextIncomplete` otherwise), and it marks the text consumed.
  - Governance may reset that consumed flag only by abandoning a still-CREATED listing through the atomic cleanup in SD-23. The staged bytes remain available for a retry; the shared Group remains intact.
  - Measured: 101,403 CU, and 872 bytes with one allow-list host and no lookup table. Each further host adds one 32-byte account.
- **Tests:** `a_market_is_listed_from_its_staged_pack_with_its_bond_committed` (CP07), which refuses a wrong pack hash and lists nothing.
- **Approval:** no. **Status:** proposed.

### SD-16 · 256-bit integer widths kept
- **EVM:** `int256`/`uint256` throughout; `CASH_Q_BOUND = 2^180`, `MAX_POSITION_LOTS = 2^40`; `fullMulDiv` with 512-bit intermediates.
- **Solana:** keep 256-bit signed/unsigned types (one pinned crate, CP02) with full-width `mul_div`, so results match bit-for-bit. Narrowing to `i128` (realistic Q values stay under ~2^116) would change the declared bounds. **It needs owner approval and a proof of bounds**, and is only considered if CP02/CP05 measurements show 256-bit math can't fit the CU budget.
- **Tests:** `reference_vectors_bit_exact` (CP02), `cash_bound_overflow_is_typed_error` (CP02).
- **Approval:** only for a narrowing. **Status:** proposed.

### SD-17 · Token program: SPL Token only for collateral
- **EVM:** one ERC-20 collateral (`TestUSDC`, 6 decimals) fixed per factory.
- **Solana:** collateral is a classic **SPL Token** mint (6 decimals), fixed in `Global`. Token-2022 mints are rejected: transfer fees, transfer hooks or confidential extensions would break atom conservation.
- **CP08:** native configuration fixes the classic SPL collateral mint. YES/NO are also classic six-decimal SPL mints, with the vault PDA as mint authority and no freeze authority; token accounts must match the bound mint and owner. The substitution table covers wrong programs, mints, decimals and authorities.
- **Tests:** `token_2022_collateral_mint_is_rejected` (CP05), `vault_binding_and_token_substitutions` (CP08), `native_lifecycle_yes_and_invalid` (CP08).
- **Approval:** no. **Status:** proposed.

### SD-18 · Events through `emit_cpi!`; errors collapse by name
- **CP09 consumers:** confirmed inner instructions are decoded using the canonical event-CPI tag, event-authority PDA and generated event decoders; engine batches are flattened in order. WebSocket logs locate transactions, not event payloads. Known error identity is `(programAddress, code)` from actual runtime invocation/failure records, including Kit preflight context. Numeric codes are never mapped globally; unknown/runtime failures retain their details. EVM uses its unchanged event ABI and error messages.
- **EVM:** events are logs indexed by topic. Libraries define same-named errors (`BadUnits` ×7, `Domain` ×3).
- **Solana:** events are emitted through the event-CPI mechanism (a self-CPI with data, not plain logs that can be truncated), keeping names and field order. Same-named errors become one variant per program, and the failing module is logged with `msg!`.
  - **Exception to "every event through `emit_cpi!`" (owner decision D1, 2026-11-29),** approved on two conditions, both tested:
    - (a) every batch is in Anchor's event-CPI format: an instruction to this program whose data is the event-CPI tag, the `EngineEvents { market, events }` discriminator and its Borsh body, with the `__event_authority` PDA as its only account, signing; an indexer decodes it exactly like `emit_cpi!` output.
    - (b) every event the engine records reaches a flushed batch, in order, including on a max-work instruction: checked by replaying the 8-fill taker and the leveraged batch at its SD-03e bounds natively from the exact on-chain account bytes and comparing the decoded batches with the recorded events.
  - Why: one 8-fill trade emits 150 engine events, the same events the Solidity engine logs (the CP04 replay checks them). One CPI per event would cost ~1k CU each, and `emit_cpi!` copies its payload twice on a heap that never frees (32 KiB). So `eros-engine` serializes events as they happen into one buffer and sends each ~6 KB batch as one event CPI, mid-instruction when a batch fills. `emit_cpi!` itself is used for the single factory event `MarketDeployed`.
  - `EngineEvent` is generated from `eros_risk::Event` and `eros_book::BookEvent` (`solana/scripts/gen_engine_bindings.py`, checked in CI), with the Solidity names and field order. 256-bit fields are 32-byte little-endian. An engine error name the generator cannot map fails the generator; at runtime an unmapped name is the distinct `Unknown` code.
  - `every_instruction_fits_and_matches_the_snapshot` calls the helper `every_mapped_event_is_emitted_by_some_workflow` to check all 55 IDL variants using events decoded from the existing CU journeys; the helper is not a separate test. Two latent paths use explicit injected state: a zero-rate epoch's `stopped` flag is cleared to exercise `FundingAdvanced` (all flow fields stay zero); after a real halt/snapshot, `frozen_allocation_q` is set to zero to exercise `RecoveryRequired` and confirm claims stay closed. Funding is disabled at market creation, and supported trading cannot naturally produce that insolvency.
  - Anchor leaves the event-CPI `program` account unchecked; the program requires it to be itself before dispatch (found by the CP05 substitution table).
  - **Renamed and merged events** (each mapped row is checked against the IDL by `check_mapping.py`):
    - `BondTreasury.BondReturned`/`BondLost`/`BondStuck` → one `BondBooked { how }` (0 returned, 1 lost, 2 stuck); `RewardOwed` → `RewardPaid { owed: true }`; `AssertionFunded` has no `venue` field, because there is one pinned venue.
    - `UmaAdapter.VenueAsserted`/`VenueDisputed`/`VenueResolved` → `eros-venue` `AssertionMade`/`AssertionDisputed`/`AssertionSettled` (SD-11).
    - `OrdersInvalidated` (cancel-all) → the book's `AllOrdersCancelled`. `OrderAmendedDown` is never emitted on EVM (`_riskAmendDown` has no caller) and is not ported.
  - **Solana-only events:** `BookGrown` (`grow_book`, SD-05) and `BackstopFunded` (`backstop_fund`; EVM `BackstopPool.fund` emits nothing). `backstop_fund` is also stricter than `fund`: it refuses 0 atoms and a market that is not LIVE, because the per-market ledger is created on first funding.
- **Tests:** `every_recorded_event_reaches_a_flushed_batch_in_order` (CP05, conditions a and b), `every_instruction_refuses_every_substituted_account` (CP05), `deposit_allocate_trade_release_withdraw_conserves_atoms` (CP05, decodes the batches), `every_instruction_fits_and_matches_the_snapshot` (CP06: includes all mapped-event coverage), `indexer_projection_matches_scenario` (CP11).
- **Approval:** yes, for the batched event self-CPI: owner decision D1 on 2026-11-29, on conditions (a) and (b). **Status:** approved.

### SD-19 · `block.chainid` pricing switch → explicit pricing profile
- **EVM:** `PricingMath` checks `block.chainid == 10143` (Monad testnet). If it matches, it uses 60 s index and basis windows, a 120 s index carry, a 300 s book carry and fast startup. Every other chain uses 300/900 s windows and 30 s carries.
- **Solana:** there is no chain id. `eros-math::pricing::PricingProfile` (`Production` | `FastTestnet`) carries the same two value sets, and the program stores the profile in its configuration when initialised. Values are unchanged.
- **Chosen:** devnet uses `FastTestnet`, matching today's Monad testnet behaviour. Anything aimed at mainnet must use `Production`; CP15's security review checks this.
- **Tests:** `twap_windows_match_reference_exactly` (CP02, the window arithmetic), `pricing_profile_is_fixed_at_initialisation` (CP05).
- **Approval:** no. **Status:** proposed.

### SD-20 · Preview math: the same kernel compiled to WebAssembly
- **CP09 SDK:** `/solana` settlement preview invokes CP02 WASM and converts decimal strings to bigint. Accounting adapts generated events, preserving 256-bit signs/widths and base58 case; EVM default key normalization stays lowercase. No duplicate TypeScript kernel or new rounding is introduced.
- **EVM:** the frontend gets previews from on-chain views (`previewOrder`, `previewAccount`, `MarginLens`) over RPC.
- **Solana:** computed views become `view_*` instructions run through `simulateTransaction` (MAPPING.md). For offline and instant UI previews there is also `@eros/preview-math`: **`eros-math` compiled to wasm32**, not a TypeScript re-implementation, so the UI and the programs run identical code.
- **Alternatives:** a TS port (rejected: a second implementation that can drift, as the CP02 Solidity sample showed is easy to get subtly wrong).
- **Tests:** `margin_kernel_matches_solidity_on_random_profiles` (CP02); `solana/clients/preview-math/test/vectors.test.mjs` runs the same vectors through the WASM build (R6c).
- **Approval:** no (owner asked for the package in CP02 on 2026-11-29). **Status:** approved.

### SD-21 · Identifier hashes and bounded envelope storage in the risk engine
- **EVM:** profile hashes, the listing hash, the tariff hash, the halt `snapshotId`, the finality id, the INVALID provenance hash, the book-depth fingerprint and the index checkpoint are `keccak256(abi.encode(...))`, some including `block.chainid` and `address(this)`. Envelope arrays in `RiskParams` are unbounded (`BookRiskEngine` limits a *calibrated* profile to 32 bins).
- **Solana:** the same identifiers are a domain-separated 32-byte hash over the same fields in their stored (Pod) layout, through `Host::hash`. The program will use a hashing syscall. The values differ from the EVM ones by design, but every use of them compares for equality, so the behaviour is the same. The profile hash is canonical: the scalars, each envelope's window and lengths and only its live bins, then template and calibration, so storage past `h_len`/`sigma_len` can never change a profile's identity (EVM `abi.encode` sees only the array elements). Each stored envelope keeps at most 32 bins. A profile with more bins is rejected (`BadUnits`) even when uncalibrated. That case is meaningless on EVM too: uncalibrated means 1x full backing.
- **Tests:** `parallel_history_activates_the_mark_mid_epoch_after_exactly_sixty_seconds` (CP04, the fingerprint and index checkpoint decide when a capture is sealed), `calibrated_profiles_must_be_structurally_sound` (CP04), `the_profile_hash_ignores_bins_past_each_envelope` (CP04).
- **Approval:** no. **Status:** proposed.

### SD-22 · A risk profile is staged through a buffer account
- **EVM:** `stageRiskParams(params)` takes the whole `RiskParams` struct in one call.
- **Solana:** a stored profile (`ParamsS`, with two 32-bin envelopes) is about 2.9 KB, more than a 1,232-byte transaction carries. Governance writes it in chunks into a `ParamsBuffer` PDA `["params", market]` (`write_params(offset, bytes)`, governance only), then calls `stage_risk_params()`, which reads the buffer. The engine's checks and activation rule (next completed epoch) are unchanged.
- **Tests:** `every_instruction_refuses_every_substituted_account` (CP05, stages a profile through the buffer), `a_staged_profile_activates_only_at_the_next_epoch_opening` (CP04).
- **Approval:** no. **Status:** proposed.

### SD-23 · Engine program account layout and instruction shapes (CP05)
- **EVM:** one engine contract per market owns all its mappings; `CollateralVault` keeps `marketAtoms`, `marketDebitQ`, `keeperPoolQ` and `claimAtoms` per engine; `allocate(engine, atoms, reserve)` takes a flag; `deployMarket` reverts as a whole if the engine constructor rejects the listing.
- **Solana** (refines MAPPING.md §2):
  - The per-market half of the vault ledger (`marketAtoms`, `marketDebitQ`, `keeperPoolQ`) and every `claimAtoms` entitlement live in the market's own state (`Market.custody`, the trader row, the reserve-holder row, the treasury slot). The global half (recognized atoms, free balances, fee escrows) stays in `CollateralVault` and the owners' `VaultAccount`s. Same arithmetic, same event order (`eros-risk::custody`).
  - The reserve vault is one zero-copy keypair account per market (256 holders, as in CP04), not one `ReserveShare` PDA per holder. `keeperQ[keeper]` is a `KeeperLedger` PDA `["keeper", market, keeper]`, created on the keeper's first liquidation.
  - `allocate(engine, atoms, reserve)` becomes two instructions, `allocate` (trader; creates the `TraderIndex` and grows the trader table, the trader paying rent) and `allocate_reserve` (no trader row, no rent).
  - `create_market` runs the engine constructor's clock-free checks and `validateListing` before it creates the market, so an invalid listing never takes a market id. The clock-dependent checks run again in `init_market_accounts`, which is the constructor. The listing-hash check is kept: the registry's hash must equal the hash of the listing.
  - `initialize_global` can only be called by the program's upgrade authority. It also creates the treasury's `VaultAccount`, which fee reclassification credits, and records the SD-08 cluster tag.
  - Only the registry can `close_created_market` while the market is still `CREATED`, refunding rent to its recorded creator. Oracle governance calls `abandon_listing(market_id)`: it releases the listing commitment, resets the staged text's consumed flag, CPIs the engine close as `registry_signer`, and closes `MarketCore`, `Resolution` and `Commitment`, refunding their rent to the original lister. All effects are atomic. The shared Group remains intact: a CREATED market has no assertion YES lock to release. The id and staged pack can then be reused; a live market cannot close. This repairs the split creation flow, which has no EVM counterpart.
  - `create_market` records its payer as the market's creator. `#[account(zero)]` does not make the large accounts sign, so `init_market_accounts` requires the creator's signature; otherwise a front-runner could bind accounts the creator created in an earlier transaction.
  - `redeem_reserve(owner)` is permissionless with the owner an unsigned key (EVM `redeemReserve(owner)`; owner decision D3); `reserve_notice` still needs the holder's signature. `claim` is `CollateralVault.claim` (`Unauthorized` while claims are closed, D2) and `claim_trader` is `ClaimEscrow.claimTrader` (`BadState`).
  - `withdraw_keeper` opens the keeper's `VaultAccount` on demand (the keeper pays rent): a keeper needs no deposit to earn and withdraw fees.
  - Owner lookups use the `TraderIndex` id as a verified hint (`Engine::hint_row`); a wrong hint falls back to the scan, so lookups never change.
- **Tests:** `trader_1025_is_rejected_like_evm` (CP05), `owner_row_hints_never_change_the_lookup` (CP05), `a_market_is_created_by_the_registry_from_a_matching_listing` (CP05), `deposits_reserve_seed_activation_and_registration_keep_custody_exact` (CP05), `a_front_runner_cannot_bind_a_markets_precreated_accounts` (CP05), `a_created_market_can_be_closed_and_recreated_but_a_live_market_cannot` (CP05), `a_market_is_listed_from_its_staged_pack_with_its_bond_committed` (CP07: create → abandon → create, original-payer rent refund, shared Group preservation, authority/account refusals and live-market rollback), `anyone_may_redeem_a_holders_reserve_and_it_goes_to_the_holder` (CP05), `every_scenario_runs_on_the_program_and_meets_its_checkpoints` (CP06: `halt_payout_chunks_claim_once` covers both early claim errors, both claim paths and retries), `a_keeper_with_no_deposit_liquidates_then_withdraws_its_fee` (CP05).
- **Approval:** no for the account layout; the owner explicitly approved the governance-to-registry CREATED reset, retaining the shared Group, on 2026-12-01. **Status:** approved.

### SD-24 · Bounded counters stored as u64
- **EVM:** these counters are `uint256` (or a `uint256` array length): `RiskStorage.cursor` and `sweepCount`; `PayoutLedger.payoutCursor`, `allocationCursor`, `unpaidTraderClaims`; `ReserveClaims.reserveCursor`; `participants.length`; `ReserveVault.holders.length`; `BookRiskEngine._lastSamplingBlock`.
- **Solana:** stored as `u64` (`acct.cursor`, `acct.sweep_count`, `settle.payout_cursor`, `settle.allocation_cursor`, `settle.unpaid_trader_claims`, `settle.reserve_cursor`, `acct.participant_count`, `rv.holder_count`, `sample.last_sampling_slot`). Each is bounded far below 2^64 by construction: account counts and cursors by `maxTraders = 1024` or 256 holders (both enforced), and the sampling slot is a Solana slot, which is a `u64` natively. Every increment is checked (`ck_add`), so an overflow could only revert, never wrap. No economic value is narrowed: Q amounts, prices and lots keep their widths (SD-16). Docs only: the code already does this, and the differential replay compares these counters line for line.
- **Tests:** `rust_engine_replays_the_solidity_sessions_identically` (CP04), `trader_1025_is_rejected_like_evm` (CP05).
- **Approval:** yes (CLAUDE.md: a narrowing from 256 bits needs the owner): approved by the owner, 2026-11-29. **Status:** approved.


### SD-25 · Listing hashes keep the EVM encoding (keccak256 of the ABI encoding)
- **EVM:** `specHash = keccak256(abi.encode(feed))`, `rulesHash = keccak256(bytes(rules))`, `gateHash = keccak256(abi.encode(modelIdHashes, promptHash, calibratorHash, highConfBps))`, `sourceHash = keccak256(abi.encode(specHash, keccak256(abi.encode(allowList))))`.
- **Solana:** the same values: `eros-oracle-core` encodes the same ABI tuples (`abi.rs`) and the programs hash them with the keccak syscall.
- **Reason:** the CRE workflow, its listener and the `feedspec` package compute and compare `specHash` off-chain; keeping the encoding keeps every off-chain tool and listing pack unchanged, and a CRE report's spec hash compares equal on both chains. (SD-21's domain-separated hashes are for identifiers no off-chain tool recomputes.)
- **Alternatives:** sha256 over Borsh (rejected: every off-chain hasher would change, for no safety gain).
- **Spec:** oracle plan §6.3 (listing), Appendix C.7 (spec-hash vectors).
- **Tests:** `spec_hashes_equal_the_viem_abi_encoding` (CP07).
- **Approval:** no. **Status:** proposed.

### SD-26 · Claim tokens `{{CHAIN_ID}}` and `{{ORACLE}}` on Solana
- **EVM:** `{{CHAIN_ID}}` renders `block.chainid` (bounded at 20 digits) and `{{ORACLE}}` the oracle's checksummed address (42 characters) in the claim the venue asserts; the registry bounds the worst-case claim length with those sizes.
- **Solana:** `{{CHAIN_ID}}` renders the CRE chain selector of the cluster (a u64: at most 20 digits, the same bound) and `{{ORACLE}}` the eros-oracle program id in base58 (at most 44 characters). The template rules are unchanged; the worst case is exactly 2 bytes longer, so a listing at the `maxClaimBytes` edge is refused 2 bytes earlier (conservative).
- **Reason:** Solana has no chain id or 20-byte address.
- **Spec:** oracle plan §6.3 rule 6, §6.4 (claim).
- **Tests:** `claim_templates_and_worst_case_lengths_follow_the_token_rules` (CP07).
- **Approval:** **yes**. The owner approved the two-byte tighter worst-case claim bound on 2026-11-30. **Status:** approved.

### SD-27 · Trust-set committees: at most 16 members
- **EVM:** `TrustSetInput.committee` is an unbounded, strictly ascending `address[]`, and member revocations are a mapping (`_memberRevoked[setId][member]`).
- **Solana:**
  - A trust set is one account (`["trust_set", id]`), and `create_trust_set` carries the whole committee in one 1,232-byte transaction.
  - Revocations are a bit map over committee positions.
- **Chosen:** at most `MAX_COMMITTEE` = 16 members (32 bytes each, so 512 bytes of instruction data), revocations a `u16` bit map. A longer committee is refused as `BadTrustSet(5)`, the committee rule. The approved threshold cap is separately measured and recorded in SD-30; the membership cap stays 16. Creating a full committee uses a versioned transaction with an address lookup table (SD-14).
- **Spec:** oracle plan Appendix C.3 (trust sets).
- **Tests:** `trust_sets_are_created_activated_and_revoked_and_watchdogs_beat` (CP07), which refuses 17 members with code 5.
- **Approval:** **yes**. This adds a numeric bound the EVM does not have; the owner approved a cap of 16 on 2026-11-30. **Status:** approved.

### SD-28 · The losing bond share is an SPL supply burn
- **EVM:** UMA OOv3 names the share `burnedBondPercentage`, but pays it to UMA's Store as an oracle fee (`OptimisticOracleV3.sol`, disputed settlement).
- **Solana:** `eros-venue::try_settle` transfers the winner's payout and burns the losing bond's share directly from escrow through SPL Token. At 50%, the winner receives 1.5 × bond and the mint supply falls by 0.5 × bond. Undisputed settlement returns the bond without a burn. The fee account is removed.
- **Reason:** the owner explicitly chose an SPL token burn instead of the previously implemented arbiter fee transfer.
- **Alternatives:** retain the arbiter fee account (declined by the owner).
- **Tests:** `disputed_assertion_resolved_by_arbiter_moves_bonds` (CP07) checks the winner balance, reduced mint supply, empty escrow and settlement once; `undisputed_assertion_settles_after_liveness` (CP07) covers the bond return.
- **Approval:** **yes**. Owner chose “Burn the SPL tokens” on 2026-11-30. **Status:** approved.

### SD-29 · Test-USDC faucet availability and limit
- **EVM:** `TestUSDC.mint` is permissionless, caps each call at `100_000e6` atoms and refuses Monad mainnet. It has no per-wallet cooldown or time-window quota.
- **Solana:** the faucet exists only in the explicit `testnet` build. It requires the oracle's configured six-decimal SPL mint and the `["faucet"]` PDA as mint authority. Any caller may mint to a token account of that mint, up to the same `100_000e6` atoms per call. Standard SPL logs report minting. Production builds have no faucet discriminator; deployment must never put the testnet binary/mint authority on mainnet.
- **Reason:** there is no on-chain `block.chainid` equivalent. CP07's loose “rate-limited” wording is implemented as the source's per-call cap; inventing a cooldown would change the public mint policy.
- **Tests:** `anyone_can_mint_a_capped_amount_to_another_wallet` (CP07), covering the exact cap and invalid amount/mint/decimals/authority, `default_program_rejects_the_faucet_discriminator` (CP07).
- **Approval:** **yes**. During the CP07 deep-audit fix, the owner approved the EVM per-call cap without a cooldown or time-window quota, in the testnet build only, as the interpretation of task 8's “rate-limited” faucet. **Status:** approved.

### SD-30 · Reviewed-proposal thresholds are capped at six signatures
- **EVM:** a trust-set threshold may be any value from 1 through the committee size; calldata does not impose Solana's 1,232-byte packet limit.
- **Solana:** `MAX_REVIEWED_SIGNATURES = 6`. Trust-set creation rejects threshold 0, threshold above the member count, or threshold above 6 with `BadTrustSet(6)`. Membership remains capped at 16 (SD-27); member revocation and distinct-signature counting are unchanged.
- **Measurement:** the signed v0 transaction with a real lookup table, compute-budget instruction, six Ed25519 signatures and a 69-byte evidence URI is exactly 1,232 bytes and executes successfully. Seven signatures need at least 1,274 bytes with a nonempty URI in the same instruction format. See SD-14 for legacy and longer-URI sizes; a six-signature client must use a compact evidence URI.
- **Client requirements:** for the measured account set, legacy transactions permit URI lengths of at most 190 bytes at one signature and 80 at two; three or more require a per-market address lookup table. With that lookup table, the URI budgets are 256 bytes for thresholds 1–4, 179 bytes at five and 69 bytes at six. The on-chain URI cap remains 256 bytes; packet constraints can require less. A client must build the table and check the complete signed wire size before submission. See `CAPACITY.md` for the table and encoding assumptions.
- **Alternatives:** staged signature verification (not chosen by the owner); accepting an unreachable threshold (rejected).
- **Tests:** `threshold_packet_bound_with_lookup_table` (CP07) executes the six-signature boundary and pins seven-signature overflow; `trust_sets_are_created_activated_and_revoked_and_watchdogs_beat` (CP07) rejects a 7-of-16 set, rejects 17 members, and creates/uses the valid 16-member set.
- **Approval:** **yes**. Owner directed the measured maximum to be enforced at trust-set creation on 2026-11-30. During the CP07 deep-audit fix, the owner confirmed retaining those limits with explicit URI-budget and lookup-table requirements. **Status:** approved.

### SD-31 · Treasury governance delegates its timelock to the configured multisig controller
- **EVM:** `BondTreasury.withdraw` and `setLimits` trust the configured governance address. CP07 task 5 calls for a governance multisig and a timelock account on Solana.
- **Chosen:** `OracleConfig.governance` must be the execution authority of a timelock-controlled multisig. The oracle checks that authority's signature; the external controller enforces the proposal threshold and delay. There is no additional timelock account in the treasury instructions. CP14 must verify the controller program, authority derivation, configured threshold and delay from chain state and prove that execution before the delay fails. A bare test signer proves authorization only and is not deployment-policy verification.
- **Alternatives:** implement a treasury-specific on-chain timelock account (not chosen by the owner).
- **Tests:** `ledgers_are_withdrawn_within_commitments_and_skim_credits_the_float` (CP07: signer and ledger constraints), `treasury_governance_is_a_timelocked_multisig` (CP14: deployed controller and delay).
- **Approval:** **yes**. During the CP07 deep-audit fix, the owner chose the external timelock-controlled multisig with verification at CP14. **Status:** approved.

### SD-32 · Native DEX index observations retain the publisher boundary
- **EVM:** `packages/pricefeed/src/native/kuru.ts` reads market parameters and L2 at one pinned block and rechecks its hash. `rules.ts` commits to the venue, mints, vault, YES orientation, schedule, depth/spread and failure policies. `collector.ts` and `publication.ts` validate the snapshot, then the publisher signs the existing observation envelope; the engine checks its signer, source/rules identity, sequence, freshness, spread and depth.
- **Chosen option P (owner approved 2026-12-01):** the Solana publisher reads the chosen DEX's market and book accounts coherently at finalized RPC context, checks owner/discriminator, market-to-book and mint bindings, and normalizes prices and quantities with integer arithmetic. It signs the existing `ObservationArgs` payload with Ed25519 (SD-08) and calls the existing `submit_observation`. The configured publisher remains trusted to report the book honestly, as on EVM. There is no new account-read path, instruction, IDL change or CU baseline in `eros-engine`.
- **Rules retained:** impact bid is depth-N VWAP rounded down, impact ask is rounded up, and price is the floor of their average (`book.ts`); it is not generally the best-bid/best-ask midpoint. Total side depth is floored into lots. Fresh authentic thin, crossed, wide or one-sided books produce the existing invalid-depth checkpoint with zero prices and observed depths. Stale, future, repeated/nonadvancing, inconsistent or transport-failed snapshots are withheld, letting the engine's existing carry/fallback rules apply. Identity failures stop publication. Preserve the existing 30-second freshness rule and caller-selected headroom, listing depth and spread; do not introduce a new bound. The lifecycle's healthy flat-depth book can make the impact midpoint equal the top-of-book midpoint without changing the pricing policy.
- **Chain-specific representation:** the new rules domain must bind the selected Solana DEX program, market/book accounts, 32-byte mint/vault identities and cluster. This cannot reuse the Kuru address-based ABI hash. Source time comes from the finalized account-response context's block time, not the HTTP receipt time or the last order's timestamp. `minContextSlot` is only a lower bound and cannot by itself prove a coherent snapshot; the implementation must establish one context for all required accounts and withhold on a missing timestamp or inconsistent read. The canonical hash is SHA-256 of ASCII `eros.openbook.native-index.v2`, then twelve 32-byte fields in order: cluster tag, market id, index source id, DEX program, YES market, YES bids, YES asks, YES mint, NO mint, collateral mint, vault, event-rules hash; then scheduled T as u64 LE, depth as u256 LE and spread WAD as u256 LE. The domain fixes YES orientation, fixed-root-only reads, finalized advancing slots and the stated impact-VWAP/failure policies. Rust and TypeScript share `solana/tests/fixtures/openbook-devnet-book.json`; independent SDK/hand arithmetic pins the prices and hash. The sampled devnet market is expired and proves archival layout/withholding only. The healthy guard and lifecycle books are created by the real DEX. The crossed guard case pairs genuine book sides from different fills because matching prevents a fixed-price book from resting crossed. The EVM rules path stays untouched.
- **CP08 deep-audit owner decision (2026-12-01):** ignore an unexpired out-of-domain level only after that side has supplied the entire impact quantity. It contributes neither price nor reported depth; a level encountered before that point still withholds with PriceOutOfDomain. Structural checks still scan the full book. This differs from Kuru's whole-book refusal and prevents a remote endpoint ask from blacking out an otherwise usable index. Rules domain v2 commits this policy; v1 commitments are not reused. Rust and TS share one endpoint-ask fixture that is ignored beyond the walk and refused when the required quantity reaches it.
- **Evidence retention:** unlike the EVM publisher, the Solana service does not compute a separate snapshot-evidence hash or retain a durable signed-packet journal; it returns transaction receipts. The publisher trust boundary is unchanged. The validator test exports an expected packet as test evidence, not a production journal.
- **History refresh (owner approved 2026-12-01):** the Solana trades route processes at most 100 signature rows/transactions per refresh, retaining per-market cursors, successful fills and transaction deduplication across RPC failures. Incomplete history is marked `complete: false` and continues on later refreshes; this is a service RPC bound, not a trading or index-depth limit.
- **Alternative R:** read the DEX accounts inside `eros-engine` without CPI. That changes the trust model, account surface, IDL, CU and parity obligations frozen by CP05–CP07. It requires a separate explicit owner instruction and is not implemented.
- **Tests:** `native_lifecycle_yes_and_invalid` (CP08), `thin_or_crossed_dex_book_is_refused_by_guards` (CP08).
- **Approval:** **yes**. On 2026-12-01 the owner approved P: publisher-signed Ed25519 observations with the existing engine guards and no engine changes. **Status:** approved.


### SD-33 · SPL token amounts and supplies use u64
- **EVM:** configured issuance cap is positive and at most 1e30 atoms; token operations and supplies are uint256.
- **Solana:** preserve the configured 1e30 cap and 256-bit native accounting. Classic SPL Token independently limits each balance, supply and transfer amount to u64; token overflow atomically rolls back the entire instruction. There is no silent cap reduction, wrap, truncation or replacement of the economic cap with u64::MAX. Clients surface both limits.
- **Tests:** `vault_solvency_under_churn` (CP08), `vault_binding_and_token_substitutions` (CP08).
- **Approval:** **yes**. On 2026-12-01 the owner approved keeping the EVM configured cap while accepting SPL's u64 balance/supply limits. **Status:** approved.

### SD-34 · SPL holders can forfeit claims by burning their own tokens
- **EVM:** only the vault can burn OutcomeToken; before resolution, YES supply = NO supply = outstanding sets.
- **Solana:** standard SPL self-burns are allowed. Burning forfeits redemption without releasing collateral or reducing the vault's outstanding-set accounting; excess backing remains locked, with no sweep authority. Donations also create no claims. Before resolution each token supply is at most outstanding sets and custody covers the sets; after resolution custody covers the remaining redeemable liability. Tests track external burns and donations separately from split/merge/redeem.
- **Tests:** `vault_solvency_under_churn` (CP08), `vault_binding_and_token_substitutions` (CP08).
- **Approval:** **yes**. On 2026-12-01 the owner approved standard SPL self-burns and locked excess backing. **Status:** approved.


### SD-35 · Canonical native vault initialization follows deployment governance
- **EVM:** the manifest chooses one separately deployed vault; its deployer supplies the cap and immutable binding inputs.
- **Solana:** one canonical vault PDA exists per market id. Only configured governance may initialize it or register its DEX markets once; this prevents a first caller from choosing someone else's cap. Only the native program upgrade authority may initialize the immutable native configuration. Bind/sync remain permissionless and split/merge/redeem retain owner authorization. No hot-path global counter or writable global configuration is introduced.
- **Tests:** `vault_binding_and_token_substitutions` (CP08), `native_lifecycle_yes_and_invalid` (CP08).
- **Approval:** **yes**. On 2026-12-01 the owner approved governance-controlled canonical initialization and one-time DEX registration. **Status:** approved.

### SD-36 · Native token and account enforcement replaces EVM-only mechanisms
- **EVM:** vault-only token mint/burn, EIP-2612, ERC-20 name/symbol storage, ReentrancyGuard, zero-address checks and a ShortTransfer balance-delta check.
- **Solana:** classic SPL mints have six decimals, vault-PDA mint authority and no freeze authority. Owner signatures replace allowance/permit for vault calls (SD-13); SPL mint initialization/ownership checks replace token constructor/mint-authority errors. Self-burns are SD-34. Native token metadata is a client manifest concern, not new on-chain state. Runtime CPI rules prevent indirect reentrancy; typed token-program, mint, decimals, owner and non-aliasing checks exclude fee-on-transfer/short-transfer routes. No unreachable Reentrancy or ShortTransfer variant is retained. ZeroAddress remains used when the supplied executable oracle is the all-zero System program; token receivers use SPL semantics. A token-account receiver is validated through SPL ownership/mint constraints rather than the EVM zero-address sentinel. The factory initializes an anchor atomically; duplicate creation reports MarketExists, while a separate reinitialization entry point is unnecessary. Arithmetic overflow is explicit instead of an EVM panic. Events keep their EVM names/field order with Solana keys and 32-byte wide integers. Explicitly constrain the generated event program account even on idempotent paths that emit nothing. Perp binding requires the existing LIVE stage: a CREATED market can still be abandoned and recreated (SD-23), unlike an EVM constructor deployment. Spot listing hashes use the engine SD-21 listing domain/32-byte keys; the spot halt snapshot retains Keccak over the exact 64-byte ABI market-id/time encoding. Oracle engine-only writable accounts become optional for a spot call, with canonical read-only None sentinels; existing perp wire order is preserved.
- **Listing/binding differences:** `create_spot_market` checks registry, resolution authority and collateral token at listing time; EVM can fail later at vault bind with BindingMismatch(4). Bind field 8 requires the oracle's canonical `resolution_signer` PDA, whereas EVM only rejects zero. `create_market`/`abandon_listing` accept only eros-engine/eros-native; EVM accepts any governance-set factory.
- **Spot CPI contract:** the native event authority is the trailing remaining account after feed authentication and allow-list providers. Providers are checked first, retaining BadAllowList precedence. Nonzero `book_capacity` is forwarded as nonempty `engine_init` and refused with BadListing(4). The atomic native initializer stores the listing hash; the EVM factory's separate post-creation `listingHash()` handshake is omitted for spot.
- **Redemption accounts:** both YES and NO token accounts must exist and pass mint/owner constraints even when one requested amount is zero; EVM `redeem(y, 0, receiver)` has no corresponding unused token-account requirement.
- **Tests:** `vault_binding_and_token_substitutions` (CP08), `vault_solvency_under_churn` (CP08), `native_lifecycle_yes_and_invalid` (CP08).
- **Approval:** **yes** under the owner’s 2026-12-01 delegation for EVM-equivalent and unavoidable Solana adaptations; SD-33–35 contain the explicit economic/access decisions. **Status:** approved.

### SD-37 · OpenBook fixed layout, local lot units and protocol event cost
- **EVM:** the native rehearsal uses zero maker/taker fees and 0.001 claim/price units; Kuru has its own book implementation and transaction costs.
- **Solana:** the local OpenBook fixtures use zero maker/taker fees, no expiry (`time_expiry == 0`), no order/consume/close administrators or price oracles, base lots of 1,000 atoms and quote lots of one atom. OpenBook's existing 500-lamport event-heap penalty applies to qualifying taking transactions. Decode the entire fixed 1,024-node-slot layout per side; impose no additional truncation or guard-depth limit. The existing listing depth/spread rules remain unchanged. The client uses OpenBook’s existing eight-event consume limit and signed-i64 quote-lot bounds; these are protocol interface limits, not reductions of Eros guard depth. This does not authorize public-devnet spending, production fees or a new engine limit.
- **Quote lifetime:** the pinned OpenBook [`Order::tif_from_expiry`](https://github.com/openbook-dex/openbook-v2/blob/f3e17421e675b083b584867594bf3cf4f675d156/programs/openbook-v2/src/state/orderbook/order.rs#L45-L59) clamps nonzero expiry to 65,535 seconds (18h 12m 15s). Spot quotes use expiry 0 (no expiry); the existing cancel-spot command removes them. Registration and TS policy checks reject expiring markets.
- **Tests:** `native_lifecycle_yes_and_invalid` (CP08), `thin_or_crossed_dex_book_is_refused_by_guards` (CP08).
- **Approval:** **yes**. On 2026-12-01 the owner approved this local fixture policy, fixed protocol fee and full fixed-layout reads. **Status:** approved.
