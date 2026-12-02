# Solana port: status

Branch: `port/solana`. The rules are in [`README.md`](README.md), and the suite to run every turn is in [`TESTING.md`](TESTING.md).

## Checkpoints

Status values: `not_started` · `in_progress` · `blocked` (say on what) · `unverified` (the work exists but a check couldn't run) · `done` (every exit criterion and the standing suite passed, with evidence in the turn log)

| ID | Title | Depends on | Status | Commit | Notes |
|---|---|---|---|---|---|
| CP00 | Ground rules & toolchain | — | done | see turn log | Every exit criterion passed locally. CI is unverified until `port/solana` is pushed. Pre-existing R3 environment failures recorded. |
| CP01 | Inventory & EVM→Solana mapping | CP00 | done | see turn log | 1,145 EVM items mapped; 18 spec deltas (SD-04, SD-05, SD-11 await owner approval); capacity estimates |
| CP02 | Math kernel crate | CP01 | done | see turn log | Kernel bit-exact vs Python reference and Solidity; SBF build; CU measured; WASM preview package passes the same vectors |
| CP03 | Order book crate | CP02 | done | see turn log | Rust book replays a 900-action Solidity session identically (1,607 lines); invariants and workflows pass; SBF build clean |
| CP04 | Risk & clearing crate | CP03 | done | `eros-risk`: 89 tests incl. a line-for-line replay of three Solidity `BookRiskEngine` sessions and gates G0–G7 | |
| CP05 | Engine program | CP04 | done | see turn log (2026-11-30 exit run) | `eros-engine`: 77 instructions (incl. 31 views); 35 LiteSVM workflow tests incl. the IDL-generated account-substitution table, the CU snapshot with leveraged worst cases, and every CP05-named delta test. Bounds: CP05 lowered them by measurement; CP06's CU optimisation raised them (owner, 2026-11-30): maxFills 8, 8 halvings per instruction, 3 liquidation examinations, 4 rollover pages, batch ≤ 3 places / 6 fills (SD-03a–e). R4: 7 frontend tests fail on live-RPC state in this environment (frontend unchanged). |
| CP06 | Engine tests & parity | CP05 | done | see turn log | 9 scenarios identical on EVM and Solana, plus 2 known-divergence scenarios that diverge exactly as written (SD-03a/b/c; CP05–CP07 audit fix 5) (`parity.sh`), `cu-check.sh`, program-level invariant fuzzing (3 seeds), CI R7/R8. CU optimisation deferred by the owner |
| CP07 | Oracle programs | CP02 | in_progress | | Pieces 1a (registry rules core) and 1b (registry accounts, governance setters, listing-text staging) done; open: `create_market`, resolution, signatures, CRE receiver, treasury, venue, router, faucet |
| CP08 | Native market on a Solana DEX | CP05, CP07 | not_started | | |
| CP09 | IDLs, SDKs, manifest | CP05, CP07 | not_started | | |
| CP10 | Off-chain services | CP09 | not_started | | |
| CP11 | Indexer | CP09 | not_started | | |
| CP12 | Frontend | CP09 | not_started | | |
| CP13 | Local end-to-end | CP10, CP11, CP12 | not_started | | |
| CP14 | Devnet deployment | CP13 | not_started | | |
| CP15 | Cutover, security, EVM retirement | CP14 | not_started | | |

## Open human inputs

| Needed for | Item | Status |
|---|---|---|
| CP00 | Install Agave 4.1.2 and Anchor 1.2.2 (AVM) on the dev machine; commands in `solana/TOOLCHAIN.md` | done (2026-11-29, by owner) |
| CP00 (R1) | Install Foundry 1.8.3 locally (`foundryup -i 1.8.3`) | done (2026-11-29, by owner) |
| CP00 | Push `port/solana` so the CI workflow runs (CP00's "CI green" criterion) | open |
| CP01 → CP07 | **SD-11**: approve or reject the `eros-venue` trust model (Eros arbiter multisig decides disputed assertions instead of UMA's token-holder vote) | done: option (A) only, for now (owner, 2026-11-29) |
| CP01 → CP03/CP05 | **SD-05**: approve the maximum live orders per market (proposed 16,384; `CAPACITY.md` §1) | done: approved 16,384 (owner, 2026-11-29) |
| CP05 | **SD-03d**: `roll_pages` takes at most 2 pages per call (EVM helper: 32) — measured | done: approved, 2 pages for now (owner, 2026-11-30) |
| CP01 → CP15 | **SD-04**: production upgrade policy for the programs (not needed for devnet) | open: owner chose to decide later, at CP14/CP15 (2026-11-29) |
| CP04 | **SD-24**: approve storing nine bounded counters (cursors, counts, the sampling slot) as `u64` instead of `uint256` (docs only; the code already does it) | done: approved (owner, 2026-11-29) |
| CP05 | Worst-case 8-fill trade at 1,229,518 CU (~12% headroom): when to optimise the per-fill cost | done: after the remaining CP05 items, in CP06; no `maxFills` change (owner, 2026-11-29) |
| CP05 (SD-03) | A liquidation that closes into the book costs 1,188,375 CU at one examination and exceeds 1.4M CU at two or more: reduce the per-close cost, or lower `MAX_EXAMINED` as a delta | done: option (c), lower the on-chain examination cap now and optimise the per-close cost in CP06 (owner, 2026-11-30) |
| CP05 (SD-18) | D1: approve the batched event self-CPI as an exception to `emit_cpi!` | done: approved on conditions (a) Anchor event-CPI format and (b) every recorded event reaches a batch, in order (owner, 2026-11-29) |
| CP05 | D2: `claim` before claims open | done: match EVM, `Unauthorized` (owner, 2026-11-29) |
| CP05 | D3: who may call `redeem_reserve` | done: match EVM, anyone; the escrow goes to the owner (owner, 2026-11-29) |
| CP02 → CP05 | **SD-03a**: the taker-cap halving search exceeds one transaction's compute (measured) | done: option (a), cap halvings on-chain (owner, 2026-11-29) |
| CP05 (SD-03a) | Confirm or change the on-chain halving cap `MAX_HALVINGS = 1` | done: after the CP06 CU optimisation, 8 per instruction, shared in a batch (owner, 2026-11-30) |
| CP06 (SD-03a–e) | New work bounds after the CU optimisation | done: maxFills 8, halvings 8, liquidation examinations 3, rollover pages 4; batches option A, at most 3 places and 6 fills (owner, 2026-11-30) |
| CP07 (SD-26) | Approve the claim-length bound being 2 bytes tighter on Solana (a numeric bound narrowed) | open (asked 2026-11-30) |
| CP05–CP07 | Reconcile `port/solana` (4acf10f, plus the CP00–CP04 audit fixes) with `port/solana-cp05-cp07` (CP05 re-implemented, CP06, CP07) | open: the owner merges these (2026-11-30) |
| CP02 | Where to build the preview-math package (CP02 task 5) | done: now, in CP02 (owner, 2026-11-29) |
| CP00 (R3) | Optional: `numpy` in the local Python for `reference/tests/audit` (CI installs it) | open |
| CP12, CP13 | A browser wallet or Privy test login that the agent's browser profile can use on localnet and devnet | open |
| CP07, CP10, CP14 | Chainlink CRE account and the Solana-write workflow owner key | open |
| CP10, CP14 | RPC provider key with devnet access | open |
| CP14 | Devnet deployer, upgrade-authority and multisig keys; devnet SOL | open |
| CP12, CP14 | Privy app with Solana enabled; Solana delegated-signing policies | open |

## Turn log

### 2026-11-29 agent: CP00 (part 1)
- **Did:**
  - Created local branch `port/solana` from `main` (`cadc119`). Not pushed.
  - Pinned the toolchain in `solana/TOOLCHAIN.md`: Anchor 1.2.2 + Agave 4.1.2 + platform-tools v1.57 as a tested pair, host Rust 1.96.0; sources and dates recorded.
  - Created the `solana/` workspace skeleton: `crates/eros-{math,book,risk}` and `programs/eros-{engine,oracle,venue,native}`. No logic; no program ids yet, since those come from `anchor keys sync` once the CLI is installed.
  - Workspace lints forbid `unsafe`, float arithmetic, unchecked arithmetic side effects and lossy casts.
  - Wrote the new root `CLAUDE.md` and the CI workflow `.github/workflows/solana-port.yml` (R1–R4 plus Solana host checks).
  - Fixed the R2 and R3 commands in `TESTING.md` to the invocations that actually work.
- **Commits:** none; the owner decides.
- **Tests (command → exit code):**
  - `cd solana && cargo fmt --all --check` → 0
  - `cd solana && cargo test --workspace` → 0 (no tests yet: skeleton)
  - `cd solana && cargo clippy --workspace --all-targets -- -D warnings` → 0
  - `anchor build` and the two-clean-clone reproducibility check → **unverified**: Agave/Anchor not installed (installer blocked in the agent sandbox)
- **Standing-suite baseline (pre-port, EVM unchanged):** logs in `artifacts/port/CP00/logs/`
  - R1 `cd contracts && forge build --sizes` → 1; `forge test` → 1 (945 passed, 8 failed). **Pre-existing, environment:** local Foundry 1.5.1 ≠ repo pin 1.8.3. `--sizes` applies EIP-170's 24 KiB instead of the configured 128 KiB, and the 8 `BookGasTest` tests hit "unknown cheatcode 0x04eedcdf" (forge-std/forge version mismatch).
  - R2 `cd oracle && forge test` → 1 (335 passed, 3 failed: missing `out/Finder.sol/Finder.json`). After `forge build`, the 3 suites pass (47/47). The R2 command is corrected to `forge build && forge test`.
  - R3 → 1. Suites `b` (171) and `integration` (7) pass. **Pre-existing, environment:** `a/test_a002` compares `/var/...` with `/private/var/...` (macOS temp symlink); `audit/test_spec_vectors` needs `numpy`, which isn't installed locally.
  - R4 `npm ci` → 0, `npm test` → 0 (155 passed), `npm run typecheck` → 0
  - R12 Journey A, with `browser-skill` on `npm run dev` against the live Monad testnet → **pass for rendering**. Screenshots are in `artifacts/port/CP00/browser/`.
    - Home, Markets (2 markets, live block 83,613,419), a market page (chart, ticket, book, trades, account; clicked Short YES, entered a size, toggled book view), Docs, Resolution and Portfolio all render. The dev server logged no errors.
    - Market data shows "No live price / Market waking up" because the market services (publisher, makers, keeper) aren't running. This is expected.
    - Console-error capture: **unverified** (`bsk debug console` needs a capture started before the page loads; use `bsk debug start` next time).
    - The browser tool rejected some clicks after the page raised "Connection interrupted"; re-opening each page in a fresh session worked. *Correction (CP01): the rejected clicks came from the agent's own zsh loop. `set -- $pair` doesn't word-split in zsh, so `bsk click` received an invalid ref. Not a browser or app fault.*
  - Journeys B and C: unverified (no wallet; not required until CP12).
- **Real vs mock:** EVM tests real (local); frontend real, reading the live Monad testnet; no Solana components yet.
- **Spec deltas:** none (CP01 creates `SPEC_DELTAS.md`).
- **Open questions / blocked on:** the owner installs Agave 4.1.2 + Anchor 1.2.2 (and ideally Foundry 1.8.3), then CP00 finishes with `anchor build` and the reproducibility check.
- **Next turn:** finish CP00 (anchor build, reproducibility, re-run R1 on Foundry 1.8.3), then CP01.

### 2026-11-29 agent: CP00 (part 2, complete)
- **Did:**
  - With the owner-installed toolchain (Agave 4.1.2, `cargo-build-sbf` 4.1.0, Anchor CLI 1.2.2 via AVM, Foundry 1.8.3), made the four programs empty Anchor programs (`#[program]` modules with no instructions).
  - Generated their ids with `anchor keys sync`, and copied them into `Anchor.toml` from `anchor keys list`:
    - eros_engine `H2GrtAMYgZvZGFdK6N5j12f4eAGGegmzb6Z3cxF5fofZ`
    - eros_oracle `8F6cBj6Zi3okNKK1bo2hn6AAsVyxegwdbdjj4RTojy6v`
    - eros_venue `4Jeoq1iswqxDMBARhpb7EUSbrtATx7XATQ5NRYpLiecz`
    - eros_native `9d4sfzyVrx6DkunS8K5uTFpzPiNdrR5r6xGuxvVGdZQ6`
    These are localnet ids; the keypairs are in `solana/target/deploy/` and are not committed.
  - Added the Anchor 1.2.2 template program features (`anchor-debug`, `custom-heap`, `custom-panic`) and the `target_os = "solana"` cfg lint.
  - Lowered the workspace `rust-version` to 1.95.0, the platform-tools rustc. Otherwise `anchor build` refuses: "eros-native requires rustc 1.96.0".
  - Repaired an interrupted platform-tools unpack (`cargo-build-sbf --install-only --tools-version v1.57 --force-tools-install`), which had made the AVM wrapper fail with "Failed to link Rust toolchain".
  - Changed R1 to `FOUNDRY_PROFILE=ci forge test` in `TESTING.md` and CI.
  - Added an SBF compile job to CI.
- **Tests (command → exit code):**
  - `cd solana && anchor build` → 0. Four programs, 49,856 bytes each, plus IDLs. Log: `artifacts/port/CP00/logs/anchor-build.log`.
  - **Reproducibility workflow:** two copies of `solana/` (without `target/`) in separate scratch directories, each `anchor build` → 0. SHA-256 of every `.so` is identical across copy a, copy b and the repo build:
    - engine `1c6d4c3c…3704`
    - native `4ef91744…76a1`
    - oracle `7a475ee3…c332`
    - venue `456fba90…6399`
  - `cargo fmt --all --check` → 0, `cargo test --workspace` → 0, `cargo clippy --workspace --all-targets -- -D warnings` → 0.
  - R1 on Foundry 1.8.3:
    - `forge build --sizes` → 0. BookRiskEngine runtime is 122,737 B against the 128 KiB limit.
    - `FOUNDRY_PROFILE=ci forge test` → 0 (929/929, 142 suites).
    - Plain `forge test` on 1.8.3 → 1 (701 passed, 33 failed, all "create initcode size limit" / `CreateContractSizeLimit` in harness setUp). That's why R1 uses the repo's `ci` profile.
  - R2 on Foundry 1.8.3: `forge build` → 0, `forge test` → 0 (355/355).
  - R3 and R4: unchanged from part 1 (R3 pre-existing environment failures; R4 pass).
  - R12 Journey A: from part 1 (pass for rendering; console capture unverified).
- **Not verified:** the CI workflow hasn't run, because `port/solana` isn't pushed.
- **Real vs mock:** everything real and local; no mocks.
- **Spec deltas:** none.
- **Next:** CP01 (inventory and EVM→Solana mapping).

### 2026-11-29 agent: CP01 (complete)
- **Did:**
  - Inventoried every deployable EVM contract from the forge artifacts: 38 contracts with ABI items, **1,145 items** (functions, events, errors, constructors). Abstract bases are covered through their deployable child (e.g. every `risk/*` external function through `BookRiskEngine`).
  - Wrote `docs_port/mapping/overview.md`: programs; account model and PDA seeds; keypair zero-copy accounts for `Book`/`TraderTable`/`ObservationStore`; roles → signers; six cross-program flows; conventions.
  - Wrote `solana/scripts/gen_mapping.py`, which generates `docs_port/MAPPING.md`. Every state-changing function (140+), constructor, computed view and keyed read has an explicit curated rule; anything unclassified makes the generator fail.
  - Wrote `docs_port/SPEC_DELTAS.md` (SD-01…SD-18, each with reason, alternatives, chosen option, spec section, named tests with owning checkpoint, approval and status) and `docs_port/CAPACITY.md` (account sizes and rent, CU risk table from EVM gas data, transaction-size budgets, devnet funding).
  - Added guards: `solana/scripts/check_mapping.py` (coverage, unmapped rules, stale doc) with workflow tests `solana/scripts/test_check_mapping.py`, and `solana/scripts/check_deltas.py` (format, citation integrity, pending tests; `--strict` at CP15). Wired them into CI as R14 (`TESTING.md`).
- **Findings that shape later checkpoints:**
  - (a) Listing packs (3.6–4.4 KB; claim templates up to 32 KB) don't fit a 1,232-byte transaction, so they must be staged into `MarketText` (SD-15).
  - (b) The CRE Solana guide (updated 2026-10-19) documents the forwarder-authority PDA check but **not** how to verify the workflow id/owner (SD-10, CP07 must close this before production).
  - (c) `submit_reviewed_proposal` with threshold 2 is ≈ 1.1 KB, so it needs a lookup table (CAPACITY §4).
  - (d) A full-size market's rent is ≈ 17.6 SOL, so the proposal is to start at 3.8 SOL and grow on demand (SD-05/SD-06).
  - (e) The 64-failing-maker taker case (1.27M gas on EVM) is the main CU risk for `maxFills` (SD-03).
- **Sources:**
  - CRE Solana facts come from `docs.chain.link/cre/guides/workflow/using-solana-client/onchain-write-ts.md` (updated 2026-10-19). The `/cre/capabilities/solana-write` page returned 404.
  - Forwarder program ids from that page are recorded only as reference in SD-08/SD-10; they are not used anywhere yet and are verified in CP07.
- **Tests (command → exit code):**
  - `python3 solana/scripts/gen_mapping.py` → 0 (wrote MAPPING.md, 1,145 items)
  - `python3 solana/scripts/check_mapping.py` → 0
  - `python3 -m unittest solana/scripts/test_check_mapping.py` → 0. 6 workflow tests: fresh generation passes; dropping a documented instruction, removing a state-changing rule, an argument-taking view without a rule, an overview edited without regenerating, and a row for a removed EVM function are each caught.
  - `python3 solana/scripts/check_deltas.py` → 0 (18 deltas; 39 named tests, all pending for their checkpoints; awaiting approval: SD-04, SD-05, SD-11)
- **Standing suite:** logs in `artifacts/port/CP01/logs/`
  - R1 `forge build --sizes` → 0; `FOUNDRY_PROFILE=ci forge test` → 0 (929/929)
  - R2 `forge test` → 0 (355/355)
  - R3 → `a` 1 and `audit` 1: the same two pre-existing environment failures as CP00 (`test_a002` macOS `/private/var` path; `test_spec_vectors` missing numpy). `b` 0 (171) and `integration` 0 (7).
  - R4 `npm test` → 0, `npm run typecheck` → 0
  - Solana host (`cargo fmt --check`, `cargo test`, `cargo clippy -D warnings`) → 0
  - R14 → 0 (above)
- **R12 Journey A** (`browser-skill`, live Monad testnet read): **pass**.
  - Clicked Home → Markets (2 markets) → politics perp market (Long YES, size 1.5 entered; ticket shows "COLLATERAL NEEDED") → Docs → Resolution → Portfolio. Each nav click landed on the right page.
  - Screenshots are in `artifacts/port/CP01/browser/`.
  - Console captured from page load (`bsk debug start`): 19 entries, all `503` from `/api/price-history/<engine>`. The route serves stored chart history from `frontend/var/price-history/`, which is gitignored and filled by a collector in deployed environments; it doesn't exist in a fresh checkout. **Environment condition, not a regression**: the chart shows "No observations yet". No other console errors. Logs: `R12-console.json`, `R12-requests.json`.
- **Real vs mock:** everything real and local; no Solana runtime involved in CP01.
- **Spec deltas:** SD-01…SD-18 added. Owner decisions needed: SD-11 (trust model), SD-05 (maximum live orders), SD-04 (production upgrade policy).
- **Next:** CP02 (math kernel crate). CP07 work that depends on SD-11 waits for the owner's decision.

### 2026-11-29 agent: CP02 (math kernel; in progress)
- **Did:**
  - Ported every library in `contracts/src/math/*` to `solana/crates/eros-math` (`no_std`, ~1,900 Solidity lines → 9 modules). Every Solidity revert is a typed `MathError`; no wrapping arithmetic; `clippy::arithmetic_side_effects` and lossy casts are denied.
  - 256-bit values use `ethnum` 1.5.3; full-precision `mul_div`, `mul_div_up` and `mul_mod` fall back to `ruint` 1.21.1 only when `x·y` overflows 256 bits.
  - `PricingMath`'s `block.chainid` switch became an explicit `PricingProfile` (SD-19).
  - Wrote `solana/scripts/export_math_vectors.py`. It writes JSON vectors from the **unchanged** Python reference (B-lane generators replayed with the same seed, so the inputs equal `RiskDifferential.t.sol`'s), plus a directed-rounding oracle of exact fractions. `--check` keeps them current.
  - Wrote `solana/scripts/sample_solidity_kernel.py`. It generates a test-only harness `contracts/test/port/KernelSample.t.sol` (no EVM source or config changed), runs 400 random risk profiles and 400 premium segments through the Solidity kernel, and records the outputs for a bit-exact comparison.
  - Added `solana/tests/math-bench` (test-only SBF program) and a LiteSVM 0.15.2 harness pinned to Agave 4.1.2 (the pinned runtime) to measure CU. Results are in `CAPACITY.md` §3a.
  - CI reworked for speed after the first GitHub run (R3 failed in two task-runner tooling tests that need forge; R1 ran 25 min under the 10k-run profile and was cancelled):
    - every push: CI-sized fuzzing (256 runs; invariants 16 × 32), forge/cargo/Agave caches, R3 without the tooling suite;
    - `.github/workflows/evm-deep.yml`: the full 10k-run profile and the tooling suite, nightly and on demand.
  - Made the browser check conditional (only when the frontend's inputs change), per the owner's instruction.
- **Findings:**
  - (1) **SD-03a.** The taker-cap halving search costs ~47k CU per halving. 41 halvings exceed the 1.4M CU transaction limit (pinned by bench case 12), so EVM-style automatic down-sizing can't run on-chain. A decision is needed before CP05.
  - (2) One admission check ≈ 89k CU, so 8 maker fills ≈ 720k (fits). The EVM's 64-maker worst case doesn't fit (SD-03).
  - (3) `cargo-build-sbf` reports stack-frame overflows as "Error:" but **exits 0**. The bench overflowed its 4 KiB frame and failed at runtime with an access violation until each workload got its own non-inlined function. CI now fails on those messages.
  - (4) `HazardMath.tail`'s `EPS_PRIME_ZERO` branch is unreachable with integer inputs (ε′ ≥ W/(W − a) ≥ 1); this is pinned by a test, and the behaviour is unchanged.
- **Tests (command → exit code):**
  - `python3 solana/scripts/export_math_vectors.py --check` → 0
  - `cargo test -p eros-math` → 0, 21 tests:
    - reference parity (bit-exact): num (mul_div/mul_mod/sqrt/floor/ceil incl. 512-bit and overflow cases), 256-step fill trace (cash, positions, deficits, reserve slacks, conservation), equity/payout, premium;
    - B lane: margin and tail within T-1, TWAP/bankruptcy/stage exact, size estimate ±1, all-prefix admission safety by enumeration;
    - directed rounding vs exact fractions: hazard (39 capped + 261 rounded), horizon, ε′/k, σ;
    - domain/bounds: calibration failures → full backing (81 exact-reason checks), bound edges typed, SD-16 cash bound;
    - proptest: IM monotone in size, seed `0x4552_4f53`, 512 cases;
    - Solidity parity: 400 random profiles bit-exact (52 leveraged, every full-backing reason) + 400 premium segments.
  - `cargo-build-sbf` for `eros-math` and the bench → 0, with 0 frame-overflow lines
  - `cargo test -p eros-math-bench --test cu` → 0 (13 workloads; case 12 confirmed over budget)
  - `cargo test --workspace` → 0 (24 passed); `cargo clippy --workspace --all-targets -D warnings` → 0; `cargo fmt --check` → 0
  - `python3 solana/scripts/sample_solidity_kernel.py --check` → 0
- **Standing suite:** logs in `artifacts/port/CP02/logs/`
  - R1 `forge build --sizes` → 0; fast-fuzz `forge test` → 0 (930/930, 15 s, including the new harness test)
  - R2 → 0 (355/355)
  - R3: `a` without `test_a002` → 0, `b` → 0, `integration` → 0, `audit` → 1 (pre-existing: missing numpy locally)
  - R4 → 0
  - R5/R6 → 0
  - R14: `check_mapping` → 0, guard tests → 0, `check_deltas` → 0 (20 deltas, 2 of 42 named tests exist)
  - **R12 skipped:** CP02 adds only code under `solana/`, and the frontend and every input it reads are unchanged.
- **Real vs mock:** everything real; the CU numbers come from the real Agave 4.1.2 runtime in LiteSVM; the Solidity kernel ran unchanged.
- **Spec deltas:** added SD-03a (needs approval) and SD-19; SD-05 approved (16,384); SD-11 approved (option A).
- **Open:** CP02 task 5 (preview-math package: WASM build of `eros-math` vs a TS port; proposed WASM, built with the SDKs in CP09); SD-03a decision.
- **Next:** close CP02 per the owner's choice on task 5, then CP03 (order book crate).

### 2026-11-29 agent: CP02 (part 2, complete)
- **Did:**
  - Built the preview-math package as the owner asked (CP02 task 5):
    - `solana/crates/eros-math-wasm` compiles the **same** `eros-math` kernel to wasm32 with wasm-bindgen 0.2.130 (crate and CLI pinned equal).
    - `solana/clients/preview-math` (`@eros/preview-math`) wraps it. JSON in/out with decimal strings for 256-bit values; exports `sideMargin`, `health`, `admit`, `deriveStage`, `bankruptcyTick`, `sizeEstimateLots`, `feeCommitment`, `settlementPreview`, `fundingRate`, `twap`.
    - Decision recorded as SD-20: WASM, not a TS port, so UI and programs can't drift.
  - Added CI step R6c (prebuilt wasm-bindgen; WASM build plus the package tests).
  - SD-03a approved by the owner: option (a), cap the halvings on-chain.
- **Tests (command → exit code):**
  - `sh solana/clients/preview-math/build.sh` → 0 (244 KB wasm)
  - `npm test --prefix solana/clients/preview-math` → 0, 6 tests:
    - margin within T-1 of the Python reference;
    - **margin bit-identical to the Solidity kernel on all 400 random profiles**;
    - stage, bankruptcy and TWAP exact; size estimate ±1;
    - settlement payouts exact;
    - admission never admits a set the reference finds unsafe;
    - typed errors surface as `MathError::…`.
  - `cargo fmt --check` → 0; `cargo clippy --workspace --all-targets -D warnings` → 0 (WASM crate included, `unsafe_code = forbid` still holds); `cargo test --workspace --exclude eros-math-bench` → 0 (23 passed)
  - `python3 solana/scripts/check_deltas.py` → 0 (21 deltas; awaiting approval: SD-04 only)
- **Standing suite:** EVM, reference and frontend unchanged since part 1 (no file under `contracts/src`, `oracle/`, `reference/` or `frontend/` touched), so those results stand. R12 skipped (frontend and its inputs unchanged).
- **Next:** CP03 (order book crate).

### 2026-11-29 agent: CP03 (complete)
- **Did:**
  - Ported `contracts/src/Book.sol` to `solana/crates/eros-book` (`no_std`):
    - `#[repr(C)]` `Pod` layout ready for zero-copy accounts: `BookHeader` with two 16 × u64 bitmaps, `[[Level; 2]; 1000]`, and a fixed-capacity `Order` slab with free list and generations (id = gen << 24 | slot);
    - LIMIT / IOC / POST_ONLY, reduce-only, the five cancel reasons, `max_fills`-bounded matching, batch, cancel-all epochs, forced (liquidation) IOC;
    - expiry by slot (SD-01); `BookFull` for a full slab (SD-05); MIP-8 sentinel bits and `Level.used` dropped.
  - The risk seam is the `BookRiskHooks` trait with the same call order as `IBookRiskHooks`; `permit` is mutated in place, as Solidity's memory struct is.
  - Wrote `solana/scripts/sample_solidity_book.py`. It generates a test-only harness `contracts/test/port/BookSample.t.sol` that replays a 900-action scripted session on the unchanged `BookHarness`, decodes every event from `vm.getRecordedLogs`, and records returns, reverts and the final book state.
  - The scripted risk double in `tests/support` is a line-for-line port of `BookHarness`'s hooks.
  - CI checks the book sample stays current (R6b).
- **Tests (command → exit code):**
  - `cargo test -p eros-book` → 0, 8 tests:
    - **differential replay: identical to Solidity on all 1,607 lines** (254 placements, 200 fills, 103 cancels across self-trade, failed-check, expired and user reasons, 54 rejections, 174 reverts of 4 kinds, final levels, slots, free list and positions), with structural invariants checked after every successful action;
    - price-then-time sweep;
    - adversarial touch bounded by `max_fills` and never resting crossed;
    - retired generation never reissued (SD-05);
    - `BookFull` typed and state kept (SD-05);
    - expiry inclusive of the expiry slot (SD-01);
    - reduce-only maker clipped (CLIPPED, the reason the session didn't produce);
    - proptest, 256 cases, seed `0x4552_4f53`: invariants and no crossed book after every random step.
  - `cargo-build-sbf` for `eros-book` → 0, with 0 frame-overflow lines
  - `cargo fmt --check` → 0; `cargo clippy --workspace --all-targets -D warnings` → 0
  - `python3 solana/scripts/sample_solidity_book.py --check` → 0; `sample_solidity_kernel.py --check` → 0
  - `check_mapping` → 0; `check_deltas` → 0 (6 of 43 named tests now exist)
- **Standing suite:**
  - R1 fast fuzz → 0 (931/931; the +1 is the new book harness test).
  - Skipped because their inputs are unchanged: R2 (`oracle/`), R3 (`reference/`), R4 and R12 (`frontend/`).
- **Real vs mock:** the book is real. Risk is the scripted double, identical to the Solidity harness's scripted hooks; real risk joins in CP04.
- **Capacity:** measured layout sizes are recorded in `CAPACITY.md` §1: the book's fixed part is 48,272 B; 16,384 orders ≈ 10.37 SOL rent.
- **Next:** CP04 (risk and clearing crate).

### 2026-12-02 agent — CP04 (modules a–f)
- **Did:** ported the whole risk and clearing engine to `solana/crates/eros-risk`, one module at a time (read a part, port it, test it):
  - (a) storage and the accounting base;
  - (b) funding, premium, account sync and epochs;
  - (c) takeover, freeze, floor page, snapshot, payout, claims, the `ReserveVault`, and the `CollateralVault` ledger logic;
  - (d) price ingress, observation rings, risk pricing, source guards, listing/calibration and the monitor;
  - (e) the accounting↔risk bridge, ClearingCore, liquidation fees, order reservations, admission, the `BookRiskHooks` implementation joining `eros-book`, the lifecycle (stage sync, grace) and previews;
  - (f) floor sweep, liquidation (pair, book close, takeover), views, resolution, INVALID price, settlement controller, depth sampler and the `BookRiskEngine` constructor.
- **Storage:** zero-copy Pod structs, with wide integers stored as little-endian `u64` words. The state machine is pure: clock, events, custody effects and hashing come through `Host`. Every error keeps its Solidity name.
- **Behaviour kept from EVM, including quirks:**
  - unwritten `_res`/`_permit` storage is all zero (`minAskTick = 0`), not `emptySums()`;
  - a placement during the backing floor reverts `BadState` inside the posting, not at the risk gate;
  - the release decision uses raw `_params`, not the effective params.
- **Not ported, because nothing in the EVM engine calls it** (recorded in module docs):
  - OrderRisk sidecars;
  - `_setReservations`, `_releaseOldReservation`, `_reserveFill`;
  - the backstop/recovery entry points (`_bindBackstop`, `_applyBackstop`, `_enableListedRecovery`);
  - `_classifyAmend`, `_riskAmendDown`, `_cancelAllTopLevel`;
  - `_riskAccrualCutoff`, `_riskFundingCutoff`.
- **Settings the EVM fixed by chain or code:**
  - pricing profile (SD-19);
  - `max_halvings` (SD-03a; 64 for now, CP05 measures);
  - a taker-fee seam that is 0 in `BookRiskEngine` (the EVM fee test harnesses set it).
- **Commits:** none yet.
- **Tests (command → exit code):**
  - `cargo test -p eros-risk` → 0, 48 tests in 12 files. Highlights:
    - lifecycle YES/NO/INVALID through the book, hourly rollovers, the T−12.5 h/T−12 h/T−1 h wind-down, floor sweep, halt, snapshot and payout chunks, and claims. Payouts are hand arithmetic, and the vault custody identity is checked after every step.
    - liquidation cascade into book bids, per-slot pacing, thin liquidity never triggering a takeover, and takeover only at fresh equity ≤ 0.
    - ring-wrap TWAPs against an independent per-second integral.
    - the FastStartup port, with the Solidity expected values: activation at exactly +60 s, mark 0.50.
    - preview cap equals executed cap under leverage.
    - SD-02, SD-01 and SD-07 named tests.
  - `cargo clippy --workspace --all-targets -D warnings` → 0; `cargo fmt --all --check` → 0
  - `cargo test --workspace --exclude eros-math-bench` → 0 (79 tests)
  - `cargo-build-sbf` for `eros-risk` → 0, with 0 frame-overflow lines. A library crate's frame check is only conclusive when it's linked into a program, so CP05 re-checks it.
  - `check_mapping` → 0; `check_deltas` → 0 (11 of 44 named tests exist).
- **Standing suite:** skipped, because its inputs are unchanged: R1/R2 (no `contracts/` or `oracle/` change), R3 (`reference/`), R4 and R12 (`frontend/`).
- **Real vs mock:** the engine, book and vault ledger are real. The host is a recording test double; signature checks happen outside the state machine by design.
- **Spec deltas:** SD-21 added (identifier hashes; 32-bin envelope storage).
- **Capacity:** `CAPACITY.md` §1a, measured layouts.
- **Next:** CP04g, the generated forge harness on the real `BookRiskEngine` with a line-for-line Rust replay, plus the gate (G0–G7) and audit-regression suites. CP04 is not `done` until then.

### 2026-12-02 agent — CP04g (differential replay, gates, audit regressions) → CP04 done
- **Did:**
  - Wrote `solana/scripts/sample_solidity_engine.py`. It generates the test-only `contracts/test/port/EngineSample.t.sol`, which runs three scripted sessions on the unchanged `BookRiskEngine`: real CollateralVault, MockUSDC and MockResolutionAuthority, chain id 10143 (FastTestnet), about 4,000 actions each.
  - Each session covers: deposits and allocations, activation, warm-up quoting, signed observations, `samplePerp`, the calibrated profile staged and activated at a rollover, 24 hourly rollovers, trading windows, a leveraged stress window with liquidations, the floor sweep, monitor actions, halt (early via finality / scheduled), YES/NO/INVALID (fallback), snapshot and payout chunks, claims, LP notice and redemption, treasury and keeper withdrawals.
  - Python decodes every engine and vault log into canonical lines; bytes32 values become first-seen labels (SD-21). The vector keeps the actions plus a per-action line count and hash; the full lines go to `artifacts/port/CP04/` (gitignored).
  - `tests/differential.rs` replays all three sessions on `eros-risk` + `eros-book` + the vault ledger. **Every action matches, about 43,000 lines in all.** A planted one-second change to the surcharge window is caught at action 2094.
  - Every difference found on the way was a harness or test bug:
    - forge records logs of reverted calls;
    - a `vm.prank` consumed by a getter;
    - a shadowed constant in the Rust test.
  - The sessions skip unless `EROS_ENGINE_SAMPLE` is set (the generator sets it), so R1 is unchanged.
- **Gate equivalence** (same fixtures and expected values; the EVM mock book is replaced by real `eros-book` orders):
  - G0 units/enums/oracle map/rounding/smoke/fuzz-agreement, G1 directed primitives and the combined trace, G2 admission/envelope/funding/premium/cutoffs/payoffs: ported (11 tests).
  - G3 allocation, contexts, bootstrap path, guarded release ×2: ported (5).
  - G4 rest/fill/fees, funding old-then-new OI with neutral touches, stale epoch, rollover blocking, cancel-then-withdraw: ported (5). `test_unexpectedAssertionRollsBackAllFills` is not ported. It needs EVM fault injection (`CombinedEngineFault`), and the property it checks (a failed instruction discards every write) is transaction atomicity, which the harness models by restoring the snapshot on any error.
  - G5 book close/keeper fees, pair reduction, takeover, floor sweep, halt during rollover ×4 states: ported (5).
  - G6 NO/YES/INVALID-TWAP/INVALID-fallback/fee fraction: ported. Constant-work finality is ported as "no trader row changes, same events at 2 and 34 accounts"; CP05 measures CU (6).
  - G7 EndToEnd ×5 and ReleaseDefaults: ported (6).
- **Finding:** G5 and EndToEnd call `liquidate(…, maxExaminations = 64)` against the mock book. Against the real book, and so in the production `BookRiskEngine` with `maxFills = 8`, the forced IOC reverts `BadMaxFills` above 8. The Rust ports use 8 and assert the 64 case reverts. This is EVM behaviour, not a port difference.
- **Audit regressions:** A-F01 (pre-activation exit after T) and A-F03 (protocol fee stays separately classified) ported with the Solidity expected values. A-F02 is a kernel property, covered by `eros-math` `premium_cumulative_matches_reference_exactly` on the same 32 vectors.
- **CI:**
  - `solana-port.yml` R6b now runs `sample_solidity_engine.py --check`.
  - The SBF job also builds `eros-book` and `eros-risk`.
- **Tests (command → exit code):**
  - `cargo test -p eros-risk` → 0 (89 tests)
  - `cargo test --workspace --exclude eros-math-bench` → 0 (120)
  - `cargo fmt --all --check` → 0; `cargo clippy --workspace --all-targets -D warnings` → 0
  - `export_math_vectors.py --check` → 0; WASM preview build and test → 0
  - SBF builds of every program, the bench, eros-math, eros-book and eros-risk → 0, with 0 frame-overflow lines; `cargo test -p eros-math-bench --test cu` → 0
  - R1 (`FOUNDRY_PROFILE=ci`, fast fuzz) → 0: 931 passed, 3 skipped (the engine sessions)
  - R2 `oracle/` → 0 (355)
  - R14 guards → 0
  - kernel, book and engine sample `--check` → 0
- **Seeds:** sessions `0x45524f530401/02/03`; the G0/G1 property streams use seeds `0x4552_4f53` and `0x4552_4f53_0001`.
- **Deviations from the CP04 plan, recorded:**
  - The lifecycle payouts are hand arithmetic, not from the Python reference (it has no engine-level lifecycle). Both accounts stay fully backed, so the values are exact.
  - The coverage-under-stress property is carried by the three randomized sessions: every posting asserts both reserve inequalities, and Solidity and Rust agree on every accept and reject.
- **Standing suite:** R3 and R4 skipped, because `reference/` and `frontend/` are unchanged (both green in the CP02 CI run). R12 skipped, because nothing the browser shows changed.
- **Real vs mock:** the engine, book and vault ledger are real; the Solidity side is the unchanged production engine.
- **Next:** CP05 (engine program).

### 2026-11-29 Claude — CP05 (engine program), part 1
- **Did:**
  - `eros-engine` (Anchor 1.2.2): accounts per MAPPING §2 with the SD-23 refinements; a program-side `eros_risk::Host` over the vault accounts (deny by default: an owner whose account is not supplied fails `MissingVaultAccount`); 45 instructions: factory (`initialize_global`, upgrade authority only; `create_market`, registry only, listing-hash check; `init_market_accounts`, the engine constructor and `_initBook(8)` over client-created `#[account(zero)]` accounts), vault (`deposit`, `withdraw`, `withdraw_fees`, `allocate`, `allocate_reserve`, `release`), trading (`place_order`, `cancel`, `cancel_all`, `batch`, `liquidate`), keeper paths, `submit_observation` (ed25519 precompile introspection, SD-08), oracle-only `halt`/`settle`/`settle_invalid` (checked against `Global` and by the engine), monitor and governance (`write_params` + `stage_risk_params`, SD-22), claims and redemption with SPL `transfer_checked` after the state update, views via return data.
  - Events: `EngineEvent` generated from `eros_risk::Event` + `eros_book::BookEvent` (`solana/scripts/gen_engine_bindings.py`, rustfmt-normalised, `--check` in CI); batched event CPIs flushed mid-instruction (SD-18 amended).
  - `eros-risk` changes (CP04 suites rerun, 90 pass incl. the Solidity replay): the per-market vault half moved into market storage (`custody.rs`, SD-23); verified owner→row hints; `ParamsView` borrows `ParamsS` and the margin call runs out of line (SBF 4 KiB frames); `check_engine_config` extracted so `create_market` runs the constructor's clock-free checks; `extern crate alloc` for the one boxed initial profile.
  - `solana/tests/engine-tests` (LiteSVM 0.15.2 with precompiles, deterministic keys): bootstrap journey, vault journey, trader money journey, lifecycle YES/NO/INVALID through SPL claims, 1,025-trader capacity, account-substitution table from the IDL, CU snapshot with the worst-case taker.
  - Committed: the IDL `solana/idl/eros_engine.json`, `solana/snapshots/engine-cu.json`; CAPACITY §3b; TESTING R7; CI runs R7 after the SBF build and the bindings check in R5.
- **Found and fixed by the new tests:** the event-CPI `program` account was unchecked (substitution table; now checked before dispatch); `write_params` loaded a read-only account mutably; return data was cleared by the event CPIs (set after them now); heap exhaustion on an 8-fill trade (events kept as 288-byte structs in a doubling `Vec`; now serialized, bounded, flushed); four SBF frame overflows once eros-risk was linked.
- **Commits:** none (not requested).
- **Tests (command → exit code):**
  - `cargo test -p eros-risk` → 0 (90)
  - `anchor build -p eros_engine` → 0 (1,458,080-byte program; IDL equals the committed one)
  - `cargo-build-sbf` of every program, the bench and eros-math/eros-book/eros-risk → 0, 0 frame-overflow lines
  - `cargo test -p eros-engine-tests` → 0 (11), also against the `cargo-build-sbf` build CI uses
  - `cargo test --workspace` → 0 (133, with both SBF builds present)
  - `cargo fmt --all --check` → 0; `cargo clippy --workspace --all-targets -- -D warnings` → 0; `gen_engine_bindings.py --check` → 0
  - R14: `forge build` (contracts, oracle) → 0; `check_mapping.py` → 0 (1,145 items, MAPPING regenerated); `test_check_mapping` → 0; `check_deltas.py` → 0
- **Standing suite:** R1/R2 tests not rerun: `contracts/` and `oracle/` are untouched (forge build ran for R14). R3, R4 skipped: `reference/` and `frontend/` unchanged. R12 skipped: no deployment exists and nothing the browser reads changed; CP05's "R12 Journey A" exit criterion is therefore open.
- **Real vs mock:** program, book, engine, SPL Token and the ed25519 precompile are real (LiteSVM runtime pinned to Agave 4.1.2); the registry and resolution authorities are test keypairs standing in for the eros-oracle PDAs (CP07).
- **Spec deltas:** SD-18 amended; SD-22, SD-23 added (proposed, no approval needed).
- **Measured:** worst-case `place_order` (8 fills) 1,229,518 CU (~12% under the limit); every instruction is in `engine-cu.json`.
- **Open questions / blocked on:** whether to spend CP05/CP06 time on lowering the ~150k CU per fill before mainnet is ever discussed (no delta proposed: it fits); SD-04 production upgrade policy (unchanged, open).
- **Next turn:** finish CP05: `grow_book` (SD-05), `roll_pages`, `backstop_fund`, and the tests the deltas name for CP05 (sweep and liquidation at max work, the SD-03a oversized taker, max batch per transaction, Token-2022 rejection, same-slot book sample, cross-market observation).

### 2026-11-29 Claude — CP04 review fixes (five)
- **Did** (each with a regression test written first and seen failing on the old code):
  1. `submit_observation`'s digest is tied to the observation. `Engine::observation_digest` = sha256 over the domain, the `Market` PDA and the 280-byte encoding; any other signed digest is `BadSignature`. The program signs over the same digest (market PDA instead of program id). Tests: `a_signature_over_any_other_observation_or_market_is_refused` (failed: no tie), `observation_signed_for_other_market_or_cluster_is_rejected` (CP05, SD-08).
  2. `sample_perp`'s slot-0 sentinels replaced by `SampleState.has_sampled` / `has_pending` (`Market` +8 bytes, now 9,424 B as a PDA). Test: `book_captures_behave_the_same_from_slot_zero` (failed: `SameBlockBookSample` on the first capture at slot 0).
  3. `account_risk_view` (and `grace_expired`) read an unknown id's grace as zero, as `_grace[trader]` on EVM, so the view is the zero view instead of `UnknownTrader`. Test: `the_risk_view_of_an_unknown_trader_is_the_zero_view` (failed: `UnknownTrader(0)`).
  4. `profile_hash_of` is canonical: only live envelope bins are hashed (domain `eros.risk.profile.v2`). Test: `the_profile_hash_ignores_bins_past_each_envelope` (failed: different hashes).
  5. SD-24 (docs only, needs-approval): the bounded counters stored as `u64`.
- **Also:** SD-08 and SD-21 describe the new digests; CAPACITY §3b `Market` size; IDL unchanged.
- **Commits:** none (not requested).
- **Tests (command → exit code):** `cargo test -p eros-risk` → 0 (94, incl. the Solidity replay, unchanged); `anchor build -p eros_engine` → 0, 0 frame-overflow lines; `cargo test -p eros-engine-tests` → 0 (12, CU snapshot within 5%); workspace, fmt, clippy, bindings check, R14 as below.
- **Standing suite:** R1/R2 not rerun (EVM tree untouched); R3/R4 skipped (unchanged); R12 skipped (nothing the browser reads changed).
- **Real vs mock:** as in the CP05 entry.
- **Next turn:** CP05 open items (unchanged).

### 2026-11-29 Claude — CP05 review fixes (items 1–9) and owner decisions D1–D3
- **Owner decisions implemented:** D1 batched event self-CPI approved as an `emit_cpi!` exception on conditions (a) Anchor event-CPI format and (b) every recorded event reaches a flushed batch in order (SD-18 rewritten); D2 `claim` = `CollateralVault.claim` (`Unauthorized` while closed); D3 `redeem_reserve` permissionless, escrow to the owner.
- **Did** (each test written first; red confirmed against `8bc8e85` in a separate worktree for the front-run and the claim error, and as compile failures against the old API for the others):
  1. SD-08 observation domain exactly as specified: `sha256("eros:" || "observation" || program_id || cluster_tag || version)`, message `sha256(domain || payload)`. `Global.cluster_tag` (new, set by `initialize_global`, nonzero), the engine stores the domain at market creation (`Market` 9,488 B); program and engine share `eros_risk::pricing::{observation_domain, observation_message}`; `Host::sha256` added. Tests: `a_signature_over_any_other_observation_or_market_is_refused` (CP04, program/cluster/version), `observation_signed_for_other_market_or_cluster_is_rejected` (cluster A vs B on two deployments; the "market PDA binds the cluster" claim removed).
  2. `withdraw_keeper` opens the keeper's vault account on demand. Test `a_keeper_with_no_deposit_liquidates_then_withdraws_its_fee`: calibrated 5x profile, leveraged long, price walk, liquidation by a keeper with no deposit, fee withdrawn and taken out as tokens, custody identities after each step. Setup lessons (engine-correct, the eros-risk feed hides them): captures seal in a later slot, a rollover invalidates quotes, `cancel_all` leaves stale orders, quotes can't be cancelled at the epoch end.
  3. `claim` → `custody_claim`, `claim_trader` keeps `BadState`. Tests: `claims_before_they_open_fail_with_the_evm_errors`, `both_claim_paths_pay_once_claims_are_open`.
  4. `RedeemReserve` with an unchecked owner (matched against the market's `ReserveVault` holder rows; there is no per-holder PDA, SD-23); notice still signed. Test `anyone_may_redeem_a_holders_reserve_and_it_goes_to_the_holder` (caller as owner → `Locked`, as EVM `consume`).
  5. `#[account(zero)]` does not require a signature (anchor-syn 1.2.2 `generate_constraint_zeroed` checks only the discriminator), so `create_market` records the creator and `init_market_accounts` requires it. Test `a_front_runner_cannot_bind_a_markets_precreated_accounts` (failed on `8bc8e85`: the front-run succeeded).
  6. `digest`: a hard `assert!` beyond 16 parts (no streaming sha256 on SBF).
  7. `by_name` falls back to a new `Unknown` code; the generator refuses unnamed RiskError/BookError/MathError variants (`solana/scripts/test_gen_engine_bindings.py`, in CI).
  8. D1 test `every_recorded_event_reaches_a_flushed_batch_in_order`: the 8-fill taker replayed natively from the on-chain bytes; 150+ events equal and in order across several batches; each batch checked for tag, discriminator and the `__event_authority` signer.
  9. `listing_bytes` builds the expected `ListingS` by hand (576 B).
  - Substitution table: account names from the IDL; new rows "caller's own account as owner" and "another signer as creator": 1,292 substitutions, all refused.
- **Found:** a liquidation that closes into the book costs 1,188,375 CU at one examination and exceeds 1.4M CU at two or more (SD-03, open, owner decision).
- **Commits:** none (not requested).
- **Tests (command → exit code):**
  - `anchor build -p eros_engine` → 0 (1,473,856 bytes; IDL changed, `solana/idl/eros_engine.json` regenerated)
  - `cargo-build-sbf` engine, eros-math, eros-book, eros-risk → 0 each; 0 frame-overflow lines
  - `EROS_CU_WRITE=1 cargo test -p eros-engine-tests --test cu` → 0 (snapshot rewritten; max 1,231,572 CU, every instruction under 1.4M)
  - `cargo test -p eros-engine-tests` → 0 (18); `cargo test -p eros-risk` → 0 (94, Solidity replay identical); `cargo test --workspace` → 0 (144)
  - `cargo fmt --all --check` → 0; `cargo clippy --workspace --all-targets -- -D warnings` → 0
  - `gen_engine_bindings.py --check` → 0; `python3 -m unittest solana/scripts/test_gen_engine_bindings.py` → 0 (4); `check_mapping.py` → 0 (MAPPING regenerated); `check_deltas.py` → 0
- **Standing suite:** R1/R2 not rerun (EVM tree untouched); R3/R4 skipped (unchanged); R12 skipped: no deployment exists and nothing the browser reads changed.
- **Real vs mock:** program, book, engine, SPL Token and the ed25519 precompile real (LiteSVM, Agave 4.1.2); registry and resolution authorities are test keypairs for the eros-oracle PDAs; cluster tags A/B are test inputs.
- **Spec deltas:** SD-03 (finding), SD-08, SD-18 (D1), SD-23 updated.
- **Next turn:** the SD-03 liquidation CU decision; then the remaining CP05 items (`grow_book`, `roll_pages`, `backstop_fund`, the CP05-named delta tests).

### 2026-11-30 Claude — CP05 (`grow_book`, SD-05)
- **Owner decisions:** SD-03 liquidation compute, option (c): lower the on-chain examination cap now, optimise the per-close cost in CP06 (owner, 2026-11-30; implemented in a later CP05 commit).
- **Did:**
  - `grow_book(additional)` (SD-05): permissionless; the payer pays the extra rent; at most 116 slots (10 KiB) per instruction and 16,384 in all; growth only appends zeroed slots and updates the recorded capacity, so every live order keeps its id and queue place. Emits `BookGrown`.
  - Test `grow_book_preserves_live_orders_and_ids` (written first): fill a 64-slot book, `BookFull`, bounds refused (0, over 10 KiB, another market's book), growth byte-identical except the capacity, new slots taken in order, cancelled slot reused with the next generation, a stale id cannot reach it, growth to 16,384 then `BadCapacity`.
  - The tour calls `grow_book`, so the substitution table covers it; shared test helpers (`support::leverage`, `Env::trading_market`, `Env::ix_grow_book`) replace copies in `keeper_fee.rs` and `cu.rs`.
- **Found (not yet changed, owner decision needed):** on a *leveraged* market (calibrated 5x profile) one fill costs ≈ 268k CU, so `place_order` fits 4 fills (1,244,439 CU) and fails at 5–8; the committed snapshot's 1,229,518 CU for 8 fills was measured on a 1x market. Each taker-cap halving costs ≈ 54k CU when IM binds (≈ 8k when the deficit cap binds), so the SD-03a cap is still 64 and must be set from these numbers.
- **Tests (command → exit code):** `anchor build -p eros_engine` → 0 (1,487,496 bytes; IDL regenerated); `cargo test -p eros-engine-tests` → 0 (19); `EROS_CU_WRITE=1 cargo test -p eros-engine-tests --test cu` → 0 (`grow_book` 8,809 CU added; every other entry within 0.31%); `cargo test -p eros-risk` → 0 (94); `cargo fmt --all --check` → 0; `cargo clippy --workspace --all-targets -- -D warnings` → 0; `gen_engine_bindings.py --check` → 0; `check_mapping.py` → 0; `check_deltas.py` → 0 (29 of 58 named tests exist).
- **Standing suite:** R1/R2/R3/R4 not rerun (EVM tree, reference and frontend untouched; forge build ran for R14). R12 skipped: nothing the browser reads changed.
- **Real vs mock:** program, book, engine, SPL Token real (LiteSVM, Agave 4.1.2).
- **Next:** owner decision on the leveraged `maxFills` finding; then the SD-03a halving cap, the SD-03 liquidation cap and the CU-bound tests.

### 2026-11-30 Claude — CP05 (compute bounds: SD-03a, SD-03b, SD-03c)
- **Owner decision:** fill limit option (c) (2026-11-30): lower `maxFills` to what fits now, optimise the per-fill cost in CP06.
- **Did:** program bounds from measurement: `DEFAULT_MAX_FILLS` 8 → 4 (SD-03b), `MAX_HALVINGS` 64 → 1 (SD-03a), `MAX_LIQ_EXAMINATIONS` = 1 checked in `liquidate` (`BadWorkBudget`, SD-03c). Tests (written to the measured shapes): `taker_with_max_fills_failing_makers_fits_cu_limit`, `oversized_taker_request_rejected_or_downsized_within_budget`, `liquidation_at_max_examinations_fits_cu_limit`; leveraged worst cases added to the CU snapshot; shared `leveraged_long` / `until_liquidatable` helpers. Existing tests adapted to the bounds: the tour's liquidation budget, the events test's max-work trade (4 fills, 81 events, several batches), `keeper_fee`'s long sized within one halving, bootstrap's `_initBook(4)` and halving cap.
- **Found:** a request beyond the halving cap is rejected with its last size's reason (`TakerCapacity` here), as EVM `_halve`; SD-03a's "`BelowMinSize`" wording corrected.
- **Tests (command → exit code):** `anchor build -p eros_engine` → 0 (IDL unchanged); `cargo test -p eros-engine-tests` → 0 (22); `EROS_CU_WRITE=1 … --test cu` → 0 (max 1,344,534 CU); fmt, clippy `-D warnings`, `check_deltas.py` → 0 (27 deltas, 37 of 62 named tests exist).
- **Standing suite:** R1–R4 not rerun (EVM tree, reference, frontend untouched); R12 skipped (nothing the browser reads changed).
- **Real vs mock:** program, book, engine, SPL Token real (LiteSVM, Agave 4.1.2).
- **Next:** sweep CU at 32 accounts, `backstop_fund`, `roll_pages`, the engine views, the remaining CP05 delta tests.

### 2026-11-30 Claude — CP05 (sweeps at the page bound)
- **Did:** `sweep_chunk_at_max_accounts_fits_cu_limit`: a 1x market resolving in a day, 34 traders with positions; one 32-account page of `roll_page`, `floor_sweep` (T − 12 h), `prepare_snapshot_chunk` and `prepare_payout_chunk` (after YES), each under the limit (max 840,240 CU, the floor sweep), and added to the CU snapshot. Helper `Env::roll_rest`. The EVM page of 32 is kept; the floor sweep's takeover branch is not measured here (noted in SD-03).
- **Tests (command → exit code):** `cargo test -p eros-engine-tests` → 0 (23); `EROS_CU_WRITE=1 … --test cu` → 0; `cargo clippy --workspace --all-targets -- -D warnings` → 0; `cargo fmt --all --check` → 0.
- **Standing suite:** R1–R4 not rerun (untouched); R12 skipped (nothing the browser reads changed).
- **Next:** `backstop_fund`, `roll_pages`, the engine views, the remaining CP05 delta tests.

### 2026-11-30 Claude — CP05 (`backstop_fund`, `roll_pages`)
- **Did:**
  - `backstop_fund(atoms)` (`BackstopPool.fund`): `Global.backstop_allocator` only (`Unauthorized`); SPL `transfer_checked` into the backstop token account (`["backstop","token"]`, owned by the `["backstop"]` PDA, created on first use); per-market `BackstopLedger` (`["backstop", market]`) earmark; event `BackstopFunded`. Not recognized collateral. (`draw` stays internal and unused, as in the EVM engine.)
  - `roll_pages(expected_epoch, expected_work, expected_cursor, max_pages)` (`RolloverBatcher.rollover`): the EVM guards and progress checks; program errors `InvalidBounds`, `StaleSnapshot`, `InvalidProgress` (bindings generator); event `RolloverAdvanced`; returns (pages, completed). `max_pages` ≤ 2 from measurement (SD-03d, needs owner approval).
  - Tests (written first): `backstop_fund_earmarks_atoms_per_market_outside_custody`, `roll_pages_batches_a_rollover_under_stale_snapshot_guards`, `roll_pages_leaves_the_same_market_state_as_single_steps` (64 participants; trader rows and accounting state identical to single steps). Both instructions are in the tour (substitution table, CU snapshot).
- **Tests (command → exit code):** `anchor build -p eros_engine` → 0 (IDL regenerated); `cargo test -p eros-engine-tests` → 0 (26); `EROS_CU_WRITE=1 … --test cu` → 0; clippy `-D warnings` → 0; fmt → 0; `gen_engine_bindings.py --check` → 0; `gen_mapping.py` + `check_mapping.py` → 0; `check_deltas.py` → 0.
- **Standing suite:** R1–R4 not rerun (untouched); R12 skipped (nothing the browser reads changed).
- **Next:** the engine `view_*` instructions; the remaining CP05 delta tests.

### 2026-11-30 Claude — CP05 (engine views)
- **Did:** the 28 computed views MAPPING.md assigns to `eros-engine` (`view_account_risk` … `view_max_redeem`, `view_book_depth` with the book), in `instructions/view.rs`. Each runs the engine's own view over the market's accounts and returns a typed Borsh result through Anchor's return data (the IDL records each return type for CP09's clients); nothing is written, no event is emitted. The engine result types are mirrored by `gen_engine_bindings.py` (`OrderSums` … `RiskContext`, wide integers as 32-byte little-endian, enums as u8; `--check` keeps them current); the few field-read results (`HaltView`, `ProfileVersion`, `FloorProgress`, …) are small program types. Plain stored fields stay account reads (MAPPING).
- **Test (written first):** `views_answer_through_simulation_across_the_lifecycle`: a 1x market from trading through T − 12 h, T − 1 h, halt, YES and claims; at each stage every computed view equals the same engine call run natively on the same account bytes; the stages (TRADING, BACKING_FLOOR, REDUCE_ONLY, CLAIMS_READY), claims status, halt OI (1,000 lots) and the YES claimable atoms (hand arithmetic) are as the spec says. All views are in the tour, so the substitution table covers them.
- **Tests (command → exit code):** `anchor build -p eros_engine` → 0 (1,734,944 bytes; IDL regenerated); `cargo test -p eros-engine-tests` → 0 (27); `EROS_CU_WRITE=1 … --test cu` → 0 (31 views, max 570,014 CU); clippy `-D warnings` → 0; fmt → 0; `gen_engine_bindings.py --check` → 0; `check_mapping.py` → 0; `check_deltas.py` → 0.
- **Standing suite:** R1–R4 not rerun (untouched); R12 skipped (nothing the browser reads changed).
- **Next:** the remaining CP05 delta tests (SD-01, SD-04, SD-06, SD-09, SD-13, SD-14, SD-17, SD-19), then the CP05 exit run.

### 2026-11-30 Claude — CP05 (last delta tests, exit run) → CP05 done
- **Did:** the remaining CP05-named delta tests, in `deltas.rs`: `second_book_sample_in_same_slot_is_rejected` (SD-01), `create_market_rejects_listing_hash_mismatch` (SD-04), `first_allocate_registers_trader_and_grows_table` (SD-06), `allocate_updates_vault_and_market_ledgers_atomically` (SD-09), `deposit_requires_owner_signature_not_allowance` (SD-13), `max_size_batch_fits_one_transaction` (SD-14), `token_2022_collateral_mint_is_rejected` (SD-17), `pricing_profile_is_fixed_at_initialisation` (SD-19). Every delta test owned by CP05 now exists and passes (`check_deltas`: 48 of 64 exist; the 16 pending belong to CP06–CP11).
- **Found:** the book's batch bound is `min(maxFills, 32)` as on EVM, so a batch now holds 4 actions (SD-14 updated); a batch of crossing orders at that bound can exceed the compute limit on a leveraged market (open for CP06 with the SD-03b optimisation).
- **CP05 exit criteria:**
  - `anchor build -p eros_engine` → 0; program 1,734,944 bytes; IDL equals the committed one.
  - `cargo test -p eros-engine-tests` → 0 (35 tests: bootstrap, money and vault journeys, lifecycle YES/NO/INVALID, substitution table, worst-case CU, views, the delta tests).
  - `solana/snapshots/engine-cu.json`: every instruction under 1.4M CU (max 1,334,025, the leveraged 4-fill taker with one halving).
- **Standing suite (logs in the agent scratchpad, not committed):**
  - R1 `forge build --sizes` → 0; `FOUNDRY_PROFILE=ci … forge test` → 0 (931 passed, 3 skipped: the engine sessions).
  - R2 `forge build && forge test` → 0 (355).
  - R3 → `a` 0, `b` 0, `integration` 0, `audit` 1: **pre-existing environment** (`test_spec_vectors` needs `numpy`, recorded since CP00).
  - R4 `npm ci` → 0, `npm run typecheck` → 0, `npm test` → 1 (148 of 155): **environment**: the 7 failing tests read the live Monad testnet RPC ("Block requested not found … historical state", "Read block is stale"); `frontend/` is identical to `main`.
  - R5 `cargo-build-sbf` (bench) → 0; `cargo test --workspace` → 0 (161; run with `CARGO_PROFILE_DEV_DEBUG=0` because the disk was full: an earlier run's linker died with a bus error at 188 MB free).
  - R6 `export_math_vectors.py --check` → 0; `cargo test -p eros-math` → 0 (23). R6c skipped: `wasm-bindgen-cli` not installed here and `eros-math` unchanged since CP02.
  - R7 → 0 (above). R14: `check_mapping.py` → 0, `test_check_mapping` → 0, `test_gen_engine_bindings` → 0, `check_deltas.py` → 0, `gen_engine_bindings.py --check` → 0; `cargo fmt --check` → 0; `cargo clippy --workspace --all-targets -D warnings` → 0.
  - R12 skipped: nothing the browser reads changed (CLAUDE.md turn protocol).
- **Real vs mock:** program, book, engine, SPL Token and the ed25519 precompile real (LiteSVM 0.15.2, Agave 4.1.2); registry and resolution authorities are test keypairs standing in for the eros-oracle PDAs (CP07).
- **Open for the owner:** SD-04 production upgrade policy (CP14/CP15); push `port/solana` so CI runs.
- **Next:** CP06 (engine tests & parity), with the per-fill / per-close optimisation the owner put there; CP07 can run in parallel.

### 2026-11-30 Claude — CP06 (scenario format, drivers, parity, the nine scenarios)
- **Did (CP06 tasks 1–2, scenario library):**
  - Scenario format: `solana/tests/scenarios/*.json` (steps in the CP04 harness vocabulary, times as offsets from the harness T0 with explicit block/slot numbers, actors: traders 1.., reserve LP 100, keeper 200; `expect` checkpoints by hand). Written by `solana/scripts/scenarios.py` (`--check` keeps them current).
  - EVM driver: `solana/scripts/parity.py` generates the test-only `contracts/test/port/ParitySample.t.sol` on the unchanged `BookRiskEngine` (CP04 harness base, plus a `withdraw` step) and decodes its output. Solana driver: `tests/engine-tests/tests/parity.rs` runs the same steps on the program in LiteSVM at the EVM clock (same T0, same slots) and checks the checkpoints. Both print `R|<step>|ok|<ret>` / `R|<step>|revert|<Error>` and the `S|` final state (accounts, market, vault).
  - `bash solana/scripts/parity.sh` (R8): both drivers, a diff of every line; no field is normalised away (order and trader ids, slots and error names are equal by construction).
  - The nine scenarios, each identical on both chains, with their hand checkpoints met: `direct_5x_entry` (the risk_spec fixture: taker +1,000,000 lots and −480 USDC, maker −1,000,000 and 1,000 USDC), `index_rise_close_profit` (withdraws 1,000.05 USDC), `maker_remainder_and_cancel_all`, `wind_down_schedule` (T−12.5 h / T−12 h / T−1 h rules, floor reconciled, halt), `liquidation_cascade_thin_book` (not eligible ×4, thin-book closes while equity > 0, takeover only at equity ≤ 0), `halt_payout_chunks_claim_once`, `invalid_outcome_settlement` (0.5 fallback), `fast_startup` (activation at exactly +60 s), `fee_escrow_and_keeper_fees` (keeper 250 atoms, treasury 0).
- **Findings:**
  1. Leverage needs time to T: with one day left, the deadline-aware margin (σ ∝ √(h/(T−t))) admits no 5x on either chain; the leveraged scenarios use 10 days (the spec fixture 29). Spec behaviour, not a port difference.
  2. Parity shows the SD-03a halving cap (Solana 1, EVM 64): a request needing more than one halving down-sizes on EVM and is rejected on Solana. Scenarios keep requests within one halving (SD-03a updated).
  3. A repeated claim reverts `BadUnits` on both chains (`CollateralVault.claim` with nothing left): "no effect", as the spec allows.
  4. `cancel_all` leaves stale quotes in the book until pruned, which blinds the depth sampler and so the mark; market-maker quotes are cancelled by id (as the CP05 leverage tests do).
  5. Not covered by the scenarios: a successful liquidation pair-match (it needs two opposite accounts eligible at one mark); `liquidation_cascade_thin_book` exercises the skipped pair, and CP04's G5 port covers a pair reduction.
- **Tests (command → exit code):** `bash solana/scripts/parity.sh` → 0 (9/9 identical; the Solana driver's checkpoints pass); `cargo fmt --all --check` → 0; `cargo clippy -p eros-engine-tests --all-targets -D warnings` → 0; `scenarios.py --check` → 0.
- **Real vs mock:** EVM side is the unchanged `BookRiskEngine` with the real `CollateralVault`, MockUSDC and MockResolutionAuthority (as CP04); Solana side the real program, SPL Token and ed25519 precompile in LiteSVM.
- **Next:** CP06 tasks 4–5 (`cu-check.sh`, program-level invariant fuzzing) and CI wiring of R7/R8.

### 2026-11-30 Claude — CP06 (cu-check, invariant fuzzing, CI) → CP06 done
- **Did:**
  - `solana/scripts/cu-check.sh` (task 4): re-measures every instruction and fails above the snapshot + 5%, over 1.4M CU, or on a missing/stale entry (replaces `FORGE_SNAPSHOT_CHECK=true forge test --mc BookGasTest`). Checked to fail: a snapshot entry lowered by 10% → exit 101 naming it.
  - `tests/engine-tests/tests/fuzz.rs` (task 5): random multi-actor sequences as real transactions on a leveraged market (place of every kind, cancel by id, cancel-all, release, deposit+allocate, withdraw, liquidation with and without a partner, time steps with index walk, book capture and requotes); after every transaction, successful or refused: atom conservation across every wallet and the vault, vault tokens = recognized = free + market atoms, both coverage slacks ≥ 0, net position 0, and book consistency (bitmap ⇔ level, level size = sum of its orders, prev/next/tail links, free list disjoint from queued orders). Seeds `0x45524f530601/02/03`, 150 steps each: 102/116/124 transactions succeeded, 21/15/14 refused, every invariant held.
  - CI (`solana-port.yml`, on-chain job): R7 `cu-check.sh` and R8 `parity.sh` after the program tests (forge 1.8.3 and the submodules added to that job).
- **Integration suites → program-level tests (task 3):** `IndexRiseCloseProfit` → `index_rise_close_profit`; `MakerRemainder` → `maker_remainder_and_cancel_all`; `FastStartup` → `fast_startup`; `EndToEnd` / `CombinedSmoke` → `halt_payout_chunks_claim_once`, `invalid_outcome_settlement`, `lifecycle_journey.rs`, `money_journey.rs`; `RealBookIntegration` (leveraged composition) → `direct_5x_entry`, `liquidation_cascade_thin_book`, `fee_escrow_and_keeper_fees`, `keeper_fee.rs`; `ReleaseDefaults` → the release paths in `vault_journey.rs` / `money_journey.rs` and the release preview in `views.rs`; `TestnetRiskSmoke` / `ExerciseTestnetRiskBook` (operational flows) → the tour. Invariant suites → `fuzz.rs`.
- **CP06 exit criteria:** `bash solana/scripts/parity.sh` → 0 (9/9 identical); `cargo test -p eros-engine-tests` → 0 (in R5, fuzz seeds above); `bash solana/scripts/cu-check.sh` → 0.
- **Standing suite:** R1 `forge build --sizes` → 0, `FOUNDRY_PROFILE=ci … forge test` → 0 (931 passed, 12 skipped: the engine sessions and the parity harness, which run only under their env flags); R2 → 0 (355); R5 `cargo test --workspace` → 0 (163); R7 → 0; R8 → 0; `cargo fmt --check` → 0; `cargo clippy --workspace --all-targets -D warnings` → 0. R3, R4, R6 not rerun: `reference/`, `frontend/` and `eros-math` unchanged since the CP05 exit run (R3 numpy and R4 live-RPC environment failures as recorded there). R12 skipped (nothing the browser reads changed).
- **Deferred by the owner (2026-11-30, "optimization later"):** the per-fill and per-close CU optimisation planned for CP06 (to raise SD-03a/b/c bounds back); open, not started.
- **Next:** CP07 (oracle programs), CP08 needs CP05 + CP07.

### 2026-11-30 Claude — CP07 piece 1a (registry rules)
- **Plan (owner: "go", 2026-11-30):** the oracle's rules in a pure `no_std` crate `solana/crates/eros-oracle-core` (as `eros-risk` for the engine); the `eros-oracle` and `eros-venue` programs are account plumbing around it. Pieces in CP07 task order: 1 registry, 2 resolution state machine, 3 ed25519 signatures, 4 CRE receiver, 5 bond treasury, 6 `eros-venue`, 7 keeper router + faucet + workflow tests + exit.
- **Did (piece 1a):** `HostLib`, `FeedSpecLib` (validation, `specHash`, `isZero`), `ClaimRenderer` (template rules, worst-case length), `VoidBound`, `BondMath`, and the `MarketRegistry` rules (`_globalsCode` 1-17, `createMarket` rules 2-6 `BadTimes`/`BadFeed`/`BadAllowList`/`BadAIConfig`/`BadUMAConfig`, `rulesHash`, `gateHash`, `sourceHash`), ported line for line with the EVM codes. Time and keccak are arguments (the syscall on-chain).
- **Tests (expected values from the committed oracle vectors and hand rules, never this crate):** `every_feedspec_case_returns_its_listing_code` (72 cases), `spec_hashes_equal_the_viem_abi_encoding` (5 viem hashes: the ABI encoder is byte-exact), `claim_templates_and_worst_case_lengths_follow_the_token_rules` (27 templates; worst case = EVM + 2, SD-26), `void_bounds_and_bonds_match_appendix_c7`, `hosts_and_url_substitution_follow_hostlib`, `globals_bounds_return_the_first_failing_rule` (the testnet deployment's globals valid; 19 one-rule breaks), `a_valid_listing_passes_and_each_broken_rule_returns_its_code` (24 one-rule breaks; the void bound 6,300 s by hand).
- **Commands → exit:** `cargo test -p eros-oracle-core` → 0 (7); `cargo clippy -p eros-oracle-core --all-targets -D warnings` → 0; `cargo fmt --all --check` → 0; `cargo-build-sbf` of the crate → 0.
- **Spec deltas:** SD-25 (listing hashes keep keccak256 of the ABI encoding), SD-26 (claim tokens on Solana, worst case +2 bytes); both proposed, no approval needed.
- **Standing suite:** R1–R4, R12 not rerun (EVM tree, reference and frontend untouched); R5 covered by the crate's tests (new crate only).
- **Next:** piece 1b, the registry accounts and instructions (`set_globals`, `set_provider`, `set_auth_ref`, `set_category`, `set_lister`, `set_factory`, `stage_listing_chunk`), `create_market` wired once the trust set (piece 2), treasury (piece 5) and venue (piece 6) exist.

### 2026-11-30 Claude — CP07 piece 1b (registry accounts and governance)
- **Did:** `eros-oracle` program: `OracleConfig` (`["oracle"]`: governance, guardian, usdc, lister, factory, CRE chain selector, globals version), append-only `GlobalsAccount` (`["globals", version]`), `Provider` (`["provider", keccak256(host)]`, the program checks the host binding), `AuthRef`, `Category`, `MarketText` (SD-15). Instructions: `initialize_oracle` (upgrade authority only), `set_globals` (`BadGlobals` with the EVM code in the log; mainnet column never applies), `set_provider`, `set_auth_ref`, `set_category` (`validatedAt = now` / 0), `set_lister`, `set_factory`, `begin_listing_text` + `stage_listing_chunk` (lister only; the PDA grows by at most 10 KiB a call up to 64 KiB; text bound to the lister that opened it). Events through `emit_cpi!` (`GlobalsSet` carries `keccak256(abi.encode(g))`). `create_market` waits for the trust set (piece 2), treasury (5) and venue (6).
- **Test (written first, `solana/tests/oracle-tests`):** `governance_globals_providers_categories_and_staged_listing_text`: initialise once and only by the upgrade authority; globals v1 (the testnet deployment's), a rule-6 break refused as `BadGlobals(6)` with nothing written, v2 appended with v1 intact; provider hash binding; category validation clock; 15,000 bytes staged in 900-byte chunks past 10 KiB, byte for byte; bounds and foreign signers refused; a new lister takes over at once.
- **Found:** Anchor's `init_if_needed` refuses an existing account whose size changed, so opening the text and staging into it are two instructions.
- **Commands → exit:** `anchor build -p eros_oracle` → 0 (IDL committed to `solana/idl/eros_oracle.json`); `cargo test -p eros-oracle-tests` → 0; `cargo test -p eros-oracle-core` → 0; clippy `-D warnings` and fmt → 0. CI: R9 runs the oracle tests in the on-chain job; the host job excludes them (they need the SBF build).
- **Standing suite:** R1–R4, R12 not rerun (EVM tree, reference and frontend untouched).
- **Next:** piece 2, the resolution state machine (trust sets first, which `create_market` needs).

### 2026-11-30 Claude — CP05–CP07 audit fixes (branch `port/solana-cp05-cp07`)
- **Did (the audit's fix list):**
  - Fix 6: `close_listing_text` lets the current lister or governance close an unconsumed `MarketText`. The rent goes back to the lister who opened it, and a consumed text is never closed (`TextConsumed`), so a lister change no longer strands a `market_id`.
  - Fix 5: parity gains known-divergence scenarios (`parity.py` `diverge`/`evm_expect`):
    - `known_divergence_taker_bounds`: a 5-maker sweep (SD-03b) and a 7,000,000-lot request that needs two halvings (SD-03a).
    - `known_divergence_liquidation_examinations`: two examinations (SD-03c).
    - Both chains' lines are written down by hand. On Solana the refused step leaves no trace: its lines equal an EVM run with that step as a no-op. The full EVM run must differ from that no-op run.
  - Fix 3: CI runs on this branch; the SBF build step runs under `bash -eo pipefail`.
  - Fix 4: `evm-deep.yml` runs on an `evm-deep-*` tag push (the same text as on `port/solana`).
  - Fix 7: SD-26 is marked as needing approval, and SD-03a's value 1 as awaiting the owner.
  - Fix 8 (in part): the MAPPING SD-11 wording. The CP04 test gaps and STATUS SHA/CI fixes landed on `port/solana` (0a2a8b0) and arrive with the owner's merge.
- **Tests (written first):**
  - `a_replaced_listers_unconsumed_text_is_closed_and_restaged`. It is green, and it fails when the rent-receiver check is removed.
  - Each `check_divergence` rule fails when its expectation is broken (wrong line, chains converging, no EVM effect).
- **Commands → exit:** `anchor build` → 0 (oracle IDL committed); `cargo test -p eros-oracle-tests` → 0 (2); `bash solana/scripts/parity.sh` → 0 (11/11: 9 identical, 2 diverging as written); `cargo test --workspace --no-fail-fast` → 0 (172); `cu-check.sh` → 0; fmt and clippy `-D warnings` → 0; `check_deltas`, `check_mapping`, `gen_engine_bindings --check`, `scenarios.py --check` → 0; `FOUNDRY_PROFILE=ci forge test` in `contracts/` → 0 (931 passed, 16 skipped).
- **Real vs mock:** everything on LiteSVM and the unchanged Solidity engine; no live network. R12 skipped (nothing the browser reads changed).
- **Open (owner):** the merge of the two CP05 histories; `MAX_HALVINGS = 1`; SD-26.
- **Next:** the per-fill CU optimisation (owner, 2026-11-30), then CP07 pieces 2–7.

### 2026-11-30 Claude — CP06 CU optimisation (per-fill and per-close cost; owner: do it now)
- **Step 0 (profile):**
  - `eros_math::prof!` probes log CU per scope in `cu-profile` builds only, and compile to nothing otherwise. The syscalls are in the profile-only crate `eros-prof`, outside the workspace's `unsafe` ban, and no deployed build links it.
  - `solana/scripts/cu_profile.py <test> "<tx>"` prints a table per tag.
  - On the worst leveraged taker (4 fills + 1 halving, 1,334,025 CU): `_pricingContext` was recomputed 31 times (≈ 495k, 37%), then `side_margin` (≈ 184k), coverage deficits (80 calls, 3.1k each) and coverage slacks. Event pushes and the 2 event CPIs come to ≈ 22k.
- **Did:**
  - (1) A per-instruction `_pricingContext` memo: 1,334,025 → 887,967 (−446k).
  - (2) Native 64/128-bit fast paths in `eros_math::num`:
    - div/rem/`mul_div`/`sqrt`: → 860,755.
    - 128-bit products and 64-bit-limb long division: → 556,382.
  - Both are bit-identical (SD-03 note in SPEC_DELTAS). The snapshot was rewritten with `EROS_CU_WRITE=1`.
- **After:**

  | Case | CU |
  |---|---|
  | Liquidation | 656,873 |
  | `roll_page` 32 accounts | 281,222 |
  | `floor_sweep` 32 | 357,488 |
  | Snapshot chunk 32 | ≈ 282k |

- **Bound probes (`probe_bounds`, an `--ignored` test against a `bounds-probe` build with the EVM bounds):**
  - Leveraged taker, 8 fills: 933,297 with no halving, 1,083,332 with 4 halvings and 1,229,336 with 8. That is about 104k per fill and 37k per halving.
  - Liquidation: 657,340 / 917,173 / 1,176,912 / 1,438,760 at 1 / 2 / 3 / 4 examinations.
  - `roll_pages`: 838,866 / 1,112,742 / 1,400,897 at 3 / 4 / 5 pages.
  - Batch of k crossing places, each running its own halving search: 878,691 (k = 4), 1,346,186 (6), 1,854,050 (8), and 1,477,249 at k = 4 with 4 halvings each. Batch work multiplies per place.
- **Tests:**
  - New proptest `eros-math/tests/fast_paths.rs` (4,096 cases per property, fixed seed): every width mix against the 256/512-bit operations, plus the boundaries. It fails when a limb is swapped.
  - The memo's debug assertion fires when the memo is deliberately corrupted.
- **Commands → exit:** `cargo test --workspace --no-fail-fast` → 0 (177 passed, the probe ignored); `cargo test -p eros-risk` → 0 (94, differential replay included); `bash solana/scripts/cu-check.sh` → 0; `bash solana/scripts/parity.sh` → 0 (11/11); `cargo test -p eros-engine-tests` → 0 (fuzz seeds 0x45524f530601/02/03 included); fmt and clippy `-D warnings` → 0; `check_deltas`, `check_mapping`, `gen_engine_bindings --check` → 0. R1–R4 and R12 not rerun: the EVM tree, reference and frontend are unchanged.
- **Real vs mock:** LiteSVM on the pinned runtime; no live network.
- **Bounds (owner, 2026-11-30):** `DEFAULT_MAX_FILLS` 8, `MAX_HALVINGS` 8 per instruction, shared by a batch's places (`Engine::halvings_used`), `MAX_LIQ_EXAMINATIONS` 3, `MAX_ROLL_PAGES` 4, and new batch bounds (`MAX_BATCH_PLACES` 3, `MAX_BATCH_FILLS` 6; SD-03e, option A, after the measured 4-place batch reached 1,486,415 CU). Worst cases now in `engine-cu.json`:

  | Case | CU | Headroom |
  |---|---|---|
  | 8 fills + 8 halvings | 1,228,221 | 12% |
  | 3 liquidation examinations | 1,176,049 | 16% |
  | 4 rollover pages × 32 | 1,125,273 | 20% |
  | Batch, 3 places × 2 fills + 8 halvings | 1,194,416 | 15% |

- **Tests for the bounds:**
  - `batch_places_share_the_halving_budget`.
  - `max_size_batch_fits_one_transaction` (5 cancels + 3 places; a 4th place, a 7th step and a 9th action are refused).
  - The oversized-taker test: 2^30 − 1 lots are downsized by exactly 8 halvings; 2^31 − 1 are rejected.
  - The bootstrap test expects `MaxFillsSet { 8 }`.
  - The known-divergence scenarios are rebuilt for the new bounds:
    - 896,000,000 lots need 9 halvings; the 5-maker sweep is now identical.
    - 4 examinations, where EVM closes 2,000 lots.
- **Next:** the remaining hot spots (`side_margin`, coverage slacks) if more headroom is wanted; then CP07.

Add newest entries at the bottom. Copy this template:

```
### <YYYY-MM-DD> <who> — <checkpoint(s)>
- Did: <what changed>
- Commits: <sha …>
- Tests (command → exit code):
  - `<command>` → 0
- Standing suite (TESTING.md): EVM <pass/fail> · reference <pass/fail> · Rust <pass/fail> · browser <pass/fail/unverified + artifact path>
- Real vs mock: <component: real|mock>
- Spec deltas added/changed: <IDs or none>
- Open questions / blocked on: <…>
- Next turn: <…>
```
