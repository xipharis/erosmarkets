# Solana port: status

Active branch: `port/solana` (owner-directed merge of `port/solana-cp05-cp07`). The rules are in [`README.md`](README.md), and the suite to run every turn is in [`TESTING.md`](TESTING.md).

## Checkpoints

Status values: `not_started` · `in_progress` · `blocked` (say on what) · `unverified` (the work exists but a check couldn't run) · `done` (every exit criterion and the standing suite passed, with evidence in the turn log)

| ID | Title | Depends on | Status | Commit | Notes |
|---|---|---|---|---|---|
| CP00 | Ground rules & toolchain | — | done | `af19ab5`, `9c5c63c` | Every exit criterion passed locally. CI green on `port/solana` since run 46199282913 (`c692461`); the CP00 commits themselves never had a run. R12 console clean on Journey A (2026-11-30, audit fixes). Pre-existing R3 environment failures recorded. |
| CP01 | Inventory & EVM→Solana mapping | CP00 | done | `add6b6d` | 1,145 EVM items mapped; spec deltas and capacity records updated through CP07. SD-04 awaits owner approval; SD-05 and SD-11 are approved. |
| CP02 | Math kernel crate | CP01 | done | `c692461` | Kernel bit-exact vs Python reference and Solidity; SBF build; CU measured; WASM preview package passes the same vectors |
| CP03 | Order book crate | CP02 | done | `150baf0` | Rust book replays a 900-action Solidity session identically (1,607 lines); invariants and workflows pass; SBF build clean |
| CP04 | Risk & clearing crate | CP03 | done | `a1260e4`; review fixes in `8bc8e85` | `eros-risk`: 96 tests incl. a line-for-line replay of three Solidity `BookRiskEngine` sessions, gates G0–G7, the coverage property test and the leveraged lifecycle replayed on the Python reference (audit fixes, 2026-11-30) |
| CP05 | Engine program | CP04 | done | see turn log (2026-11-30 exit run) | `eros-engine`: 78 instructions (incl. 31 views); LiteSVM workflow tests incl. the IDL-generated account-substitution table, the CU snapshot with leveraged worst cases, and every CP05-named delta test. Bounds: CP05 lowered them by measurement; CP06's CU optimisation raised them (owner, 2026-11-30): maxFills 8, 8 halvings per instruction, 3 liquidation examinations, 4 rollover pages, batch ≤ 3 places / 6 fills (SD-03a–e). The earlier R4 live-RPC failures were resolved in the CP07 exit run (155/155). |
| CP06 | Engine tests & parity | CP05 | done | see turn log | 10 scenarios identical on EVM and Solana, including the raised work bounds, plus 2 known-divergence scenarios that diverge exactly as written (SD-03a/b/c; CP05–CP07 audit fix 5) (`parity.sh`), `cu-check.sh`, program-level invariant fuzzing (3 seeds), CI R7/R8. CU optimisation completed and raised bounds approved by the owner (2026-11-30) |
| CP07 | Oracle programs | CP02 | done | `e82124f`; audit fixes `b3238b1` atop `4bcd6fe` | B1–B9 and N2–N4 handled; 28 oracle/venue/keeper journeys and the faucet pass, all 51 instructions measured (largest transaction 114,615 CU). N2 create → abandon → create passes through the oracle. Affected exit checks, parity 12/12 and pricing-memo workflows pass locally. N1's CI profile fix passed hosted R8 and the memo step in run 46514503745 on `aae5b0e`. SD-31 requires timelock-controller verification at CP14. |
| CP08 | Native market on a Solana DEX | CP05, CP07 | unverified | `7c7c7d6`; audit follow-up in this commit | Deep-audit fixes and required automated suites pass, including all four private-validator lifecycles and actual service writes using the owner-approved official OpenBook source build. The prior R12 live-data check remains unverified because of public Monad RPC HTTP 429; this audit does not change browser inputs. S5 remains deferred to CP12. |
| CP09 | IDLs, SDKs, manifest | CP05, CP07 | done | `046f0c5`; audit fixes `f4d47f5` | All five deliverables and automated exit checks pass, including both real adapters, manifest/signing workflows and native-validator; rechecked on Linux at `4cbae7d` (2026-12-02). R12 Journey A's live-data failure is recorded as **pre-existing** with its cause, the public Monad testnet (10143) history/reserve source (owner decision, 2026-12-02); it predates CP09 (CP08) and no CP09 code is involved. See [validation receipt](CP09-validation.md). |
| CP10 | Off-chain services | CP09 | unverified | `6ba7f19` | Audit fixes and owner-approved focused local validation pass. Full SD-38/39/41 approval and commit/push authorization are recorded. Run 46750445602 at `f4d47f5` was red (market-ops/native; CRE skipped); a new hosted green run is pending. Local CRE and basic authenticated devnet reads pass; production DON, archival/history coverage, live Privy and R12 remain unverified. See CP10-validation.md. |
| CP11 | Indexer | CP09 | in_progress | | Own indexer (`solana/indexer`) on CP10's `ProgramEventScanner`, SQLite locally / Postgres hosted, serving the unchanged schema's Hasura query surface. Envio check recorded in the turn log. |
| CP12 | Frontend | CP09 | not_started | | |
| CP13 | Local end-to-end | CP10, CP11, CP12 | not_started | | |
| CP14 | Devnet deployment | CP13 | not_started | | |
| CP15 | Cutover, security, EVM retirement | CP14 | not_started | | |

## Open human inputs

| Needed for | Item | Status |
|---|---|---|
| CP00 | Install Agave 4.1.2 and Anchor 1.2.2 (AVM) on the dev machine; commands in `solana/TOOLCHAIN.md` | done (2026-11-29, by owner) |
| CP00 (R1) | Install Foundry 1.8.3 locally (`foundryup -i 1.8.3`) | done (2026-11-29, by owner) |
| CP00 | Push `port/solana` so the CI workflow runs (CP00's "CI green" criterion) | done: pushed; `solana-port` green from run 46199282913 |
| CP01 → CP07 | **SD-11**: approve or reject the `eros-venue` trust model (Eros arbiter multisig decides disputed assertions instead of UMA's token-holder vote) | done: option (A) only, for now (owner, 2026-11-29) |
| CP01 → CP03/CP05 | **SD-05**: approve the maximum live orders per market (proposed 16,384; `CAPACITY.md` §1) | done: approved 16,384 (owner, 2026-11-29) |
| CP05 | **SD-03d**: `roll_pages` takes at most 4 pages per call (EVM helper: 32) — measured | done: approved, raised from 2 to 4 after CU optimisation (owner, 2026-11-30) |
| Deep audit (M6) | **SD-03d**: 4 leveraged pages exceed 1.4M CU and the CU-budget early stop is unavailable (syscall feature inactive on mainnet) | done: one page per call (owner, 2026-12-01) |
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
| CP07 (SD-26) | Approve the claim-length bound being 2 bytes tighter on Solana (a numeric bound narrowed) | done: approved by owner, 2026-11-30 |
| CP07 (SD-28) | Destination of half the losing assertion bond | done: burn the SPL tokens, approved by owner, 2026-11-30 |
| CP07 (SD-30) | Threshold bound from the 1,232-byte transaction limit | done: owner directed the measured maximum, 6 signatures; rejected at trust-set creation above 6. Committee membership remains 16 (SD-27). |
| CP07 audit (SD-31) | Treasury timelock policy | done: owner chose a timelock-controlled multisig execution authority; CP14 must verify its controller, threshold, delay and refusal of early execution. |
| CP07 audit (SD-10) | CRE payload omits the oracle id | done: owner approved binding through the forwarder's signed account hash and receiver-specific authority PDA. |
| CP07 audit (SD-29) | Testnet faucet “rate-limited” interpretation | done: owner approved the EVM per-call cap without a cooldown or time-window quota. |
| CP07 audit (SD-30) | Signature/URI packet requirements | done: owner retained the limits; clients require a per-market ALT above two signatures and a URI of at most 69 bytes at six. Full budgets are in CAPACITY. |
| CP05–CP07 | Reconcile `port/solana` with `port/solana-cp05-cp07` | done: owner-authorized merge `aae5b0e`; CP08 preflight confirmed clean and current with origin. |
| CP02 | Where to build the preview-math package (CP02 task 5) | done: now, in CP02 (owner, 2026-11-29) |
| CP00 (R3) | Optional: `numpy` in the local Python for `reference/tests/audit` (CI installs it) | CP07 passes using a temporary venv with pinned numpy 2.5.2; the system Python is unchanged. |
| CP08 deep audit (M1 / SD-12) | Keep the old devnet executable and block FOK arbitrage, or use an exact pinned official-source build for local integration | done: owner approved the exact pinned official-source build for local integration, preserving FillOrKill; no public deployment. |
| CP09 (R12) | Working Monad testnet (chain ID 10143) log/history source and reserve reads for the retained EVM browser | done (as a recorded pre-existing failure): the owner accepted R12's live-data failure as pre-existing with its cause, the public Monad testnet history/reserve source (2026-12-02). A working source would let R12 pass for real; Envio's HyperRPC `10143.rpc.hypersync.xyz` is an untested candidate for history. |
| CP12, CP13 | A browser wallet or Privy test login that the agent's browser profile can use on localnet and devnet | open |
| CP07, CP10, CP14 | Chainlink CRE account and the Solana-write workflow owner key | CP07 done: owner refreshed login and the real local broadcast passed. Production workflow credentials and DON delivery remain CP10/CP14. |
| CP10, CP14 | RPC provider key with devnet access | supplied (2026-12-02): ignored local `SOLANA_NATIVE_RPC` setup; read-only health/genesis checks pass. Archival/history coverage, deployed Eros programs and live writers remain unverified. |
| CP10 | Approve SD-38, SD-39 and SD-41 as complete deltas | done: owner explicitly approved all three complete deltas on 2026-12-02. |
| CP10 / CP09 D7 | Full hosted CI and per-job timings/disk records from two runs | open: commit/push authorized on 2026-12-02; publication and hosted evidence are coordinated by the orchestrator. |
| CP14 | Select the Solana image for the Render worker | deferred by owner to CP14; worker remains local-only under `assertLocalSolanaWrites`. |
| CP10 (SD-40) | Narrow Compute Budget instructions in both Privy policies | done: owner approved `SetComputeUnitLimit` ≤ 1,400,000 and `SetComputeUnitPrice` ≤ each role's explicit budget (2026-12-01). Live Privy enforcement remains unverified. |
| CP14 | Devnet deployer, upgrade-authority and multisig keys; devnet SOL | open |
| CP10, CP12, CP14 | Privy app with Solana enabled; Solana delegated-signing policies | open |
| CP08 (SD-12/32) | OpenBook v2 pinned IDL/layout and SDK 0.2.10; publisher-signed observations | done: owner approved legacy-interface caveat and P; engine unchanged. |
| CP08 (SD-33–37) | SPL u64 limits, self-burns, governance initialization, local DEX fees/units and full fixed-layout reads | done: owner approved each; EVM-equivalent/unavoidable chain adaptations delegated to lead. New fees/bounds, engine changes, public spending and a DEX binary commit still need the owner. |
| CP08 → CP12 | Solana spot-terminal wiring | done: owner deferred S5 to CP12, after CP09; S4 route/server remain in CP08. |
| CP08 (R12) | Allow the prepared fix to the existing EVM landing-page ticker, despite the read-only EVM-path rule | done: owner explicitly approved applying `artifacts/port/CP08/browser/ticker-hydration.patch`. Applied exactly; initial server/client placeholders match until mount. |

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

### 2026-11-30 Claude — CP00–CP04 audit fixes
- Did (from the "Solana port audit: CP00–CP04" findings):
  - CI: the SBF build step in `solana-port.yml` now runs under `shell: bash` (`bash -eo pipefail`), so a failed `cargo-build-sbf` piped through `tee` fails the step; stale `target/deploy/*.so` restored by `rust-cache` are removed first. Checked locally: the same loop with a failing command exits 1 under `-eo pipefail` and 0 under plain `-e`.
  - CI: `evm-deep.yml` can now run from `port/solana`: pushing a tag `evm-deep-*` starts it on the tagged commit (`schedule` and `workflow_dispatch` only fire from the default branch). Checkout uses the triggering commit; the nightly keeps `port/solana`. **Not yet run**: needs a tag push (owner).
  - CP00: Privy's Solana SDK pinned in `solana/TOOLCHAIN.md`: it is the `@privy-io/react-auth/solana` subpath of the frontend's existing exact pin 3.47.0 (npm checked 2026-11-30: no separate `@privy-io/solana` package; `latest` is 3.52.1).
  - CP00 R12 console: Journey A rerun with `browser-skill` (`/`, `/markets`, a market page, `/docs`, `/resolution`, `/portfolio`) against the Monad testnet deployment: **0 console errors** on every page. The earlier 503s from `/api/price-history` (and `/api/resolution-events`) came from an empty `MONAD_RPC_URL` in the local `frontend/.env.local`; with `MONAD_RPC_URL=https://testnet-rpc.monad.xyz` set for the dev server both return 200 (the first backfill takes about 2 min). Remaining console lines are warnings from a wallet browser extension and a Next.js CSS preload warning. Network `ERR_ABORTED` entries are client-side aborted fetches (the server log shows 200 for each). Evidence (local; `artifacts/` is git-ignored): `artifacts/port/audit-fixes/browser/`.
  - CP04: `tests/coverage_property.rs`: the stateful coverage property test the checkpoint promised. Proptest, fixed seed `0x4552_4f53`, 256 cases of up to 40 actions (orders, cancels, price moves and trends, rollovers, market-maker bids, keeper liquidations) on a funding-enabled 5x market that starts with a leveraged long. After every action: INV-04 `R_y >= D̄_y + B` for both outcomes, every stored deficit equals `reference/a/coverage.py`'s formula, the market sums equal the stored deficits, Q and lots are conserved, and the custody identity holds. Before every order the market-coverage gate is compared with the reference on the order and on a random size up to 2^31 lots, and at the reference's largest admissible size (admitted) and one lot more (refused). Last run: 5,000+ gate checks, about half refused for coverage, reductions and takeovers both exercised. Mutation check: disabling the gate's coverage refusal in `admission.rs` makes it fail.
  - CP04: `tests/leveraged_lifecycle.rs` + `solana/scripts/check_lifecycle_reference.py`: the leveraged lifecycle the checkpoint promised, for YES, NO and INVALID. Trader 1 longs and trader 2 shorts 2,500,000 lots each with 1000 USDC (leveraged at the losing endpoint), the perp sits at 0.520 over a 0.500 index so longs pay funding, premium accrues while they are under-backed, 48 hourly epochs roll, both top up before the floor, wind-down stages and the floor sweep run, then halt, snapshot, payout chunks and single claims. The engine's economic trace is committed in `tests/vectors/leveraged_lifecycle.json`; the script replays it with the reference's funding, premium, ledger and settlement modules and matches all 1,671 engine values (epoch rates and budgets, every funding payment and premium charge, each payout and the LP residual). Mutating any one premium, funding, rate or payout value by one unit makes it fail. It runs in CI (`solana-host`). Rate inputs (mark and index at each opening) are the engine's pricing context; everything computed from them is the reference's. Found while building it: within about a day and a half of T the 5x profile admits no leverage at all (24 h out, the largest long was below full backing), so the test uses T = 48 h.
  - CP02 evidence: vector manifest `solana/crates/eros-math/tests/vectors/MANIFEST.sha256` sha256 `4a35e4ee8a8b8f0b2e68b483417c8e78aef554e3b3441e3f0656d8627a5fa736`; `shasum -a 256 -c` → all 5 files OK. (`solidity_sample.json` is still not in the manifest.)
  - Records: the status table now names commit SHAs.
- Not changed: MAPPING Part 1 still says SD-11 "needs owner approval" although SPEC_DELTAS records the approval (option A, 2026-11-29); waiting for the owner to confirm the wording change. Not in this fix set: an independent review of `eros-risk` before CP06, and `MAX_HALVINGS` from measurement (CP05, SD-03a).
- Commits: the audit-fix commit on `port/solana` (local, not pushed).
- Tests (command → exit code):
  - `cd solana && cargo fmt --all --check` → 0; `cargo clippy --workspace --all-targets -- -D warnings` → 0
  - `cargo test --workspace --exclude eros-math-bench --exclude eros-engine-tests` → 0 (eros-math 23, eros-book 8, eros-risk 96)
  - `python3 solana/scripts/check_lifecycle_reference.py` → 0 (1,671 values, match)
  - `python3 solana/scripts/check_deltas.py` → 0
  - YAML parse of both workflows → ok (no actionlint installed: unverified)
- Standing suite (TESTING.md): EVM not rerun (no EVM change) · reference not rerun (no reference change) · Rust pass · SBF/CU/R7 not rerun (no program change; CI runs them) · browser: Journey A console clean, `artifacts/port/audit-fixes/browser/`; Journey B unverified (no wallet).
- Real vs mock: engine crate real (host tests); browser check against the live Monad testnet deployment through a local dev server.
- Spec deltas added/changed: none.
- Open questions / blocked on: SD-11 wording in MAPPING; push, then an `evm-deep-*` tag to run the deep EVM profile and record `test_a002`.
- Next turn: run evm-deep once pushed and record the result.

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

### 2026-11-30 Claude — CP07 piece 2a (trust sets, guardian, watchdog)
- **Did:**
  - `eros-oracle` adds `TrustSet` (`["trust_set", id]`) and `Watchdog` (`["watchdog", key]`) accounts, and `trust_set_count` and `active_trust_set_id` on `OracleConfig`.
  - Instructions:
    - `create_trust_set`: governance; the C.3 `BadTrustSet` codes 1–9 in the EVM order, code in the log; code 9 compares the named venue's bond mint with the oracle's.
    - `activate_trust_set`.
    - `revoke_workflow_id`, `revoke_attestor`, `revoke_committee_member` and `revoke_watchdog`: guardian only; a watchdog's count drops once per set.
    - `watchdog_heartbeat`: any key some set names unrevoked.
    - Every event goes through `emit_cpi!`.
  - `eros-venue` gets its configuration account (`["venue"]`: arbiter, bond mint) and `initialize_venue`, by the upgrade authority; the rest of the venue is piece 6.
  - SD-27 (committee ≤ 16 members): approved by the owner on 2026-11-30.
- **Test (written first):** `trust_sets_are_created_activated_and_revoked_and_watchdogs_beat`. It covers:
  - every C.3 rule broken one at a time, with its code (including 17 members, an unsorted or duplicate committee, a venue in another currency, and no venue config)
  - governance-only create and activate, guardian-only revocation
  - the revocation flags and bit map
  - the watchdog count across two sets, including a repeated revocation
  - heartbeats refused once no set names the key, and allowed again by a new set
- **Commands → exit:**
  - `anchor build -p eros_oracle` and `-p eros_venue` → 0; IDLs committed (`eros_oracle.json`, new `eros_venue.json`)
  - `cargo test -p eros-oracle-tests` → 0 (3)
  - fmt and clippy `-D warnings` → 0
  - `check_mapping` and `check_deltas` → 0
- **Standing suite:** R1–R4 and R12 not rerun (EVM tree, reference and frontend untouched; the engine is unchanged).
- **Open (owner):** SD-26.
- **Next:** piece 2b, the halt, request and early-check lifecycle, with engine CPI.

### 2026-11-30 Claude — CP07 piece 1c (`create_market`), with the treasury and venue parts it needs
- **Did:**
  - `eros-oracle::create_market(market_id, text_hash, book_capacity)` from the staged `ListingPack` (SD-15). The lister signs. It runs:
    - rule 1: a zero id is `DuplicateMarket`, a second listing of an id meets the existing core, and `NoActiveTrustSet` when no set is active
    - the group record (`GroupMismatch`)
    - rules 2–6 through `eros-oracle-core`, with their codes in the log; providers and the auth ref come as remaining accounts
    - step 7: `commitListing`, the bond at the OI cap against the ASSERTION ledger (`BelowCommitments(need, have)`)
    - step 8: `eros-engine::create_market` by CPI, signed by `["registry_signer"]`, with the registry's fields over the lister's engine listing and the listing hash computed with the engine's own digest
    - step 9: `MarketCore` (`["market_core", id]`), the text consumed
    - `initResolution`: `Resolution` (`["resolution", id]`, state None, `l1_observable_from = T + bufferSecs`)
  - New accounts: `Group` (`["group", id]`), `Commitment` (`["commitment", id]`), and the `Treasury` (`["treasury"]` with its token account), with `initialize_treasury` and `deposit(ledger, amount)`.
  - `eros-venue` `VenueConfig` gains `minimum_bond` (`IAssertionVenue.minimumBond`, rule 6 and the bond).
  - The oracle tests load the engine and venue builds, and the bond mint is a real SPL mint.
- **Test:** `a_market_is_listed_from_its_staged_pack_with_its_bond_committed`:
  - refused: a wrong pack hash, a stranger, a ledger one atom short (bond 222,400,000 by hand), a T inside the horizon (`BadTimes(1)`), a second listing of the same id, a group mismatch; refused listings commit nothing
  - checked on a listing: core, resolution, commitment, treasury totals, the engine market created by CPI, the text consumed
- **Measured:** `create_market` 99,718 CU, 872 bytes (one host, no lookup table).
- **Commands → exit:** `anchor build -p eros_oracle` and `-p eros_venue` → 0 (no frame overflow, after moving the listing into the pack); `cargo test -p eros-oracle-tests` → 0; clippy `-D warnings` and fmt → 0.
- **Next:** piece 2b (halt, request, early check) on these listed markets.

### 2026-11-30 Claude — CP07 piece 2b (lifecycle before proposals)
- **Did:**
  - `request_early_check`: the monitor, before T, from None, only while the engine view says reduce-only; `WrongState(<state>)` in the log, `EngineCallFailed` otherwise.
  - `expire_early`.
  - `halt_scheduled`: the engine's `halt` by CPI as the `["resolution_signer"]` PDA, then `view_halt_snapshot` for the economic halt time and OI. It pins the trust set and globals version, sets the void deadline once, and moves to L1Pending or L2Pending.
  - `request_resolution`: `NoFeed`; `TooEarly` before T + bufferSecs; halts a pre-halt market first; rate limit from the pinned globals.
  - `escalate_to_l2` and `open_after_deadline`.
  - Keeper steps return 1 or 0 as return data and never fail on a state they do not act in (as EVM). `MarketCore` records the engine program each market was listed through.
- **Tests:** `lifecycle_journey.rs`, three journeys on live engine markets: the feed path, the no-feed path, and the early check.
- **Owner rule (2026-11-30):** minimal code with no never-run paths; minimal, non-overlapping tests.
- **Next:** piece 2c.

### 2026-11-30 Claude — CP07 piece 6 (`eros-venue`)
- **Did:**
  - `initialize_venue`: by the upgrade authority; arbiter, bond mint, minimum bond, burned share, escrow, fee account.
  - `assert_outcome`, `dispute`, `arbiter_resolve` and `try_settle`, with OOv3 bond semantics (SD-11, as built).
  - Status and market are account reads.
- **Tests:** `venue_journey.rs`: the three SD-11 tests (undisputed settle after liveness; dispute resolved by the arbiter moves the bonds, 1.5 × bond to the winner and 0.5 × bond burned; a non-arbiter cannot resolve).
- **Commands → exit:** `cargo test -p eros-oracle-tests` → 0 (10); clippy → 0; IDLs copied.
- **Also:** the CU-profiling probes and the measurement-only `bounds-probe` build were removed (owner's minimal-code rule). Rebuild and `cu-check.sh` passed. **Correction from the deep audit:** the `cargo test --workspace` pass previously recorded here was wrong for `e4a04b2`: case 12 now fit but still asserted over-budget, so the command exited 1. CP07 removed that stale assertion and reran the workspace successfully.
- **Next:** piece 5 (treasury funding and returns) and piece 3 (ed25519 signatures), then 2c.

### 2026-11-30 Claude — CP07 piece 5 (governance and keeper parts)
- **Did:** treasury `withdraw` (governance; ASSERTION only down to the commitments, `BelowCommitments(need, have)` / `InsufficientLedger(ledger, need, have)` in the log), `set_limits` (governance) and `skim` (anyone; returns the credited amount). The oracle-driven flows (fund, return, lose, stuck, reward, owed, watchdog dispute and close) come with piece 2c, which calls them.
- **Test:** `treasury_journey.rs` (one journey).
- **Commands → exit:** `cargo test -p eros-oracle-tests` → 0; clippy → 0.

### 2026-11-30 Claude — CP07 piece 3 and the first part of 2c (signatures, panel, committee)
- **Did:**
  - `sig.rs` (SD-08): `message = sha256(sha256("eros:" ‖ purpose ‖ program id ‖ cluster tag ‖ 1u32) ‖ borsh(payload))`. `signers()` reads every entry of the Ed25519 precompile instruction just before (each must sit in that instruction's own data and sign exactly the message). `check_committee` counts distinct, unrevoked members up to the threshold. `OracleConfig` gains `cluster_tag`.
  - `submit_panel_result`: EarlyCheck → EarlyReview or None; L2Pending → NOT_YET, an L2_AUTO proposal through the auto gate, or Review.
  - `submit_panel_proposal`: `GateClosed(code)`.
  - `submit_reviewed_proposal`: Review or Open under the pinned set; EarlyReview under the active set, halting the engine through the shared `record_halt`.
  - `Resolution` keeps the evidence URI.
  - `eros-oracle-core` gains `claim::render` and `l1_evidence`. All 27 EVM claim vectors render byte for byte (ORACLE rendered as EIP-55 in the vector test; the program passes base58, SD-26).
- **Tests:** `panel_journey.rs` (2), `reviewed_journey.rs` (2); the claim vectors are extended in `eros-oracle-core/tests/vectors.rs`.
- **Measured (SD-14):** a reviewed proposal with 2 signatures is 1,135 bytes; at most 2 signatures fit without a lookup table, 6 with one. A threshold bound is an open owner question.
- **Next:** permissionless proposals, `assert_proposal`, `sync_assertion`, `finalize_market`, `void_market`, group locks, and the treasury bond flows.

### 2026-11-30 Claude — CP07 piece 2c (assertions and outcomes) and the rest of piece 5
- **Did:**
  - `assert_proposal`:
    - posts the recorded team proposal with a treasury bond (`fundAssertion`: `TreasuryShort`, `PerMarketCapExceeded`), through venue CPI signed by the treasury PDA
    - liveness from watchdog freshness (D11), the void-deadline guard, and the claim rendered from the staged pack
    - exclusive groups: the YES lock, or `GroupConflict` → Review
  - `propose_permissionless`: the caller's own bond; the group lock, or `GroupYesTaken`.
  - `sync_assertion`.
  - `finalize_market` (`_applyVenue`):
    - venue `try_settle`, then the venue's state
    - FINAL: engine `settle` / `settle_invalid` by CPI; team bond returned, or the proposer reward with an IOU when short; listing commitment released
    - REJECTED: mask, lost bond, Review after the retry window, or void when YES and NO are both rejected
    - DISPUTED
  - `void_market`: a live assertion is applied first; then Voided → Final INVALID, with any live team bond stuck.
  - Treasury: `dispute_via_venue` (the pinned watchdog, WATCHDOG_FLOAT; winnings go to the treasury and `skim` credits them), `close_dispute`, `claim_owed`.
  - New accounts: `Owed` (`["owed", proposer]`) and `DisputeRecord` (`["dispute", assertion]`). The per-market treasury record (`Commitment`) gains outstanding bonds by attempt and funded total.
  - The venue's `assert_outcome` takes a separate rent payer.
- **Tests:**
  - `assertion_journey.rs` (3): true → Final; disputed and answered false → rejected; void.
  - `group_journey.rs`: lock, `GroupYesTaken`, permissionless NO with reward IOU and claim, Final YES, conflict → Review.
  - `watchdog_journey.rs`: watchdog dispute, stuck bond on void, close, late winnings skimmed.
- **Also (deep CP05/CP06 audit):** math-bench case 12 now fits (1,210,999 CU), which had failed R5 on `e4a04b2`. Its "must exceed" pin is removed (the case is now asserted to fit), and SD-03a is updated.
- **Commands → exit:** `cargo test -p eros-oracle-tests --no-fail-fast` → 0 (20 journeys, run by a Sonnet subagent); `cargo test -p eros-math-bench --test cu` → 0; clippy and fmt → 0.
- **Next:** 2d (sim mode, `lock_production`) with piece 4 (`on_report`); piece 7 (keeper router, faucet); oracle CU snapshot; exit criteria.

### 2026-11-30 Codex — CP07 integration and exit checks (CRE delivery unverified)
- **Status:** implementation and local checks complete; CP07 remains **unverified** because the real CRE CLI cannot refresh organization credentials (HTTP 403). No commit or push. HEAD remains `e4a04b2`; all CP07 changes remain in the working tree.
- **Coordination:** the lead first verified the watchdog dispute, `close_dispute`, stuck bond on void, and local R5–R8 equivalents. Only then did three dedicated Astra agents implement sim mode, the CRE receiver, and keeper/faucet in parallel. The lead integrated shared accounts, instructions, errors, features, IDLs and docs.
- **Changes:**
  - `close_dispute` now returns false for an absent/already-closed record, validates the canonical venue assertion and refunds rent when closed. The existing watchdog journey covers absent/open/repeated close, stuck bond on void and late winnings skimmed.
  - The venue burns the losing bond's share through SPL Token; the existing disputed-settlement journey checks mint supply, winner payment, empty escrow and settlement once. The arbiter fee account is removed (owner decision, SD-28).
  - Sim mode binds a mock program/state and relayers, starts sealed outside the devnet selector, and locks permanently behind a live production trust set. `on_report` authenticates the pinned forwarder PDA/state, workflow metadata and every report field. The official pinned Chainlink mock exercises CPI into the real oracle, venue and engine. The dispute journey now starts with CRE NO and continues through bond loss, the retry window, a two-member reviewed YES and final payout preparation; it replaces the shorter L2-only dispute test.
  - The keeper client confirms each item independently, preserving per-item reverts and halt-before-request behavior. The testnet-only faucet keeps the EVM per-call cap and checks the configured mint/authority; the default build rejects its discriminator.
  - Independent TypeScript signature vectors cover the exact domain and Borsh bytes; Rust verifies them with the actual Ed25519 precompile and rejects payload/key/domain/offset mutations.
  - Real signed packet checks exposed oversized 900-byte staging chunks; fixtures now use 768 bytes. Full 16-member trust-set creation uses a real lookup table. Six reviewed signatures with a 69-byte URI execute at exactly 1,232 bytes (34,210 CU); seven overflow the measured packet format even with a one-byte URI. Creation accepts 6-of-16 and rejects 7-of-16 with `BadTrustSet(6)` (owner decision, SD-30).
  - Oracle/venue CU coverage comes from the existing journeys, including nested CRE CPI and both faucet builds. The snapshot requires all 50 instructions, no more than +5% drift and at least 10% headroom. The engine check also enforces 10% headroom. CI builds the official mock and testnet artifact before running these checks.
- **Fresh CU snapshot:** approved bounds unchanged: maxFills 8, 8 shared halvings, 3 liquidation examinations, 4 roll pages, batches at most 3 places/6 fills. Single order **1,228,275 CU** (12.27% headroom); liquidation **1,176,058** (16.00%); batch **1,194,476** (14.68%); `roll_pages` **1,125,273** (19.62%). Oracle/venue: 50 instructions, largest transaction **111,793 CU**. Math-bench case 12 remains **1,210,999 CU** and is asserted to fit (SD-03a). One-host listing creation measures **101,403 CU / 872 bytes**; all journeys' largest creation instruction is 111,643 CU.
- **Standing suite / commands → exit:** logs under `artifacts/port/CP07/logs/`; `final-results.json` records the final Rust/parity/CU commands and exit codes. R1–R8 baseline verification passed before delegation; final integrated checks below also passed locally. No claim is made about a GitHub Actions run of this uncommitted tree.
  - R1 `cd contracts && forge build --sizes && FOUNDRY_PROFILE=ci FOUNDRY_FUZZ_RUNS=256 FOUNDRY_INVARIANT_RUNS=16 FOUNDRY_INVARIANT_DEPTH=32 forge test` → **0**, 931 passed / 16 skipped; unchanged EVM source (`r1-*.log`).
  - R2 `cd oracle && forge build && forge test` → **0**, 355 passed (`r2-*.log`).
  - R3 commands in `TESTING.md`, using `/private/tmp/eros-cp07-reference/bin/python` with numpy 2.5.2 → **0**: a=27, b=171, audit=8, integration=7 (`r3-*.log`). Initial missing-numpy failure was resolved in the temporary venv.
  - R4 `npm test --prefix frontend` and `npm run typecheck --prefix frontend` → **0**, 155 tests. The live-RPC failures recorded at CP05 did not recur (`r4-*.log`).
  - R5 `cd solana && anchor build`, default/testnet oracle SBF builds and `cargo-build-sbf --tools-version v1.57 --manifest-path tests/math-bench/Cargo.toml` → **0**; all SBF logs scanned, no stack-frame overflow. Engine/oracle/venue IDLs regenerated or compared successfully. `cargo test --workspace --no-fail-fast` → **0**, 205 passed, one ignored local-validator fixture; `cargo fmt --all --check` and `cargo clippy --workspace --all-targets -- -D warnings` → **0**. Feature-enabled oracle/faucet Clippy also → **0** (`final-*.log`).
  - R6 Python vector export/check, all three Solidity sample checks (kernel/book/engine), Rust vectors, engine binding generator/check and its unit tests → **0** (`baseline-*.log`). `sh solana/clients/preview-math/build.sh` and preview package tests → **0**, six tests. `node solana/scripts/oracle_sig_vectors.ts --check` → **0**.
  - R7/R9 `EROS_CU_WRITE=1 bash solana/scripts/cu-check.sh` and then `bash solana/scripts/cu-check.sh` → **0**, snapshots rewritten and rechecked (`final-cu-write.log`, `final-cu-check.log`). Engine workflows and invariant fuzzing also pass in R5.
  - R8 `bash solana/scripts/parity.sh` → **0**, **11/11**: nine identical scenarios and two known divergences exactly as specified (`final-parity.log`).
  - R9 final `cargo test -p eros-oracle-tests` → **0**, **28 passed**, one ignored fixture; the ignored fixture separately executes in `scripts/cre/simulate.sh`. `cargo test -p eros-oracle-tests --features testnet --test faucet_journey` → **0**, one passed. Final oracle Clippy after consolidating the dispute journey → **0**.
  - R14 `python3 solana/scripts/check_mapping.py`, `python3 -m unittest solana/scripts/test_check_mapping.py`, `python3 solana/scripts/check_deltas.py` → **0**; all 1,145 EVM items mapped and six guard tests pass. The delta guard remains in report mode; existing pending tests outside this CP07 work remain listed.
  - R12 **skipped**: no frontend, imported SDK/IDL, deployment or running-service input changed. The new Solana programs/IDLs are not wired to the live frontend.
- **Real CRE CLI:** `cd solana && bash scripts/cre/build-forwarder.sh` → **0**; source and lockfile pinned. `bash scripts/cre/simulate.sh` → **1**, after exporting the fixture, starting Agave 4.1.2, and successful TypeScript checking: CRE CLI v1.36.0 credential refresh returns HTTP 403 before report delivery. From `solana/scripts/cre/workflow`, `bunx tsc --noEmit && bunx cre-compile main.ts ../../../target/cre-resolution.wasm` → **0**. Evidence: `cre-locked.log`, `cre-validator-run.log`, `cre-compile.log`, `cre-cli-run.log`. The owner has been asked to refresh CRE login; rerun `simulate.sh` afterward. No production DON signature or real CLI delivery is claimed.
- **Real vs mock:** SBF engine/oracle/venue, SPL Token, Ed25519 and address lookup table programs are real in LiteSVM 0.15.2 / Agave 4.1.2. CRE transport/metadata are the pinned official mock, with explicit production-metadata mutation tests. The local-validator fixture is real, but CLI delivery is unverified. Governance/arbiter keys are test signers; actual multisig/timelock deployment policy remains CP14.
- **Docs / deltas:** updated `SPEC_DELTAS.md` (SD-03a, SD-08, SD-10, SD-11, SD-14, SD-15, SD-26/27 and new SD-28/29/30), `mapping/overview.md`, generated `MAPPING.md`, `CAPACITY.md`, and `TESTING.md`. SD-26 is approved. The mapping describes the actual keeper client, forwarder state, token burn and fixed arbiter-controller binding; it no longer names unimplemented venue handover instructions.
- **Scope:** the CP05/CP06 deep-audit findings (1 high, 8 medium, 6 low) remain outside this work, as the owner directed. The handed-over profiling-code removals are preserved; no debug probes were reintroduced.
- **Next:** refresh CRE authentication and rerun the real local broadcast; then mark CP07 done when its exit criteria are satisfied. Await the owner's explicit commit instruction; do not push without an instruction.

### 2026-12-01 Codex — CP07 CRE broadcast verified; checkpoint complete
- **Status:** **done in the working tree**, awaiting the owner's explicit commit instruction. The earlier CRE authentication blocker is resolved. No commit or push; HEAD remains `e4a04b2`.
- **Real CLI result:** after the owner refreshed login, `cd solana && bash scripts/cre/simulate.sh` → **0** (run 2026-11-30). CRE v1.36.0 compiled and broadcast to the disposable Agave 4.1.2 validator with default simulation limits enabled. The CLI returned success and the complete resolution-account bytes matched the expected proposal. Evidence: `artifacts/port/CP07/logs/cre-authenticated-validator-run.log`; the script's final `cmp` passed.
- **Fix exposed by the real run:** the original 146-byte payload produced a 291-byte raw report, above CRE's 265-byte limit. `ReportV1` now carries 114 bytes, producing a 259-byte raw report. It omits the duplicate oracle key, whose binding is already authenticated by the signed account hash and receiver-specific forwarder authority PDA; selector, market, outcome, observation time, value hash and spec hash remain explicit. Redirecting the unchanged envelope to another executable with that receiver's correct authority fails `InvalidAccountHash`; replay fails `WrongState`. The existing CRE fixture also pins the 265-byte report limit. No simulation limit was raised or disabled. SD-10 records the format and authentication mechanism.
- **Harness:** CRE requires an EVM identity during initialization even for Solana-only workflows. The script generates a disposable identity; it sends no EVM transaction. Temporary Solana keys and the validator are cleaned up on exit.
- **Verification after the format change:**
  - Default oracle `anchor build -p eros_oracle` and `cargo-build-sbf --tools-version v1.57 --manifest-path programs/eros-oracle/Cargo.toml --sbf-out-dir target/deploy-testnet --features testnet` → **0**. Both logs have no stack-frame overflow; generated engine/oracle/venue IDLs match the checked-in copies.
  - `cargo test --workspace --no-fail-fast` → **0**, **205 passed**, one fixture ignored in normal runs and exercised explicitly by the successful CLI script. All three CRE journeys pass, including the disputed L1 → committee → final payout path.
  - `cargo fmt --all --check`, workspace Clippy with `-D warnings`, and testnet oracle Clippy → **0**. The final report-limit assertion was formatted and its targeted Clippy/CRE journey checks rerun.
  - `bash scripts/parity.sh` → **0**, **11/11**. `EROS_CU_WRITE=1 bash scripts/cu-check.sh`, then `bash scripts/cu-check.sh` → **0**, including all oracle journeys and the feature-enabled faucet. Results are recorded in `cre-exit-results.json` and `cre-exit-*.log` under the CP07 log directory.
  - R1–R4/R6 remain green from the preceding exit run; their source and inputs are unchanged. R14 mapping/spec-delta checks pass. R12 remains skipped because the live frontend's inputs are unchanged.
- **CU:** engine worst cases remain single order 1,228,275; liquidation 1,176,058; batch 1,194,476; four rollover pages 1,125,273 CU. Minimum headroom is **12.27%**. All **50 oracle/venue instructions** are covered; largest transaction **111,793 CU**; `on_report` **24,830 CU**. Approved work bounds are unchanged.
- **Docs:** updated the CP07 status, SD-10, capacity table, mapping overview/generated mapping and CRE reproduction README to record successful real CLI delivery and the compact report. Historical failed-run entries remain as evidence.
- **Real vs mock:** the actual CRE CLI and local validator executed the broadcast through Chainlink's official simulation forwarder into the real oracle. LiteSVM exercises the real engine/venue and token/signature/lookup-table programs. This verifies local CLI delivery; production DON delivery, production credentials and multisig deployment remain later checkpoints.
- **Next:** make the single CP07 commit only on the owner's instruction; push only when asked. CP05/CP06 deep-audit findings remain outside scope.

### 2026-12-01 Codex — CP07 commit and GitHub Actions request
- **Owner instruction:** commit the completed CP07 work as one commit and run GitHub Actions on it. The prior `e4a04b2` run failed only at the obsolete math-bench case-12 over-budget assertion; its other four jobs passed, and downstream R7/R8 were skipped. That assertion is fixed and passes locally in this commit.
- **Commits:** this CP07 commit. All source, tests, snapshots, IDLs and exit docs are included; generated CRE compilation output stays ignored.
- **Verification:** all local results in the preceding exit entries remain valid. GitHub Actions must run against this new commit; the result is reported with the run URL after the push.

### 2026-12-01 Codex — CP05/CP06 deep-audit findings fixed
- **Status:** CP05/CP06 remain **done**; fixes and exit checks are complete in the working tree on `port/solana-cp05-cp07`, above CP07 `e82124f`. Three agents worked on separate program, parity/fuzz, and CU/event files; the lead integrated shared files and ran the final checks. No commit, push, stash or reset. Reconciliation with `port/solana` remains the owner's call.
- **Program fixes:** a registry/governance-authorized `close_created_market` refunds the original creator and permits a stranded CREATED id to be reused. Views return typed values, use read-only accounts and omit the emitter. The audit run exposed a timestamp write in `Engine::new`; views now use `new_view`, deriving the same monotonic time without modifying account bytes, and the oracle's view CPIs use the read-only account set. `touch` now begins the risk action. Observation signatures compute the digest once, and event flushes reuse their CPI buffer. Removed the unused batch limit, keeper wrapper, params counter, backstop spent counter, redundant allocation check and unreachable recovery-payout branch. The profiling/bounds probes and duplicate fill constant were already removed in CP07 and remain absent.
- **Workflow coverage:** the existing CU snapshot test now checks every one of the 55 IDL event variants. Two latent branches use explicitly injected state: a zero-rate epoch for `FundingAdvanced`, and a halted market with insufficient frozen allocation for `RecoveryRequired`; claims remain closed. Substitution attacks cover successful `touch` and `activate_pricing`. `select_conversion_mode` always returns `ConversionDisabled` in both implementations, so there is no succeeding state to test; its account attacks run on a valid active market and must fail before that intended error.
- **Parity/fuzz:** 12 scenarios pass: 10 identical and 2 approved divergences. `raised_work_bounds` covers an 8-maker sweep, a successful 400,000-lot pair match followed by three book examinations, and a 3-place batch sharing 3 + 3 + 2 halvings. Scenarios also exercise monitor request/clear, reserve notice/redeem, and both claim entry points. State lines now include resting orders, stage, per-owner payouts/free atoms, reserve shares and keeper ledgers. Fuzzing uses fills 1..=8, examinations 1..=3, batches, floor sweeps and epoch/floor-crossing time steps (150 steps each; seeds `0x45524f530601`, `0x45524f530602`, `0x45524f530603`). Redundant fit tests, YES/INVALID lifecycle copies and the separate trader-claim path were consolidated; CI runs the release CU snapshot once.
- **Fresh measurements:** the full 5-cancel + 3-crossing-place batch costs **1,242,890 CU** (11.22% headroom); an 8-fill/8-halving order 1,227,904; three liquidation examinations with a skipped pair 1,175,835, or a successful pair 756,506; a floor sweep with 32 actual takeovers 371,100; four rollover pages 1,124,684. Engine coverage is 78 instructions / 103 snapshot entries. Oracle/venue coverage remains 50 instructions, largest transaction 111,791 CU. Math-bench case 12 fits at 1,210,893 CU (CP07: 1,210,999); new case 13 verifies exactly 64 halvings natively and exhausts 1.4M CU in SBF. The header pins LiteSVM 0.15.2 / Agave 4.1.2.
- **Program size correction:** the audit handoff's engine baseline is **1,777,224 bytes**. This final rebuilt engine is **1,723,520 bytes**, SHA-256 `917c3b6542131b759a1d48d6f0c73370fb21f925dabaa16ff1c1963f8125b43f`. Earlier CP05 sizes above are historical measurements.
- **Commands → exit:** logs are under `artifacts/port/CP05-CP06-audit/logs/`. These are local results; no GitHub Actions run of this uncommitted tree is claimed.
  - R5: `cd solana && anchor build`, `cargo-build-sbf --tools-version v1.57 --manifest-path tests/math-bench/Cargo.toml`, the oracle testnet build, and `bash scripts/cre/build-forwarder.sh` → **0**. Every program `.so` was rebuilt; final build logs have no SBF frame overflow. Regenerated engine/oracle/venue IDLs match the checked-in copies. `cargo test --workspace` → **0**, **199 passed**, zero failed, one existing ignored local-validator fixture. `cargo fmt --all --check` and `cargo clippy --workspace --all-targets -- -D warnings` → **0**.
  - Pricing memo: `cargo-build-sbf --tools-version v1.57 --manifest-path programs/eros-engine/Cargo.toml --sbf-out-dir target/deploy-memo -- --config 'profile.release.package.eros-risk.debug-assertions=true'` and `EROS_MEMO_SBF="$PWD/target/deploy-memo/eros_engine.so" cargo test -p eros-engine-tests -- --skip every_instruction_fits_and_matches_the_snapshot` → **0**, **31 passed**. CI now repeats this check. The harness verifies the assertion is present and permits 4× CU for assertion recomputation; release measurements retain the real 1.4M limit. Only the risk crate enables assertions because Anchor's generated deserializers exceed SBF stack limits under blanket assertions.
  - R7/R9: `EROS_CU_WRITE=1 bash scripts/cu-check.sh`, then `bash scripts/cu-check.sh` → **0**, refreshed snapshots rechecked, including the testnet faucet.
  - R8: `bash scripts/parity.sh` → **0**, **12/12**; generated Solidity harness current. EVM production code is unchanged.
  - R1: `cd contracts && forge build --sizes && FOUNDRY_PROFILE=ci FOUNDRY_FUZZ_RUNS=256 FOUNDRY_INVARIANT_RUNS=16 FOUNDRY_INVARIANT_DEPTH=32 forge test` → **0**, 931 passed / 16 skipped. **Deep EVM R1 already passed 931/931 in the owner's audit handoff**; that deeper run was not repeated here.
  - R2: `cd oracle && forge build && forge test` → **0**, 355 passed. R3: the four reference suites in `TESTING.md`, using `/private/tmp/eros-audit-reference/bin/python` with numpy 2.5.2 → **0**, 27 + 171 + 8 + 7 passed. R4: frontend tests and typecheck → **0**, 155 tests.
  - R6: vector export/check, Solidity kernel/book/engine sample checks, engine binding generation check and four generator tests, oracle signature-vector check → **0**. WASM preview build and six tests → **0**.
  - R14: `python3 solana/scripts/check_mapping.py`, `python3 -m unittest solana/scripts/test_check_mapping.py solana/scripts/test_check_deltas.py`, and `python3 solana/scripts/check_deltas.py` → **0**: 1,145 mapped items, eight guard tests; 35 deltas, 84 named tests, 80 present and four pending only for future CP08/CP09/CP11. `scenarios.py --check` and `git diff --check` → **0**. The delta guard now fails missing tests owned by completed checkpoints and reports every `Approval: needed` as awaiting the owner.
  - R12 **skipped**: no live frontend, imported SDK/IDL, deployment or running-service input changed. The new Solana IDL is not wired to the live frontend.
- **Real vs mock:** real SBF programs, SPL Token, Ed25519 and lookup-table programs in LiteSVM; deterministic test signers and explicit latent-event fixtures as described above. The pinned official CRE mock was rebuilt; the actual CRE CLI broadcast remains verified by the preceding CP07 entry and was not rerun for this audit. No deployment or production DON delivery is claimed.
- **Records / deltas:** **no new SD entries**. Updated SD-02, SD-03/a–e, SD-14, SD-18 and SD-23; SD-03 is approved and SD-26's recorded approval is verified. SD-03b/c/d headings now state 8/3/4, and SD-03 corrects the old floor-sweep fuzz claim. Backstop earmarked atoms map to `BackstopLedger`; the removed unused spent counter maps to the EVM value zero. STATUS's old failed workspace result, CP06 row and four-page SD-03d approval are corrected. SD-04 remains awaiting the owner's later production-policy decision.
- **Next:** stop for the owner's explicit commit instruction. Do not push or merge `port/solana` without the owner's direction.

### 2026-12-01 Codex — CP07 GitHub validation and CI runtime follow-up
- **Commit:** `e82124f` is pushed. [GitHub Actions run 46489565410](https://github.com/xipharis/erosmarkets/actions/runs/46489565410) tests that exact commit; subsequent working-tree changes are not included.
- **Attempt 1:** four jobs passed: R1/R2/R14, R3, R4 and R5/R6 host checks. The SBF job passed program builds, the corrected math benchmark, testnet faucet/CRE forwarder builds, and engine workflows/CU snapshot. It exceeded its **40-minute job limit** during the combined oracle/CU step and was marked cancelled after 45 minutes; R8 parity did not run. GitHub's downloaded archive omits this job entirely, so the exact subprocess at timeout is unverified. This is not a reported test assertion failure.
- **Attempt 2:** reran only the cancelled job on the same commit with `gh run rerun 46489565410 --repo xipharis/erosmarkets --job 142098162654` → **0**. The push of `4bcd6fe` superseded it under the workflow's concurrency rule. Its now-available log confirms that the engine CU check passed; oracle test linking reported `SIGBUS` during cancellation.
- **Prepared CI proposal:** `artifacts/port/CP07/logs/ci-timeout-fix.patch` sets `CARGO_PROFILE_DEV_DEBUG=0` consistently with `cu-check.sh` and streams the oracle compiler/test output while collecting CU records and preserving child exit codes. CU limits and snapshot checks are unchanged. A concurrent workspace writer restored `oracle_cu.py`, so the proposal is kept separately and the lead removed only its own workflow-profile addition. The profile switch is a possible source of unnecessary rebuild time, not a confirmed timeout diagnosis.
- **Targeted verification:** workflow YAML/profile validation, Python syntax, and whitespace checks → **0**. A temporary child-process check verified that stderr arrives before the child exits and that exit code 23 propagates unchanged → **0**. No new permanent test duplicates the oracle journeys; no new commit or push was made for these changes.
- **Latest run:** [46501610003 on `4bcd6fe`](https://github.com/xipharis/erosmarkets/actions/runs/46501610003), which directly follows `e82124f`, completed with **four jobs passed and one failed**. All SBF builds, the math benchmark, engine workflows and the engine CU check passed. Linking the oracle `sim_journey` and `treasury_journey` test binaries crashed with `ld terminated with signal 7 [Bus error]`, causing cargo exit **101**. Oracle CU verification, parity and the subsequent pricing assertion step remain unverified on GitHub. Evidence: `artifacts/port/CP07/logs/github-actions-4bcd6fe-sbf.clean.log` and `github-actions-4bcd6fe.json`.
- **Minimal CI fix prepared:** the SBF job sets `CARGO_PROFILE_DEV_DEBUG=0` for all host cargo invocations, matching `cu-check.sh`. This removes the debug-symbol/profile duplication without changing SBF release settings, test selection, CU thresholds or the timeout. Workflow parsing and the scoped diff check pass. The fix is uncommitted and needs a new GitHub run to establish whether it resolves the linker crash. The separate log-streaming proposal is not applied to the concurrently edited oracle CU script.
- **Next:** ask the owner before committing and pushing the CI fix. The single CP07 commit is already pushed, and pushed history must not be rewritten. Concurrent oracle/audit working-tree changes are outside this CI fix.

### 2026-12-01 Codex — CP05/CP06 audit commit authorized
- **Owner instruction:** commit the completed audit fixes as one commit.
- **Commit:** this commit includes the program fixes, consolidated workflows, expanded parity/event coverage, snapshots, IDL, CI checks and corrected records described above.
- **Verification:** the completed local exit results above remain valid; the final whitespace and delta guards pass. No production code changed after those checks.
- **Next:** await the owner's direction before pushing or reconciling `port/solana`.

### 2026-12-01 Codex — CP07 deep-audit fixes
- **Start / commits:** `git fetch && git status` → **0**, clean and up to date at `4bcd6fe` on `port/solana-cp05-cp07`. No commit, push, stash, reset or merge. The concurrent CI profile change and its GitHub follow-up entry above were preserved; they were not authored by this audit pass.
- **Owner scope:** after the baseline runs below, the owner directed testing only affected code. The queued workspace, engine CU/parity, memo-assertion and local CRE broadcast runs were cancelled before starting. The unchanged mock-forwarder rebuild was stopped during its upstream download (runner exit 143, no completed build claimed). Existing pinned mock SBF was used by the affected oracle journeys. Sonnet could not start due to its five-hour usage limit; the owner approved the Codex test subagent fallback.
- **B1 — done:** group and owed PDAs now transfer only a rent shortfall, then allocate and assign the checked canonical address. The existing exclusive-group journey pre-funds both addresses, then lists and finalizes the permissionless NO proposal with an IOU and subsequent claim. It covers both rent top-up and already-funded allocation. The initial one-lamport test setup was rejected by runtime rent enforcement before the program ran; it was corrected to the minimum rent for an empty system account, still below the group's required rent.
- **B2 — done:** assertion ids bind market, authenticated bond payer and caller nonce; the oracle supplies its zero-based attempt. A prepared team assertion succeeds after an unrelated payer asserts on the same market, even naming the treasury as asserter. VenueConfig has no counter and is read-only. SD-11 and generated default/testnet oracle and venue IDLs describe the new ABI. The keeper resolves accounts through its callback, so no unused derivation helper was added to its production crate.
- **B3/B7/B8/B9 — asked and approved:** new **SD-31** requires a timelock-controlled multisig execution authority, verified at CP14; SD-10 records approval of signed-account-hash/receiver-PDA binding; SD-29 records the testnet-only per-call faucet cap without a time quota; SD-30 retains six signatures and the 256-byte URI cap while documenting per-threshold packet budgets and the ALT requirement. CAPACITY has the full URI table (six signatures: 69 bytes). No bound or economic rule was changed.
- **B4 — done:** existing assertion/panel/reviewed/watchdog journeys cover MaxAttempts, D10 expiry, TreasuryShort, rejected-outcome refusal, YES+NO rejection through Voided to Final INVALID, expired panel/reviewed signatures, dispute limits/no-live-assertion, and truthful disputed settlement (1.5 bonds returned, team ledger restored, surplus skimmed). MaxAttempts and TreasuryShort use explicit injected boundary states; normal two-outcome rejection finalizes before a fourth attempt, and normal commitment accounting protects the team ledger. Wrong winner-token ownership was already exercised by the keeper's failed venue CPI; that existing assertion now checks `BadArgument`, with no duplicate venue test.
- **B5/B6 — done:** the Python CU check compares every instruction with its own snapshot +5%. A transient check kept max_transaction unchanged while moving heartbeat from 6,328 CU (accepted) to 6,329 (rejected); the old script accepted both. Committee validation now returns `NotEnoughSignatures`, `SignersNotSorted` and `NotCommitteeMember` with the offending key logged, preserving EVM order checks over Solana keys (SD-08). The reviewed signer journey was renamed; SD-08/SD-14 distinguish it from the existing packet-bound test.
- **Dead code — done:** removed the fresh commitment's AlreadyCommitted branch/error, duplicate globals-version and sim-relayer-bump checks, stored SimRelayer bump, zero-payout early return, attempt clamp, repeated treasury-token bump search and unused Resolution.assertion_venue. MAPPING derives the last field as zero before the first attempt and the fixed venue id thereafter, including after rejection. Updated the treasury module description.
- **Affected validation (command → exit):** logs and exact commands are under `artifacts/port/CP07-audit/logs/`; host Cargo used `CARGO_PROFILE_DEV_DEBUG=0`.
  - `cd solana && anchor build` and `cargo-build-sbf --tools-version v1.57 --manifest-path programs/eros-oracle/Cargo.toml --sbf-out-dir target/deploy-testnet --features testnet` → **0**; no SBF frame overflow. Default oracle/venue IDLs regenerated, engine IDL unchanged. `anchor idl build -p eros_oracle -o idl/eros_oracle_testnet.json -- --features testnet` → **0**. Rebuilt sizes: oracle **1,161,944**, venue **300,592**, testnet oracle **1,226,336** bytes; engine unchanged at **1,723,520**.
  - Focused six-journey run → **101** only for the rent-invalid test setup described in B1 (11 tests passed); corrected group journey → **0**, 1 passed. `cargo fmt --all --check` initially → **1** for wrapping that setup, then → **0**, including after the final test consolidation.
  - `EROS_CU_WRITE=1 python3 scripts/oracle_cu.py`, then `python3 scripts/oracle_cu.py` → **0**. Each runs the affected default oracle/venue/keeper integration journeys (**28 passed**, one existing ignored local-validator exporter) and the testnet faucet (**1 passed**), covering all **50 instructions**. No separate duplicate oracle-suite run was added. The normal check enforces the refreshed per-instruction snapshot and transaction/headroom limits.
  - `cargo clippy -p eros-oracle -p eros-venue -p eros-oracle-tests -p eros-keeper-client --all-targets -- -D warnings` → **0**. `python3 solana/scripts/check_mapping.py` and `python3 solana/scripts/check_deltas.py` → **0**: **1,145** mapped items across 38 contracts; **36** deltas and **88** named tests, **83** present and **5** pending only for future checkpoints, including SD-31 at CP14. `python3 -m unittest solana/scripts/test_check_mapping.py solana/scripts/test_check_deltas.py` → **0**, **8 passed**. `git diff --check` → **0**.
- **CU:** largest transaction **111,791 → 114,615** (+2.53%; 91.81% below 1.4M). Instruction maxima: create_market **114,465**, assert_proposal **94,459**, propose_permissionless **88,155**, finalize_market **87,643**, venue assert_outcome **27,276**. The changed assertion ids also change PDA derivation work; close_dispute **15,015 → 17,952** and dispute_via_venue **43,867 → 47,064** exceeded their former +5% snapshots and were rebaselined from measurement. All limits remain unchanged, and B1/B2 require no budget exception. Keeper submissions max **1,013 bytes / 87,042 CU**; the engine snapshot is unchanged.
- **Checks completed before the owner narrowed scope:** R1 `forge build --sizes` and the CI-sized `forge test` command from TESTING → **0**, **931 passed / 17 skipped**; R2 `forge build && forge test` → **0**, **355 passed**. R3's four suites using `/private/tmp/eros-audit-reference/bin/python` (numpy 2.5.2) → **0**, **27 + 171 + 8 + 7** passed. R4 frontend tests/typecheck → **0**, **155 passed**. R6 vector export and Solidity kernel/book/engine sample checks → **0**; WASM build and tests → **0**, **6 passed**. The math-bench SBF rebuild → **0**, no frame overflow. These unchanged-component checks were not repeated after the scope change.
- **Parity / exclusions:** engine parity was not rerun because engine/harness source is unchanged and the owner excluded unaffected tests; the preceding audit's **12/12** remains historical evidence. No new full-workspace, engine-CU, memo-assertion, production DON or GitHub-CI pass is claimed. R12 is skipped: the live frontend imports none of these new Solana IDLs, and no deployment or running frontend input changed.
- **Real vs mock:** current oracle/venue SBF, SPL Token, Ed25519 and ALT programs execute in LiteSVM against deterministic keys; CRE transport uses the pinned official mock. No deployment or live production trust-policy verification was performed. SD-31's controller/delay verification is explicitly future CP14 work; SD-04 remains the owner's later production-policy decision.
- **Next:** stop for the owner's commit instruction. Branch reconciliation remains the owner's call.

### 2026-12-01 Codex — CP07 GitHub CI readiness
- **Did:** reviewed and retained the pending SBF job's `CARGO_PROFILE_DEV_DEBUG=0`, so all host Cargo calls use the same profile as `cu-check.sh`. Changed `oracle_cu.py` to stream compiler/test output while collecting CU measurements and preserving child failures. Per-instruction +5%, coverage, transaction and headroom checks remain intact. No program or test selection changes; no new SD.
- **Workflow:** the push trigger includes `port/solana-cp05-cp07`; default programs, testnet oracle and the pinned mock forwarder build before the affected tests; CI does not set `EROS_CU_WRITE`. Generated IDLs, snapshots and the mock-forwarder lockfile are tracked. The job retains its 40-minute timeout.
- **Affected checks only (command → exit):** evidence in `artifacts/port/CP07-ci-ready/logs/validation-summary.json`, including hashes of the validated workflow/script.
  - Temporary official `actionlint` v1.7.7, `actionlint .github/workflows/solana-port.yml` → **0**. YAML parsing, workflow requirements and `bash -n` on all 27 run blocks → **0**; these checks do not execute the unchanged suites.
  - Transient subprocess checks → **0**: output arrives before the child exits; child exit 23 propagates as 23; even with snapshot-write mode enabled, a failed child leaves the snapshot unchanged. With the transaction maximum fixed at 114,615, heartbeat 6,328 CU passes and 6,329 fails its own +5% bound.
  - `cd solana && CARGO_PROFILE_DEV_DEBUG=0 python3 scripts/oracle_cu.py` → **0**, **29 passed**, one intentional ignored local-validator exporter; all **50 instructions**, largest transaction **114,615 CU**. The snapshot is byte-identical before/after. No unrelated Rust, engine, parity, EVM or frontend suite was rerun.
  - `git diff --check` → **0**.
- **Hosted status:** `gh run view 46501610003 --repo xipharis/erosmarkets --json status,conclusion,headSha,url,jobs` → **0**, confirming the existing `4bcd6fe` run still has four passing jobs and the SBF job's oracle-linker failure. The profile change removes the duplicate debug/non-debug builds visible in that log; whether it resolves the hosted linker failure requires the next GitHub run. Local readiness checks pass, but no hosted pass of this uncommitted tree is claimed.
- **Commits / next:** none; nothing pushed or remotely rerun. Ready for the owner's commit instruction, followed by an authorized push and GitHub verification.

### 2026-12-01 Codex — CP07 re-audit addendum (N1–N4)
- **N1 — implemented; hosted verification pending:** the SBF job already sets `CARGO_PROFILE_DEV_DEBUG: "0"` once for every host Cargo call. Confirmed the prior run's warning, `Free space left: 85 MB`, immediately before the oracle linker failures in `github-actions-4bcd6fe-sbf.clean.log:2348`; this is direct disk-pressure evidence beyond the earlier profile-duplication diagnosis. R8 parity and the pricing-memo step remain enabled. No speculative runner deletion was added; extra cleanup will be considered only if the corrected hosted run still needs it. Both steps must actually pass on GitHub after an authorized commit/push; no such pass is claimed yet.
- **N2 — approved and implemented:** the owner approved keeping the shared Group: a CREATED market has no assertion YES lock. Governance `abandon_listing(market_id)` releases the listing commitment, resets the staged text, CPIs `close_created_market` as the registry and closes only the per-market `MarketCore`, `Resolution` and `Commitment`. All four closed accounts refund the original lister. The engine now permits only its registry to close a CREATED market. The existing listing journey covers create → abandon → create, group preservation, authority/account substitution refusals and atomic rollback for a live market; the existing bootstrap journey covers registry-only closure. SD-15/23 and generated MAPPING record the approved flow. Fresh validation follows below.
- **N3 — done:** reordered all SD sections numerically, with lettered variants immediately after their base. `check_deltas.py` now rejects unordered or duplicate headings; its parsing API is unchanged. One table-driven test in the existing guard test file covers valid base/suffix/numeric ordering, reversed numeric order, reversed suffix order and duplicates.
- **N4 — done:** SD-18 and TESTING R7 name `every_instruction_fits_and_matches_the_snapshot` as the test that runs all 55 mapped-event checks, and identify `every_mapped_event_is_emitted_by_some_workflow` as its helper. No event-check code changed.
- **Affected verification:** `python3 solana/scripts/check_deltas.py` → **1** on the unordered document, then **0** after reordering (36 deltas, 88 named tests, 83 present and five pending future checkpoints). `python3 -m unittest solana/scripts/test_check_deltas.py` → **0**, **3 passed**. Logs: `artifacts/port/CP07-addendum/logs/n3-*.log`. No unrelated suites rerun.
- **N2 regression and build results:** the updated bootstrap test first failed against the old engine (`expected Unauthorized, succeeded`, exit **101**). The first new build caught a missing mutable context (**1**); the first listing-test compile caught the closure's missing `[u8; 32]` parameter type (**101**). Both were corrected without changing assertions. Fresh `anchor build`, testnet oracle SBF build and testnet IDL generation then passed (**0**), with no stack-frame overflow. The focused listing and bootstrap regressions each passed (**1/1**, exit **0**). Default and testnet oracle IDLs include `abandon_listing`; engine and venue IDLs remain unchanged from the preceding audit. SBF sizes: engine **1,723,456**, oracle **1,188,688**, venue **300,592**, testnet oracle **1,254,184** bytes.
- **Final affected exit checks (all exit 0):** approved Codex test subagent; `CARGO_PROFILE_DEV_DEBUG=0`. Exact commands, logs and exits are in `artifacts/port/CP07-addendum/logs/n2-results.json`.
  - `EROS_CU_WRITE=1 python3 scripts/oracle_cu.py`, then `bash scripts/cu-check.sh`: **28 default oracle/venue/keeper tests + 1 testnet faucet**, one intentional ignored local-validator fixture; all **51 oracle/venue instructions**. The normal script also passes the engine snapshot/event-coverage test (**1/1**). Only the measured oracle snapshot was rewritten; the engine snapshot is unchanged.
  - `cargo test -p eros-engine-tests -- --skip every_instruction_fits_and_matches_the_snapshot`: **31 passed**; the snapshot test ran once in `cu-check.sh`.
  - `bash scripts/parity.sh`: **12/12 scenarios passed**, ten identical and two matching their documented divergences.
  - `cargo-build-sbf --tools-version v1.57 --manifest-path programs/eros-engine/Cargo.toml --sbf-out-dir target/deploy-memo -- --config 'profile.release.package.eros-risk.debug-assertions=true'`, then the same engine workflow command with `EROS_MEMO_SBF` pointing to that artifact: **31 passed**, no SBF frame overflow.
  - `cargo fmt --all --check`; `cargo clippy -p eros-engine -p eros-engine-tests -p eros-oracle -p eros-venue -p eros-oracle-tests -p eros-keeper-client --all-targets -- -D warnings`; mapping and delta guards; generated MAPPING equality; engine binding generation check and **4 binding tests**; independent TypeScript signature-vector check; `git diff --check`.
  - Final guards report **1,145 mapped items / 38 contracts**, **36 deltas / 89 named test references / 84 present / five pending future checkpoints**. SD-04's pre-existing production-policy approval remains pending. N3's **3 guard tests** passed above; unchanged mapping-parser tests were not rerun.
- **Final CU:** `abandon_listing` **34,252**; largest oracle transaction **114,615**; engine worst case (5 cancels + 3 crossing places with shared halvings) **1,242,890**, within the existing snapshot and 10% headroom requirement. The new live-refusal fixture's `[5; 32]` market text has canonical bump 248 versus 254 for ids 1/4: six extra address-derivation attempts cost exactly **9,000 CU**. Thus the refreshed staging maxima are `begin_listing_text` **19,238** and `stage_listing_chunk` **19,180** (previous maxima 10,238 and 10,235). Attribution uses the captured workflow logs, offline CLI PDA derivation and pinned Agave source; no extra suite or bound change. Evidence: `n2-listing-cu-evidence.md`. No B1/B2 budget exception is needed.
- **Scope / real vs mock:** only affected exit checks were rerun, following the owner's narrower testing instruction. Earlier R1/R2/R3/R6 passes above remain evidence for untouched EVM/reference code; no new full-workspace pass is claimed. Current SBF runs use LiteSVM, real SPL/Ed25519/ALT execution and the existing pinned official CRE mock. No new live CRE broadcast, deployment or hosted-CI pass is claimed; R12 remains inapplicable because the live frontend's inputs did not change.
- **Commits / next:** none; nothing pushed. All B items and N2–N4 are complete locally. N1's profile fix and local R8/memo checks pass; actual GitHub R8/memo verification remains pending the owner's commit/push authorization. No further code or bound approval is needed for this audit.

### 2026-12-01 Codex — CP07 audit commit authorized
- **Owner instruction:** commit the completed CP07 audit fixes as one commit.
- **Commit:** this commit contains B1–B9, N1's CI profile fix, N2's approved abandon flow, N3/N4, the cleanup, generated IDLs, measured oracle snapshot and updated records.
- **Verification:** all 222 source/IDL/snapshot hashes still match the final validation manifest. The passing affected exit results above remain valid; no implementation changed after validation. Only this status record changed, and the final whitespace check passed. No suites were repeated.
- **Next:** await push authorization, then verify GitHub R8 parity and pricing-memo steps. No push or remote run was requested with this commit.

### 2026-12-01 Codex — merge CP05–CP07 work into port/solana
- **Owner instruction:** merge `port/solana-cp05-cp07` into `port/solana` and continue there. `git fetch && git status` → **0**; the tree was clean at `b3238b1`. The target was current with its upstream at `0a2a8b0`; the branches had two target-only and sixteen feature-only commits, so this is a merge rather than a fast-forward.
- **Resolution:** kept the audited production programs, IDLs, generators and CU snapshots from `b3238b1`. The older `4acf10f` copies of `grow_book`, `roll_pages` and `backstop_fund` are superseded, preserving the approved bounds and removing duplicate definitions. Folded distinct old test coverage into `grow_book.rs` and `backstop_and_batch.rs`: exact rent, an old order filling after growth, backstop custody/token authority and insufficient funds, rollover with positions and the next epoch's time guard. Removed the three duplicate journeys and their unused helper file; existing account-substitution coverage retains the account/signer attacks.
- **Preserved from port/solana:** CP00–CP04 audit history, toolchain record, coverage property test, leveraged lifecycle test/trace, independent Python replay and its CI step. The merged workflow retains pipefail, stale-SBF cleanup, unified host debug settings, parity and memo assertions. STATUS now identifies `port/solana` as the active branch; no new SD or economic/bound change.
- **Verification:** approved Codex test subagent, `CARGO_PROFILE_DEV_DEBUG=0`; all targeted checks exited **0**. Exact commands and exits: `artifacts/port/merge-solana/logs/results.json`.
  - `git diff --exit-code b3238b1 --` the production programs, crate sources/manifests, Cargo/Anchor/toolchain configuration, IDLs, snapshots and generators → **0**. All five SBF hashes/sizes match the preceding validation manifest. No rebuild or repeated oracle/CU/parity/memo run was needed.
  - `cargo test -p eros-engine-tests --test grow_book --test backstop_and_batch` → **4 passed**; `cargo test -p eros-risk --test coverage_property --test leveraged_lifecycle` → **2 passed**. The retained fixtures and expectations were not rewritten.
  - `python3 solana/scripts/check_lifecycle_reference.py` → **1,671 values matched**. `cargo fmt --all --check`, scoped Clippy for `eros-engine-tests` and `eros-risk` with `--all-targets -- -D warnings`, actionlint on both workflows, engine bindings check, mapping/delta guards, generated MAPPING equality, working-tree and staged whitespace checks → **0**. No unaffected suite was repeated.
- **Commits / next:** the owner authorized this merge commit with parents `0a2a8b0` and `b3238b1`. Continue work on `port/solana`. No push was requested; hosted R8/memo confirmation remains pending an authorized push.

### 2026-12-01 Codex — CP08 native markets, integration and exit evidence
- **Status:** **blocked on R12**, uncommitted on `port/solana` at `aae5b0e`. The clean preflight and upstream check passed before this work. S1–S4 are implemented; S5 is deferred to CP12 by the owner. Fresh real-SBF LiteSVM tests, all four real-validator lifecycles and the standing automated suites pass. R12 is not a clean pass because of an existing EVM ticker hydration error and stale live data. The prepared ticker fix is not applied without the owner's exception to the read-only EVM-path rule.
- **Did / ownership:** Astra subagents worked on separate files; the lead integrated shared definitions, oracle dispatch, fixtures, lifecycle, CU, IDLs and documentation. The dedicated test runner executed builds and standing suites; implementation agents ran only their own package tests.
  - **S1, vault:** `solana/programs/eros-native/src/vault.rs` and `solana/tests/native-tests/tests/vault_workflows.rs`: canonical six-decimal SPL complete-set custody, eight binding checks, split/merge, issuance close, resolution sync and combined-floor redemption. The configured 1e30 cap is retained alongside SPL u64 limits. Holder burns forfeit claims; donations and excess backing stay locked. The property workflow uses 12 reproducible cases (seed 803034), covering random split/merge/token transfer/burn/donation/redeem sequences and both liability invariants. The adversarial table covers amounts, cap, binding, resolution state, decimals, mints, authorities, foreign vaults and duplicate accounts.
  - **S2, spot/oracle:** native `anchor.rs`, `factory.rs` and the oracle spot branch in `lifecycle.rs`: registry-only canonical factory; governance/upgrade-authority initialization and one-time DEX registration; halt at scheduled T; YES/NO/INVALID finality; exact Keccak ABI halt snapshot; fixed INVALID 0.5. The oracle chooses the spot anchor or perp engine from the authenticated listing. Existing perp account order remains intact; spot uses checked optional-account sentinels. Factory initialization accepts pre-funded PDAs and has no global id counter.
  - **S3, book/index:** `solana/crates/eros-dex/`, native `index_guard.rs` and `support/substitution.rs`: pinned OpenBook layouts with borrowed integer reads, full 1,024-node sides, EVM impact-VWAP/depth/freshness policy, canonical rules hash and unchanged signed engine observations. One shared archived devnet vector is decoded by Rust and TS. The native lifecycle's IDL-driven substitution table executes **259 cases across all 15 instructions**, including genuine oracle CPI dispatch and malformed DEX configuration. The synthetic crossed input combines genuine book sides from different fills; it does not claim a real matching engine can leave a resting crossed book.
  - **S4, services:** new `packages/pricefeed/src/native/dex*.ts`, `packages/pricefeed/scripts/native-spot/solana-ops.ts`, `scripts/native-market/solana-ops.sh`, the native DEX package test, `frontend/src/server/dex-trades.ts` and `frontend/src/app/api/dex-trades/[engine]/route.ts`. Exact SDK/dependency pins; publisher, FOK arbitrage, breaker, quotes, keeper, creation/registration and fill-history paths. A read-only real-validator smoke matches the CLI rules hash to the engine listing and serves the actual 1,000-lot YES buy at tick 510 through the route (HTTP 200). It distinguishes execution evidence from a later consume-event transaction. Correction from the CP08 deep audit: those package tests covered packet encoding/plans, not signed service CLI writes; live write coverage is recorded in the later audit entry.
  - **S5:** deferred to CP12 after CP09's chain adapter/generated SDKs. The existing spot component/config/libs and Kuru route/server remain unchanged.
  - **Lead/shared:** native `lib.rs`, `state.rs`, `errors.rs`, `events.rs`, manifests/lockfiles, oracle `assertions.rs`/`listing.rs`, shared test support, lifecycle/perp/DEX fixtures, Python payout vectors, `fetch_dex.sh`, `native-validator.sh`, RPC transport, native IDL and refreshed oracle IDLs, native CU collector/snapshot, mapping generator, CI and these records. S4 implemented the Node validator driver under lead ownership assignment. The CI change adds the pinned DEX fetch and native workflows/CU; no hosted run of this uncommitted tree is claimed.
- **Native workflow evidence:** `cargo test -p eros-native-tests` → **0**, **4/4**: `native_lifecycle_yes_and_invalid`, `thin_or_crossed_dex_book_is_refused_by_guards`, `vault_binding_and_token_substitutions`, `vault_solvency_under_churn`. The lifecycle covers YES and INVALID for linked perp and spot-only listings, real maker split/quotes and taker fills, signed guarded index samples, a real perp trade, oracle settlement and exact token redemption. Python-reference perp payouts are 105,000/95,000 atoms for YES and 100,000 each for INVALID; the one-atom mixed-claim floor case leaves one collateral atom locked. Native anchor host coverage and the DEX crate add **1 + 2** tests in R5. Native event CPI/account substitutions and all instruction CU measurements come from these existing journeys, without duplicate CU tests.
- **Real local validator:** `cd solana && CARGO_PROFILE_DEV_DEBUG=0 CARGO_TARGET_DIR="$PWD/target/cp08-validator-host" bash scripts/native-validator.sh` → **0** (L8), **one test / four lifecycle cases**, 728.86 seconds. YES linked/spot-only and INVALID linked/spot-only passed with **85 / 60 / 81 / 57 = 283** confirmed program transactions, plus 48 local funding receipts, eight redemptions and four perp claims. All eight time advances preserved the observed account hashes; all ledgers closed and were removed. The aggregate receipt/signature/Clock/digest manifest is `artifacts/port/CP08/runner/native-validator-results.json`. The same Rust workflow sends actual signed transactions to isolated Agave 4.1.2 ledgers, loading the hash-pinned OpenBook executable and fresh Eros SBFs. Assertions read RPC-refreshed accounts, logs and return data; no completed-state import or mock DEX is used. Original program deadlines remain enforced. The driver snapshots a finalized root, restarts the same ledger with `--warp-slot`, verifies unchanged genesis/account hashes and checks actual Clock; repeated warps wait for a later ordinary full snapshot. Clock can overshoot, and the test uses the measured time rather than pretending it equals the requested time. Receipt logs live in `artifacts/port/CP08/runner/eros-cp08-validator-*/`. The 259 negative substitution cases use LiteSVM simulation, including against RPC-synchronized state during this run; they are not additional sent RPC transactions.
- **Tests / standing suite (command → exit code):** all exact runner commands, working directories, exits, counts and logs—including failed intermediate attempts—are in the local ignored `artifacts/port/CP08/commands.md` and its source `runner/commands.json`. Shell PATH prepends the pinned Cargo/Agave bins; Rust host commands use `CARGO_PROFILE_DEV_DEBUG=0`. The AVM wrapper's cargo proxy failed; the actual pinned CLI at `$HOME/.avm/bin/anchor-1.2.2` was used successfully.
  - **R1:** `cd contracts && forge build --sizes && FOUNDRY_PROFILE=ci FOUNDRY_FUZZ_RUNS=256 FOUNDRY_INVARIANT_RUNS=16 FOUNDRY_INVARIANT_DEPTH=32 forge test` → **0**, **931 passed / 17 skipped**.
  - **R2:** `cd oracle && forge build && forge test` → **0**, **355 passed**.
  - **R3:** with `/private/tmp/eros-audit-reference/bin` prepended to PATH (numpy 2.5.2), `python3 -m unittest discover -s reference/tests/a -p 'test_a00[!2].py' && for d in b audit integration; do python3 -m unittest discover -s reference/tests/$d -p 'test_*.py' || exit 1; done` → **0**, **27 + 171 + 8 + 7 = 213 passed**. The initial system-Python run → **1**, missing numpy; no assertion changed.
  - **R4:** `npm test --prefix frontend && npm run typecheck --prefix frontend` → **0**, **155 passed**, after the new route/server additions.
  - **R5:** `cd solana && cargo-build-sbf --tools-version v1.57 --manifest-path tests/math-bench/Cargo.toml` → **0**; `cargo test --workspace` → **0**, **208 passed / one intentional pre-existing ignored exporter**. Final full workspace run after the lint fixes passes with the same counts. `cargo fmt --all --check` and `cargo clippy --workspace --all-targets -- -D warnings` → **0**.
  - **R6 / R6c:** `python3 solana/scripts/export_math_vectors.py --check`; `python3 solana/scripts/sample_solidity_kernel.py --check && python3 solana/scripts/sample_solidity_book.py --check && python3 solana/scripts/sample_solidity_engine.py --check`; `cd solana && cargo test -p eros-math`; `sh solana/clients/preview-math/build.sh && npm test --prefix solana/clients/preview-math` → **0** each; **28 Rust math + 6 WASM tests**.
  - **R7:** `cd solana && "$HOME/.avm/bin/anchor-1.2.2" build -p eros_engine`; `diff <(python3 -m json.tool target/idl/eros_engine.json) <(python3 -m json.tool idl/eros_engine.json)`; `cargo test -p eros-engine-tests` → **0**, **32 passed**. `python3 solana/scripts/gen_engine_bindings.py --check && python3 -m unittest solana/scripts/test_gen_engine_bindings.py` → **0**, **4 binding tests**. Engine source, generated IDL and CU snapshot are unchanged.
  - **R8:** `bash solana/scripts/parity.sh` → **0**, **12/12**, ten identical and two approved divergences.
  - **R9:** from `solana/`, `"$HOME/.avm/bin/anchor-1.2.2" build`; `cargo-build-sbf --tools-version v1.57 --manifest-path programs/eros-oracle/Cargo.toml --sbf-out-dir target/deploy-testnet --features testnet`; `bash scripts/cre/build-forwarder.sh`; `cargo test -p eros-oracle-tests`; `cargo test -p eros-oracle-tests --features testnet --test faucet_journey`; `node scripts/oracle_sig_vectors.ts --check`; `bash scripts/cu-check.sh` → **0** each. **28 oracle tests + one testnet faucet**, one intentional ignored local exporter. Default/testnet oracle and native IDLs match the fresh builds. All **17 SBF build logs**, including Phase A, were scanned; **zero** “overflows the maximum allowed frame space” matches. All seven measured program artifacts remained byte-identical after the final lint-only rebuild and were newer than their sources.
  - **R9b / S4:** `bash solana/scripts/fetch_dex.sh`; `python3 solana/scripts/native_vectors.py --check`; `cd solana && cargo test -p eros-native-tests`; `python3 scripts/oracle_cu.py --native` → **0** each. `npm run typecheck --prefix packages/pricefeed` and, from that package, `npm run build && node --test --test-isolation=none --test-reporter=tap dist/test/native-dex.test.js` → **0**, **3 passed**. This package-cwd result did not reproduce CI: the root-cwd command failed at 7c7c7d6 because the fixture path was cwd-relative (audit H1). The full pricefeed package run on macOS → **1**: with canonical TMPDIR, **532/540 pass**, eight existing Linux-only supervisor cases (41–47, 49) reject Darwin. The initial noncanonical `/var` temporary path also caused existing private-directory checks to fail (457/540); the detailed logs retain both results. No EVM service test was weakened or skipped.
  - **R14:** `python3 solana/scripts/check_mapping.py && python3 -m unittest solana/scripts/test_check_mapping.py solana/scripts/test_check_deltas.py && python3 solana/scripts/check_deltas.py` → **0** on the final records: **1,145 mapped items / 38 contracts / 9 guard tests / 42 deltas / 105 named checks**, 102 present and three pending only for CP09/CP11/CP14. Regenerated MAPPING is byte-identical.
  - **CI syntax:** `go run github.com/rhysd/actionlint/cmd/actionlint@v1.7.7 .github/workflows/solana-port.yml` → **0**. `git diff --check HEAD` and the frozen EVM/engine/IDL/CU comparisons → **0** on the final implementation; ignored DEX/keypair checks and all seven SBF freshness checks → **0**.
- **CU:** the reviewed native snapshot covers **15 native instructions + 4 oracle spot paths**, all rechecked within +5%; the full per-instruction table is in [`CAPACITY.md`](CAPACITY.md#native-complete-sets-and-openbook-cp08). Largest native-suite transaction **130,870 CU**, **90.65% headroom**. The frozen engine's **103/103** measurements match exactly, worst **1,242,890 CU** (**11.22% headroom**). All **51** existing oracle/venue instruction measurements stay within +5%, largest transaction **114,644 CU** against 114,615 baseline. Only the new native snapshot was written after review; engine/oracle baselines were not refreshed.
- **R12 / browser:** `browser-skill` at `/Users/phantomxsd/.claude/skills/browser-skill/SKILL.md`; extension connected and doctor passed. Journey A visited Home, Markets, the live Monad testnet terminal, Docs, Resolution and Portfolio. All rendered; OI/book data and resolution record were observed. **Not a clean pass:** one React hydration error in untouched `frontend/src/components/landing.tsx:212` (server “Block …”, cached client “Block 84,211,403”), plus stale/pending chart/liquidity data and the connection-interrupted banner. Screenshots, console/network capture and exact limitations are in `artifacts/port/CP08/browser/`. The proposed patch is reviewable there but unapplied. Journeys B and C step 3 remain **unverified (no wallet / pre-CP12)**; no browser transaction was sent. The temporary frontend server and browser session were closed.
- **Intermediate failures / corrections:** retained in the command ledger. Native build found an unsuffixed u64 constant; the first binding fixture was still CREATED instead of LIVE; pre-funded one-lamport setup violated rent; fresh lifecycle runs exposed the index sample timing/1x listing setup. These fixtures were corrected against unchanged EVM/engine requirements. Final lint fixes preserve program semantics and produced identical SBF hashes. Early validator attempts failed on lost state without a rooted snapshot, a pre-warped snapshot's tower, the synthetic warp bank's default leader, and wall-clock-clamped Unix time; none counts as a pass. The working transport uses ordinary rooted snapshots and verified Clock advances. A read-only route smoke during validator restart returned 503, then the stable real route returned 200 with the actual fill.
- **Standing suite:** EVM **pass** · reference **pass** · Rust **pass** · browser **not clean / existing EVM error, scope exception pending**. Hosted CI and production/devnet deployment are unverified; they were not requested. The full unrelated pricefeed suite has the documented macOS platform failures above.
- **Real vs mock:** native/engine/oracle/venue, SPL Token, Ed25519 and OpenBook are real SBF execution. The OpenBook executable is the ignored, SHA-256-pinned devnet dump, never a mock. Shared devnet book data is archival and expired; healthy books/fills are created by the real DEX. Vault property/adversarial fixtures can deliberately edit engine state to reach invalid prices and binding failures; the main lifecycle uses actual oracle instructions. Existing CP07 CRE tests retain the pinned official simulation forwarder; no new production DON result is claimed. All signing keys are disposable test keys; no keypair or DEX binary is added to tracked files.
- **Spec deltas added/changed:** SD-12 (DEX evidence/choice/runtime), SD-13 (native permit replacement test), SD-17 (native classic SPL constraints), new **SD-32** signed index policy/hash, **SD-33** SPL u64 limits, **SD-34** self-burn/donation liability, **SD-35** governance initialization, **SD-36** native enforcement/ABI/event adaptations, **SD-37** approved local DEX fee/lot/layout policy. S5 deferral and all owner approvals are recorded above. No new payout, rounding, engine change or reduced bound.
- **Commits:** none. No push, public-devnet spending, or binary commit.
- **Open questions / blocked on:** only the existing EVM ticker scope exception is currently pending; public-devnet spending and DEX-binary commit remain unauthorized and are not needed for local completion. No new fee, bound, payout, rounding or engine decision is requested.
- **Next turn:** apply and test the prepared ticker fix only if the owner approves the scope exception, then rerun R4 and R12 Journey A. The current CP08 result remains blocked rather than declaring a clean browser pass. No commit or push without the owner’s instruction.

### 2026-12-01 Codex — CP08 approved ticker fix verified
- **Did:** applied exactly the owner-approved `artifacts/port/CP08/browser/ticker-hydration.patch` to `frontend/src/components/landing.tsx`. The first client render now uses the same placeholders as the server; existing live queries populate the ticker after mount. This is the owner's narrow exception to the EVM frontend read-only rule, not a Solana economic deviation.
- **Tests (command → exit code):** dedicated Astra test runner: `npm test --prefix frontend && npm run typecheck --prefix frontend` → **0**, **155 passed**, zero failed/skipped; TypeScript → **0**. Logs and exact results: `artifacts/port/CP08/runner/ticker-r4.log` and `ticker-fix-results.json`. Native/Solana/EVM-contract code did not change; earlier real-DEX, CU, parity and standing-suite results remain valid and were not repeated.
- **Browser:** BrowserSkill Journey A visited Home, Markets, the native-index perp terminal, its liquidity panel, Docs, Resolution, Portfolio and returned to Home with cached data. All six pages rendered; the final capture has **37 console entries, zero errors**, including no hydration error. Capture/screenshots: `artifacts/port/CP08/browser/ticker-fix/`. Browser session closed; the owned dev server stopped cleanly (exit **0**). No wallet or transaction was used.
- **Existing environment limitation:** market reads still showed RPC-lag/stale-data warnings. Direct public RPC reads succeeded without credentials; the existing frontend read pool then received **HTTP 429, Rate limit exceeded**, during its canonical block check and surfaced `RPC_POOL_UNAVAILABLE`. This is a pre-existing EVM public-RPC limitation, not the ticker fix or a Solana test failure. It remains **unverified** for R12's live-data portion; do not call the whole browser journey a clean pass. Missing Privy configuration separately explains the unavailable login/wallet. No keys are needed merely to start the app or use a working public read endpoint.
- **Scope clarified with owner:** CP08's native programs, DEX and new services use Solana. The retained browser uses Monad until the already-approved S5 deferral ends at CP12, after CP09 adapters/SDKs. This browser run checks the approved ticker fix and legacy regression, not Solana UI wiring. No further Monad implementation work was added.
- **Standing suite:** affected frontend tests/typecheck **pass**; browser hydration/console **pass**, live RPC data **unverified (pre-existing HTTP 429)**; B and C step 3 **unverified (no wallet / pre-CP12)**. Earlier native implementation, real-validator four-case lifecycle, CU and parity **pass**.
- **Real vs mock:** browser reads actual Monad testnet through the existing proxy; no mocked responses or changed read-pool bounds. Prior CP08 real Solana/OpenBook evidence is unchanged.
- **Spec deltas added/changed:** none for this UI hydration correction; prior SD-12/13/17 and SD-32–37 remain current.
- **Commits:** none; no push, devnet spending or binary commit.
- **Open questions / next:** no ticker approval remains outstanding. The requested fix is complete. R12 live-data verification needs a public-RPC window or configured read endpoint that does not throttle the existing checks; this environmental limitation is recorded separately from completed native work.

### 2026-12-01 Codex — CP08 owner-requested commit
- **Did:** prepared the CP08 implementation and approved ticker fix for the owner's requested commit; retained the R12 live-data limitation and S5 deferral above.
- **Commits:** this commit; no push. The DEX executable, test keypairs and local evidence artifacts remain ignored.
- **Tests (command → exit code):** final `git diff --check` → **0**. No program or frontend changes after the successful checks recorded above; only this status bookkeeping changed.
- **Standing suite:** EVM **pass** · reference **pass** · Rust **pass** · browser hydration/console **pass**, live data **unverified (pre-existing public RPC HTTP 429)**.
- **Real vs mock:** actual OpenBook/Eros SBF execution in LiteSVM and the local validator; existing evidence unchanged.
- **Spec deltas added/changed:** SD-12/13/17 and SD-32–37 included in this commit; no additional deviation.
- **Open questions / next:** R12 live-data verification remains limited by the existing public endpoint; Solana UI wiring stays deferred to CP12. No new owner decision is needed for this commit.

### 2026-12-01 Claude — deep-audit fixes (H1, H2, M1–M7) on `port/solana`
- **Did:**
  - **H1:** `eros-venue` records the token account that funded each bond (`asserter_token`, `disputer_token`); the payer is the asserter or disputer, and `try_settle` pays only the winner's recorded account (SD-11a). The oracle CPIs drop the `asserter`/`disputer` arguments. `a_watchdog_dispute_left_unanswered_ends_in_void_with_a_stuck_bond` now refuses a stray treasury-owned account before paying the canonical one.
  - **H2:** no code change, as the owner decided: SD-05a records the ≈4.19M lifetime resting-order cap per book, why it exists, and widening the generation into the spare id bits as a required pre-mainnet item; CAPACITY notes it. `retired_generation_slot_is_never_reissued` now exhausts every generation of a two-slot book and asserts `BookFull`.
  - **M1:** `initialize_global` refuses a collateral mint without 6 decimals (`BadUnits`, as the EVM vault); one refusal case in `globals_bind_only_through_the_upgrade_authority`.
  - **M2:** MAPPING event and field rows fixed through `gen_mapping.py` rules (merged `BondBooked`/`RewardPaid`, venue `Assertion*` events, `AllOrdersCancelled`, `OrderAmendedDown` never emitted on EVM, OracleConfig/VenueConfig fields, `Commitment.amount`); `check_mapping.py` now checks every mapped program event against the IDL and that every IDL instruction is named; a Solana-only instruction table in the overview; SD-18 records the merges, `BackstopFunded`/`BookGrown` and `backstop_fund`'s stricter checks, and its D1 approval.
  - **M3:** `use_recovery`/`recovery_enabled` become layout padding (`reserved`; removing them breaks the Pod layout), `init_storage` loses its `recovery` argument, `settlement.rs` checks `recovery_required` alone, and `ledger::recovery_atoms` is deleted. Bindings unchanged (`gen_engine_bindings.py --check`).
  - **M4:** `sweeps_32` now has the maximum 256 reserve holders: `finish_preparation (256 reserve holders)` = 91,975 CU.
  - **M5:** `liquidation_cascade_thin_book` pins all 14 liquidate returns (values from the EVM run; the opposite-side pair is already covered by `raised_work_bounds`); fuzz keeps only live ids (checked against the book) and requires a success for every action kind; the memo CI step runs every journey and skips only the CU comparison; the SD-18 (b) replay also runs the leveraged batch at its SD-03e bounds (153 events).
  - **M6:** one leveraged rollover page costs up to 885,932 CU, so the 4-page bound could exceed 1.4M. A CU-budget early stop was tried and backed out: `sol_remaining_compute_units` is feature-gated and not active on mainnet or in LiteSVM's mainnet set. `MAX_ROLL_PAGES` = 1 at the owner's choice; one leveraged page per call measures 900,680 CU.
  - **M7:** CP07 row (hosted run 46514503745 passed R8 and memo), CI trigger for `port/solana-cp05-cp07` removed, SPEC_DELTAS oracle figures, CAPACITY's 16,384 approval, `check_deltas.py` reads only the checkpoint table and counts only real tests (SD-03a now names its test), TESTING says the deep run is manual until merge, stale CU and page comments fixed. SD-12 was already approved in CP08.
  - Not in scope of this pass: the audit's Low, dead-code and test de-duplication items.
- **Commits:** this commit.
- **Tests (command → exit code):** toolchain PATH as in TESTING.md; `CARGO_PROFILE_DEV_DEBUG=0`.
  - `anchor build` → 0; IDL diffs for engine/oracle/venue/native → 0 (engine and venue IDLs regenerated); testnet oracle SBF, CRE forwarder and math-bench builds → 0; 0 frame-overflow lines in every SBF and memo build log.
  - `cargo test --workspace --no-fail-fast` → 0, 208 passed / 1 ignored; `cargo test -p eros-oracle-tests --features testnet --test faucet_journey` → 0; `cargo fmt --all --check` → 0; `cargo clippy --workspace --all-targets -- -D warnings` → 0 (after a clone-on-copy and a formatting fix found by the first rerun).
  - `bash scripts/cu-check.sh` → 0: engine worst cases 1,242,890 (batch), 1,227,904 (place_order), 1,175,835 (liquidate); oracle 51 instructions, largest 114,644; native 19 instructions, largest 130,870.
  - Memo build + `EROS_MEMO_SBF=… cargo test -p eros-engine-tests` → 0, 32 passed (all CU journeys included).
  - Fuzz per action (succeeded/refused, 3 seeds): batch 36/0, cancel 21/0, cancel_all 34/0, deposit+allocate 23/2, floor_sweep 4/12, liquidate 42/0, place 170/10, release 26/12, withdraw 6/9.
  - `bash solana/scripts/parity.sh` → 0, 12/12. R14 guards → 0 (44 deltas, 106 named tests, 3 pending for CP09/CP11/CP14). R6 checks → 0; R6c → 0, 6 passed; R3 (numpy venv) → 0, 27 + 171 + 8 + 7.
  - R1 `forge test` (CI fuzz) → 0, 931 passed / 17 skipped; R2 → 0, 355 passed. **A5 deep run:** `cd contracts && FOUNDRY_PROFILE=ci forge test` → 0, 931 passed / 17 skipped (333 s); `cd oracle && FOUNDRY_PROFILE=ci forge test` → 0, 355 passed (98 s).
- **Standing suite:** EVM pass · reference pass · Rust pass · browser skipped (R12: no frontend, SDK or deployed-program change the browser reads; the frontend does not import the Solana IDLs until CP12). R4 skipped for the same reason. The native local-validator run (L8) was not rerun.
- **Real vs mock:** real SBF programs in LiteSVM (engine, oracle, venue, native with the pinned OpenBook executable); real Foundry EVM.
- **Spec deltas added/changed:** SD-03a, SD-03d, SD-05a (new), SD-11a (new), SD-18.
- **Open questions / blocked on:** none. The owner approved one page per call for SD-03d (2026-12-01).

### 2026-12-01 Codex — CP08 deep-audit fixes
- **Scope:** started with `git fetch && git status` → **0**, clean `port/solana` at `174c797` above CP08 `7c7c7d6`. Preserved that commit's earlier H1/H2/M1–M7 fixes. No commit, push, public deployment or public-network spending.
- **Owner decisions:** M2 ignores out-of-domain levels beyond the impact quantity; L10 permits 100 transactions per refresh; M4 uses full-history LiteSVM capture plus the genuine validator fallback. M1 uses a local build of the exact pinned official OpenBook source, preserving FillOrKill (SD-12). Sonnet performed H1 and small edits, then reached its usage limit; the owner authorized the Codex validation subagent for the remaining suite.

| Audit item | Outcome / evidence |
|---|---|
| H1 | **Done.** Fixtures resolve from the compiled module URL; repository-root pricefeed build and native tests pass. Corrected the original cwd-dependent pass record. |
| M1 | **Done, owner approved source-build fixture.** The compiled, type-checked CLI runs real split/quote/cancel/FOK-arbitrage/crank/publish/keeper transactions in the private validator. Both submitted publisher packets equal Rust's 280-byte preparation on unchanged finalized DEX accounts; the actual frontend history returns both fills with execution/recording receipts. The old devnet executable rejects FillOrKill with Anchor 102; the approved exact upstream-source build supports it. All four lifecycles pass. |
| M2 | **Done, owner approved.** Rust and TS ignore an out-of-domain level only after valid impact depth is complete, omit its depth, and still validate the full structure. One shared fixture covers both sides of that boundary; source-rules domain v2 commits the changed policy (SD-32). |
| M3 | **Done.** Every substitution and vault refusal compares the exact first Anchor/native/SPL/runtime error; no `is_err()` acceptance remains. The table exercises **264 cases / 15 native instructions**. |
| M4 | **Done, owner approved.** Real 520/540 book gives 0.53. Python Fraction payouts are **100,300/99,700** for linked INVALID; the complete 24-hour LiteSVM history captures 0.53 and the spot anchor remains 0.5. The short validator history deliberately uses the independent **100,000/100,000** fallback vector. |
| M5 | **Done.** Removed overlapping vault account substitutions and delegate setup; retained binding, amount, decimals, cap, finality and distinct recipient cases. Existing test names stay unchanged. |
| L1 | **Done.** Rust registration and TS policy reject nonzero market expiry; existing configuration tables cover it; SD-37 updated. |
| L2 | **Done.** Pinned upstream `tif_from_expiry` confirms the u16 clamp. Spot quotes pass expiry 0; real validator leaves have zero TIF. |
| L3 | **Done.** Nonzero spot `book_capacity` is forwarded as nonempty `engine_init`, reaching BadListing(4); one refusal row. |
| L4 | **Done.** Allow-list validation precedes the trailing native event account check; missing-provider row preserves BadAllowList. Removed redundant PDA derivation; SD-36/MAPPING updated. |
| L5 | **Done.** Oracle listing hash is computed only in the perp branch; SD-36 records the omitted separate spot handshake. |
| L6 | **Done.** Existing 12-case solvency property now performs a real OpenBook place/fill/consume/settle operation, with independent 1,000-YES/500-collateral accounting. Remaining fractional SPL transfers are labeled accurately. |
| L7 | **Done.** Existing tables cover ScheduledHaltNotYet and ZeroAddress. |
| L8 | **Done.** Guard table asserts thin, CrossedBook, ExcessiveSpread and one-sided summary reasons. |
| L9 | **Done.** R9b lists the native IDL diff and root-cwd pricefeed test; exact commands and results are below. |
| L10 | **Done, owner approved.** Refresh consumes at most 100 signature rows/transactions; persistent cursors and deduplication keep partial fills after RPC errors, retry the failed row, and expose incomplete history. One case in the existing frontend file covers budget, retry, an advancing finalized head and eventual completion without duplicate fills. |
| L11 | **Done (documentation).** SD-36 records both outcome accounts are required even for a zero requested amount. |
| L12 | **Done (documentation).** SD-32 records the omitted evidence hash and durable production packet journal. |
| L13 | **Done.** Existing vault journey serializes actual oracle MarketCore and compares all five CoreBinding fields after prefix decoding. |
| Records / mapping / IDLs | **Done.** SD-36 records listing-time checks, canonical resolution signer and factory whitelist. Generated MAPPING fixes both spot views, native errors 6020/6021 and DEX registration. Oracle comments/default+testnet IDLs cover the native anchor. CP12 task 7 explicitly owns deferred spot place/cancel work. |
| OpenBook pin / shared packet | **Done.** Existing Rust test compares program ID to the pin; TS checks the SDK IDL hash after restoring upstream account-name casing. A shared independently packed **280-byte nonzero-price** vector is checked in both languages. Corrected the hardcoded-ID comment and narrowed SD-12's prior compatibility claim to exercised instructions. |
| Dead code | **Done except conditional allowance removal skipped.** Unexported unused TS public types, removed redundant oracle spot checks and the repeated listing PDA derivation. Removing native support's `allow(dead_code)` produced 27 vault-workflow and 35 index-guard warnings from selectively shared helpers; retained it to keep `clippy -D warnings` clean. |

- **Validation:** commands use the pinned Cargo/Agave/Foundry tools and `CARGO_PROFILE_DEV_DEBUG=0`; `node` is the pinned pricefeed Node 24.21.0. Full command receipts remain locally under `artifacts/port/CP08-audit/validation/`, but required results are recorded here rather than linked to ignored files.
  - **R1:** `cd contracts && forge build --sizes && FOUNDRY_PROFILE=ci FOUNDRY_FUZZ_RUNS=256 FOUNDRY_INVARIANT_RUNS=16 FOUNDRY_INVARIANT_DEPTH=32 forge test` → **0**, **931 passed / 17 skipped**.
  - **R2:** `cd oracle && forge build && forge test` → **0**, **355 passed**.
  - **R3:** `/private/tmp/eros-audit-reference/bin` prepended to PATH, `python3 -m unittest discover -s reference/tests/a -p 'test_a00[!2].py' && for d in b audit integration; do python3 -m unittest discover -s reference/tests/$d -p 'test_*.py' || exit 1; done` → **0**, **213 passed** (27 + 171 + 8 + 7). Initial system Python → **1**, missing numpy.
  - **R4:** `npm test --prefix frontend && npm run typecheck --prefix frontend` → **0**, **156 passed** and typecheck clean.
  - **Builds / IDLs:** from `solana/`, `$HOME/.avm/bin/anchor-1.2.2 build`; `cargo-build-sbf --tools-version v1.57 --manifest-path tests/math-bench/Cargo.toml`; `cargo-build-sbf --tools-version v1.57 --manifest-path programs/eros-oracle/Cargo.toml --sbf-out-dir target/deploy-testnet --features testnet`; `bash scripts/cre/build-forwarder.sh`; `$HOME/.avm/bin/anchor-1.2.2 idl build -p eros_oracle -o target/idl/eros_oracle_testnet.json -- --features testnet` → **0** each. All SBF logs scanned: **zero frame overflows**. `diff <(python3 -m json.tool target/idl/eros_native.json) <(python3 -m json.tool idl/eros_native.json)` → **0**; the same diff for engine, oracle, testnet oracle and venue → **0**. Oracle IDL changes are documentation only; engine/native/venue wire contracts are unchanged.
  - **R5 / lint:** `cargo test --workspace --no-fail-fast` → **0** in isolation, **208 passed / 1 intentional ignored**, all doctests clean. An earlier concurrent run also passed the 208 tests but exited **101** at an eros_native doctest dependency lookup while Cargo feature builds shared outputs; no test assertion changed. `cargo fmt --all --check` and `cargo clippy --workspace --all-targets -- -D warnings` → **0**.
  - **R6:** `python3 solana/scripts/export_math_vectors.py --check && cargo test --manifest-path solana/Cargo.toml -p eros-math && python3 solana/scripts/sample_solidity_kernel.py --check && python3 solana/scripts/sample_solidity_book.py --check && python3 solana/scripts/sample_solidity_engine.py --check` → **0**, **28 math tests**. **R6c:** `sh solana/clients/preview-math/build.sh && npm test --prefix solana/clients/preview-math` → **0**, **6 passed**.
  - **R7 bindings:** `python3 solana/scripts/gen_engine_bindings.py --check && python3 -m unittest solana/scripts/test_gen_engine_bindings.py` → **0**, **4 passed**. From `solana/`, `cargo-build-sbf --tools-version v1.57 --manifest-path programs/eros-engine/Cargo.toml --sbf-out-dir target/deploy-memo -- --config 'profile.release.package.eros-risk.debug-assertions=true'`, then `EROS_MEMO_SBF="$PWD/target/deploy-memo/eros_engine.so" cargo test -p eros-engine-tests` → **0** each, **32 passed**, including all CU journeys.
  - **R8:** `bash solana/scripts/parity.sh` → **0**, **12/12** (10 identical, two documented divergences).
  - **R9 / CU:** from `solana/`, `cargo test -p eros-oracle-tests --features testnet --test faucet_journey && node scripts/oracle_sig_vectors.ts --check` → **0**, faucet **1/1**. `bash scripts/cu-check.sh` → **0**: all **51 oracle/venue instructions** and **19 native/spot paths** measured, engine snapshot checked. No `EROS_CU_WRITE` or baseline change.
  - **R9b package:** from the **repository root**, `npm run build --prefix packages/pricefeed && node --test packages/pricefeed/dist/test/native-dex.test.js` → **0**, **3/3**, including a rerun with the approved source pin. From `solana/`, `bash scripts/fetch_dex.sh` → **0** (approved source-build hash verified), and `python3 scripts/native_vectors.py --check` → **0**. `cargo test -p eros-native-tests -p eros-dex --no-fail-fast -- --nocapture` → **0** with the new executable: native journeys **4/4**, DEX tests **2/2**; native anchor **1/1** also passes in the workspace. `python3 scripts/oracle_cu.py --native` → **0** after the source-fixture switch, with the same 19 measurements and no snapshot write.
  - **Private validator:** `cd solana && CARGO_PROFILE_DEV_DEBUG=0 bash scripts/native-validator.sh` → **0**, **one test / four lifecycle cases**, **965.69 seconds** (Rust test 961.97 seconds). Linked YES / spot YES / linked INVALID / spot INVALID record **96 / 60 / 80 / 57 = 293 direct program sends**, **50 local SOL-airdrop receipts** and **20 service transaction receipts** (18 CLI writes plus two fixture collateral-funding transfers). Both publisher packets match Rust byte for byte. The CLI's complete-set FOK arbitrage earns the independently calculated **10,000 atoms**; real `dexTrades` returns both 1,000-lot fills with `complete: true`. All eight rooted snapshot warps preserve the observed account state; all four owned ledgers close and are removed. The linked INVALID validator case intentionally uses the missing-history 0.5 fallback, while LiteSVM proves full-history 0.53 capture. Service receipts total **553,543 CU**, largest **85,895**; largest complete direct transaction **128,630**. Each service receipt enforces ≤1,260,000 CU. Eight redemptions and four perp claims retain the reference expectations.
  - **Validator intermediate failures:** initial run → **101** because new service wallets lacked fee SOL (fixture funding fixed); old devnet executable run → **101** at FillOrKill / Anchor **102** (owner-approved source fixture fixes this); first source run → **101** because CancelAll leaves stale book nodes by design (fixture now batch-cancels the keeper's actual quote IDs before the reference trade). No expected payout, FOK rule or program deadline was weakened. The driver drains stdout and exits after owned-ledger cleanup so SDK WebSocket retry timers cannot hold Rust Drop open. Direct pinned-Node close/EOF smoke → **0** each. Node `--check` → **1** because that mode does not strip TypeScript; the actual `.ts` runtime mode passes. Final packet export targets the startup-created `artifacts/port/CP08/runner/` directory, so a fresh checkout does not depend on this audit's evidence directory.
  - **R14:** `python3 solana/scripts/check_mapping.py && python3 -m unittest solana/scripts/test_check_mapping.py solana/scripts/test_check_deltas.py && python3 solana/scripts/check_deltas.py` → **0**, **1,145 mapped items / 38 contracts / 9 guard tests / 44 deltas / 106 named checks**, three pending for CP09/CP11/CP14.
- **CU:** native maximum transaction **128,630** (**90.81% headroom**); oracle/venue **114,640** (**91.81%**); engine **1,242,890** (**11.22%**). All existing +5% tolerances pass. CAPACITY contains the current native per-instruction table; no bound was lowered or snapshot rewritten.
- **Real vs mock:** host workflows run the actual pinned OpenBook and Eros SBFs in LiteSVM, including full-history capture and real DEX solvency fill. Service integration sends signed CLI transactions to private Agave ledgers and reads the real frontend history; both packet comparisons pass. The bounded-cache unit case uses an explicit mocked RPC to exercise failure/retry and an advancing head. R12 is skipped because the changed Solana-only route has no browser caller before CP12; current browser/EVM inputs remain unchanged. The older public-RPC limitation is not a new pass.
- **Approved source-build proof:** exact OpenBook source/tag `f3e17421e675b083b584867594bf3cf4f675d156` / v0.2.10 and its unchanged Cargo.lock fail under current platform-tools v1.57 because ahash 0.8.6 requests the removed `stdsimd` feature. The upstream-era v1.37 compiler builds the unchanged source successfully. Independent native builds reproduce **macOS arm64: 814,872 bytes / `375236b7d06af6d449b8c99e9cc59bad2155862d78c9a50ccd32effcb6e894b4`** and **Linux x86_64: 814,920 bytes / `e75836ffbd9b403e1d02ad5e80d9f1f94b89f2f2db1965692a450bfebd51932c`**. The tool release has different host distributions, including its precompiled SBF libraries; even a shared-sysroot diagnostic did not make the ELFs identical. Each native output has its own exact hash/size pin, and both require the same source, lock and IDL. The two initial Linux builds exited **1** solely at the former macOS-only artifact pin; they produced identical Linux hashes from different paths. Final host-specific `fetch_dex.sh` checks → **0** on both hosts, including the Linux source/locked-dependency/IDL/artifact verification. The macOS forced second-path build → **0** in 146.09 seconds; the managed Eros v1.57 toolchain remains unchanged. Container release-download failures were resolved by prefetching the same official Agave/compiler archives with recorded hashes. The isolated Linux container uses the pinned Rust 1.96.0 image; it changes no source/dependency/compiler flags. Fresh native **4/4**, DEX **2/2**, root pricefeed **3/3** and native CU checks pass against each executable; all 19 native CU measurements are identical. The subsequent Anchor build and all five normalized IDL diffs → **0**. The final scan covers **15 SBF logs**, with **zero frame diagnostics**. No DEX/SBF binary or test keypair is tracked.
- **Linux validator rerun:** `cd solana && CARGO_PROFILE_DEV_DEBUG=0 caffeinate -is bash scripts/native-validator.sh` → **0**, **one test / all four lifecycle cases**, **819.52 seconds** (Rust test 818.98 seconds). The Linux executable records the same **293 direct sends / 50 SOL airdrops / 20 service receipts**, with both packet comparisons passing and two actual history fills (`complete: true`). All eight snapshot warps preserve account state and all four owned ledgers are removed. Service receipts total **531,583 CU**, largest **85,895**; the total differs from macOS only in the work performed by the keeper's second write. All 19 native CU maxima are identical. The first Linux run had passed the linked YES service case before exiting **101** during spot YES's finalized-transfer wait: `pmset` records an **877-second clamshell sleep** matching the wall/test-time gap, with no on-chain error before timeout. The successful rerun only adds the temporary sleep inhibitor; no timeout, deadline or assertion was relaxed. Both native build artifacts have now passed the full validator lifecycle.
- **Standing suite / scope:** EVM **pass** · reference **pass** · Rust **pass** · frontend tests/typecheck **pass** · required native/service integration **pass on both pinned artifacts**. R12 is skipped for this audit because the Solana route has no browser consumer before CP12; the older CP08 live-data HTTP 429 limitation remains unverified. Source, lock, SDK and executable pins retain the CP14 deployed-interface gate. SD-12, SD-32, SD-36 and SD-37 updated; no Eros CU snapshot was rewritten.
- **Final review / cleanup:** `python3 solana/scripts/check_mapping.py && python3 -m unittest solana/scripts/test_check_mapping.py solana/scripts/test_check_deltas.py && python3 solana/scripts/check_deltas.py` → **0**: **1,145 items / 38 contracts / 9 guard tests / 44 deltas / 106 named checks**, 103 present and the same three future-CP placeholders. `python3 solana/scripts/gen_mapping.py --stdout` plus byte comparison to MAPPING, `git diff --check`, `cargo fmt --all --check`, actionlint, and frozen EVM/engine/engine-IDL/CU-snapshot comparisons → **0**. The native macOS fixture is restored and `fetch_dex.sh` verifies it; the final Rust DEX tests pass **2/2**. Only the managed Eros v1.57 SBF toolchain link remains. All **19** temporary validator ledgers from successful and failed attempts are removed, along with the owned Colima profile/container/context; the user's default profile remains stopped and Docker context remains `colima`. DEX/SBF executables, test keypairs and this audit's artifacts remain ignored. `port/solana` remains at **174c797**; no commit or push.
- **Open / next:** audit complete; no owner decision remains pending. CP08 retains the prior R12 live-data limitation and CP12 owns deferred spot placement/cancellation. Await owner review and any later commit instruction with the required date offset.

### 2026-12-01 Codex — owner-requested CP08 audit commit
- **Did:** recorded the reviewed CP08 audit fixes together in this owner-requested commit. No program changes since the validation above; those results remain valid.
- **Tests:** `git diff --check` and `git diff --cached --check` → **0** each. No suites repeated for this bookkeeping-only entry.
- **Scope / next:** no push. The prior R12 live-data limitation remains unverified; spot placement/cancellation stays deferred to CP12, and deployed-interface verification remains a CP14 gate.

### 2026-12-01 Codex Astra — CP09 implementation complete; R12 unverified
- **Status / history:** all five CP09 deliverables and automated exit checks are complete; CP09 remains **unverified** because fresh R12 live-data checks did not pass. First command `git fetch && git status` → **0**, clean on `port/solana`, ahead of origin by one. HEAD remains `f77c47b`, preserving `174c797` and `7c7c7d6`. All CP09 work is uncommitted; no reset, merge, commit, push or public deployment.
- **Runtime / ownership:** lead and A/B/C used runtime `gpt-6-astra` / `max`, inheriting configured `service_tier = "fast"`; served tier is not exposed in turn metadata. No substitution or nested delegation. The lead established the small chain contract, package entry points, test/harness ownership and frozen paths before parallel edits. A owned generated clients/layouts/errors, then the dedicated validation run; B owned SDKs/CLIs and the reviewed-signature helper; C owned manifest schema/generator/verifier; lead owned adapters, integration, shared locks, CI and final records. Cargo/Anchor builds and validator outputs were coordinated.
- **Tasks done:** (1) four Codama clients, 382 generated TypeScript sources, canonical IDL hashes, compiler-validated opaque-layout bridge and deterministic modified/missing/unexpected drift check; (2) `@eros/chain` EVM/Solana reads/build/send/confirm/event subscriptions with real return-data and event-CPI decoding plus cleanup; (3) additive SDK/CLI ports, CP07 signing and CP02 WASM preview math, retaining EVM defaults and FeedSpec hashing; (4) manifest schema/generator/verifier with independent authenticity pins and actual loader/ProgramData hashing, plus a separate real-localnet frontend manifest; (5) program-scoped Anchor-to-existing-message error mapping with unknown failure details preserved.
- **Review:** workers reviewed changes they did not author. Resolved Kit preflight identity, confirmation metadata lag, subscription abort/cleanup, full EVM event ABI retention, receipt cleanup, independent ALT pins, packed dependency/build order, explicit CI Cargo pin and the child stdout-drain race. The affected Solana workflow was rerun after the final fix; no open review findings.
- **Tracked evidence:** [CP09-validation.md](CP09-validation.md) records exact working directories, commands, exit codes, durations, counts, CU, real-versus-mocked coverage and the full fresh Chrome command ledger. [TESTING.md](TESTING.md) records reproducible setup/workflow commands. Ignored logs/screenshots are supplemental only. CI is wired and YAML parses; no hosted CI run is claimed.
- **Standing automated suite:** R1 **931 passed / 17 skipped**; R2 **355 passed**; R3 **213 passed**; Cargo workspace **209 passed / 2 intentional ignored**, doctests clean; fmt/clippy warnings-denied **0**. Anchor/SBF builds **0**, five normalized IDLs match and zero frame overflows. Math **28**, preview WASM **6**, binding guards **4**, memo engine **33**, faucet **1**, parity **12/12**. R14 **0**: 1,145 items / 38 contracts / 9 guard tests / 44 deltas / 106 named / 104 present / 2 future. Canonical/native vectors and approved OpenBook fixture checks **0**. Root pricefeed build and exact native test **0**, **3/3**.
- **CP09 / EVM compatibility:** both actual adapter journeys **2/2** (Solana + Anvil); **18/18 nested** manifest/signing assertions including 14 tamper cases and `manifest_verifier_rejects_program_hash_mismatch`. Final affected Solana rerun **1/1 + 18/18**, **0**. Client generation/build/type/schema checks **0**; two asserted client tables plus helper import pass. Oracle SDK **73/73**, FeedSpec **163/163**, oracle CLI **39/39**, all typechecks **0**. Risk legacy accounting, **6/6** EVM read-model and **1/1** Solana full-width/WASM test pass. Frontend **157/157**, typecheck and production build **0**. Existing EVM ABI/public manifest/default SDK behavior preserved.
- **Real coverage / capacity:** owned Agave validator exercises generated instructions/decoders, eight adapter confirmations, 33 event-CPI events, 28 subscription deliveries and zero after cleanup; deposit/allocation 1,000,000 atoms, passive two-lot order at tick 500, cancel/release/withdraw restores initial 2,000,000 atoms. SDK observation/panel/reviewed signatures are accepted, and a real ALT reduces the reviewed packet from refused 1,520 bytes to accepted 1,089. Manifest verifies real extended ProgramData and independently pinned identities. Native validator **0**, **1/1** test / four YES/INVALID × combined/spot-only lifecycles / **313 real receipts**; 264 host negative account probes are recorded separately. Worst CU: engine **1,242,890 / 11.22% headroom**, oracle/venue **114,640 / 91.81%**, native **128,630 / 90.81%**; CP09 trade max **52,790 / 96.23%**, signing max **66,747 / 95.23%**. No snapshots, limits or economics changed.
- **R12 / concrete external dependency:** shared SDK/frontend inputs make Journey A applicable. After the owner connected Chrome, the read-only browser visited Home, Markets, the market terminal/Liquidity, Docs, Resolution and Portfolio; eight screenshots were inspected. Book/list values render, but fresh history requests produced ten HTTP 503 console entries, chart/mark/resolution data were unavailable and the reserve panel said `Reserve read failed. Retry`. Server `MONAD_RPC_URL` was absent. One task-only 60-second retry using the existing public Monad provider did not load history. This is fresh evidence, not a waiver from CP08's historical 429. A functioning **Monad testnet (10143)** history/log source and successful reserve reads are required; supplied Solana endpoints cannot satisfy it. Browser B/C remain **unverified (no wallet)**. Owned session/server were closed; no browser transaction was sent.
- **Spec deltas / scope:** precise additions to **SD-04, SD-08, SD-14, SD-18 and SD-20** document manifest authenticity, signing/ALT rules, event-CPI and full-width client units. MAPPING and CAPACITY updated. No new owner decision; existing SD-04 production upgrade policy stays CP14/CP15. All program sources, canonical IDLs, EVM ABIs/public manifest and accepted OpenBook source/build pin remain unchanged. CP10/11/12 migrations, deferred spot place/cancel and public deployment were not started.
- **Next:** rerun only affected R12 live-data checks when the Monad dependency is available. Await owner review; do not commit or push without a new instruction. All owned temporary validator/browser/server processes are stopped.

### 2026-12-01 Codex — owner-requested CP09 commit
- **Did:** recorded the reviewed CP09 clients, adapters, SDKs, manifest, error mapping, tests and documentation in the owner-requested commit. No implementation changes since the validated handoff above.
- **Checks:** root `git diff --check` and `git diff --cached --check` → **0**. Existing automated validation remains applicable; suites were not repeated for this bookkeeping-only update.
- **Status / scope:** CP09 remains **unverified solely for R12 Journey A**, which needs functioning Monad testnet history and reserve reads. No push, public deployment or later-checkpoint work. The existing commits are preserved.

### 2026-12-02 Codex Astra — CP10 services implemented; live verification unverified
- **Status / baseline:** CP10 is **unverified** for the unavailable live CRE, devnet-provider, Privy and R12 browser checks. Preflight `git fetch && git status` → **0**, clean and equal to `origin/port/solana` at `046f0c50cab7c270577c5317411e7226c94a5d33`. Implementation was subsequently committed as `6ba7f19` and pushed with CP09 audit fix `f4d47f5`; no public deployment or real-fund spending occurred. The later CP10 audit corrections remain uncommitted.
- **CP09 prerequisite:** its pre-existing R12 Journey A gap is independent of CP10: Monad testnet 10143 history returned HTTP 503, server `MONAD_RPC_URL` was absent and reserve reads failed; the bounded public-provider retry did not load history. The owner explicitly authorized CP10 to proceed. No Monad repair was attempted. Current browser access is also **unverified** (no connected extension/browser), as the owner directed.
- **Delivered:** W1 shared durable Solana transactions, conservative fee reservations/runway and finalized event scanner; W2 one durable observation path for Polymarket and native markets; W3 keeper/maker/sampler adapters and separate supervisor; W4 panel, watchdog, snapshotter/committee/local-integration and durable CRE adapters; W5 delegated Solana signing, signature reconciliation and generated trade/protection policies. Reused CP08/CP09 clients, signing, layouts and native services. EVM paths remain selectable.
- **Integration:** final simulations are unsigned, so RPC never receives an executable unjournaled probe. Native role signers retain Kit object identity. Fixture handoffs wait for finality, rooted-snapshot advances clear only consumed barriers after genesis/account-hash checks, and native INDEX timing starts at the actual first DEX sample. Existing assertions, protocol deadlines, policy bounds, fees and program bytes remain unchanged. Duplicate journal/restart tests were removed rather than repeated across workstreams.
- **Commands / receipts:** [CP10-validation.md](CP10-validation.md) contains each service/check command, cwd, exit code, counts, failed attempts and real-versus-double boundaries; [TESTING.md](TESTING.md#cp10-service-validation) lists the complete R10 commands. Final `npm test --prefix packages/solana-tx` → **0**, real recovery/scanner/composed publisher 1/1; `bash oracle/services/panel-runner/test/solana-validator.sh` → **0**, four SIGKILL stages, one panel acceptance, two committee signatures and one actual local CRE/sim-forwarder report. `caffeinate -is bash scripts/native-validator.sh` from `solana/` → **0**, real native lifecycle 1/1 (872.96 s), then native package 4/4 and fmt **0**. `caffeinate -is bun run test` from `oracle/services/market-ops/` → **0**, 55/55 and 273 assertions (751.76 s), including keeper-to-claims and maker stress with zero stale orders.
- **Standing results:** R1 **931 passed / 17 existing skips**, R2 **355**, R3 **213**; Rust workspace **209 passed / 4 explicit real-validator fixtures ignored**, fmt/clippy **0**; math **28**, preview **6**, normal/memo engine **33 each**, parity **12/12**, oracle **28**, faucet **1**, native package **4**. Fresh SBF/Anchor builds and five normalized IDL comparisons pass; six build logs contain no frame-overflow diagnostics. `bash solana/scripts/cu-check.sh` → **0** against unchanged snapshots. R14 → **0**, 1,145 items / 38 contracts / 9 guard tests / 48 deltas / 115 named tests / 113 present / 2 explicitly future.
- **Services / compatibility:** final native-Linux `npm test --prefix packages/pricefeed` → **0**, **541/541**, with all original tests unchanged. Earlier emulated-amd64 failures remain recorded; cause is not claimed as proven. Frontend **160**, Oracle SDK **73**, FeedSpec **163**, CLI **39**, keeper **102**; panel/watchdog/snapshotter/committee/local-integration/listener/resolution/dryrun **125/51/46/33/54/7/15/10**; Node operational policies **162** and Bun policies **11**. Typechecks/builds pass. Fresh CP09 Solana and EVM adapter journeys each pass **1/1**; the earlier EVM cancel failure and unchanged diagnostic retry are both recorded, with the timestamp/gas explanation explicitly an inference.
- **Real vs double:** recovery, keeper/maker, native lifecycle, panel restarts, committee signatures, CP09 trades and local CRE CLI/official forwarder use actual private validators. Model/evidence/source inputs are fixtures where identified. Privy structural tests use real SQLite/transaction construction with Privy/RPC doubles and do **not** establish live policy enforcement. No live Polymarket, KMS or production DON pass is claimed.
- **Packaging / preservation:** final Linux/amd64 production image and native-Linux test image build → **0**; 218 source/test/policy/compiled-runtime hashes match the working tree in both. Node 24.21.0, Agave 4.1.2 and cast 1.8.3 smoke checks pass. Existing EVM entrypoint/configuration and the live Render worker remain intact; Render only gains a second Solana worker. Preservation → **0**: 239 baseline files byte-identical, empty index, clean diff and 72 new files checked. The generated localnet manifest was restored to baseline and both local policies regenerated, without an API write. Docker VM returned to its original stopped state.
- **Spec deltas / owner decision:** new **SD-38, SD-39, SD-40, SD-41** and the **SD-32** evidence-retention addition; MAPPING/CAPACITY/TESTING updated. The owner approved only `SetComputeUnitLimit` ≤1,400,000 and `SetComputeUnitPrice` ≤each role's explicit budget in both Privy policies (**SD-40**). No further CP10 program, fee, bound, economic or trust change awaits approval. Existing SD-04 production governance remains a later-checkpoint decision.
- **Missing inputs / next (updated 2026-12-02):** CRE production account/workflow-owner credentials, real Privy Solana app/policies/grants and R12 browser access remain outstanding. The development provider credential is now supplied and basic devnet health/genesis reads pass; archival/history coverage and deployed Eros verification remain unverified. New audit corrections need the owner's separate commit/push instruction.

### 2026-12-02 Codex Astra — CP10 GitHub Actions follow-up
- **Hosted result:** inspected [run 46696688674](https://github.com/xipharis/erosmarkets/actions/runs/46696688674) at `046f0c5`: EVM, reference, frontend and Rust host passed; Solana SBF failed with the runner's explicit `No space left on device` exception during package installation/build. The CP10 changes have no hosted result yet.
- **Fix:** `.github/workflows/solana-port.yml` and the shared service-preparation action separate SBF compilation from package/validator jobs, disable incremental output and old target caches, build `solana-tx` before consumers, and run all R10 commands. Public SBF artifacts carry source-commit and SHA-256 checks; no keypairs or ledgers transfer. Foundry/submodules remain available to existing SDK/keeper tests. Four real-validator lanes cover CP09, publisher recovery, keeper/maker and native services.
- **Credentials:** repository secret/variable name listings both returned exit **0** with no entries. The separate panel/CRE job needs `CRE_API_KEY`; without it the job is visibly skipped and the summary says **unverified**. Local authenticated CRE evidence remains valid; production DON, live Privy, devnet/history provider and R12 browser checks remain unverified. The existing deep EVM workflow is not registered on the default branch; no tag or main change was made.
- **Validation:** actionlint for both workflows, composite YAML/shell syntax, `git diff --check` and the preservation script each returned **0**; 239 frozen files and the live Render worker are unchanged.
- **Evidence:** exact GitHub commands, unavailable-log HTTP 404 and local CI validation are recorded in [CP10-validation.md](CP10-validation.md#github-actions-follow-up). Independent review checked fresh dependency order, hardcoded loaders, artifact provenance and complete R10 coverage. Runtime code and tests were not changed by this CI follow-up, so the completed local suites above remain the evidence for those bytes.
- **Commit / next:** included in CP10 `6ba7f19`, subsequently pushed with `f4d47f5`. Hosted run 46750445602 was red in market-ops/native and skipped CRE without `CRE_API_KEY`; see the preserved hosted-CI entry below. The later audit corrections have not been committed or pushed.

### 2026-12-02 Claude (lead) + agents A–F: CP09 deep-audit fixes
- **Baseline:** `git fetch && git status` → 0, clean. HEAD is `6ba7f19` (CP10, local, not pushed) on top of `046f0c5` (CP09). Each finding was re-checked against HEAD, and CP10 work was kept. Nothing committed or pushed.
- **A, `@eros/chain`:**
  - A1 done. Event extraction is now one exported pure function. It decodes only the four Eros program ids and keeps the event-authority check for them. `subscribeEvents` reports a per-notification failure through `onError` and keeps reading.
  - A2 already fixed by CP10 (unsigned simulation); `replaceRecentBlockhash` added.
  - A3 and A4 documented in code comments.
- **B, manifest and SDK trust:**
  - B1: trust-pin tamper rows. B3: the oracle SDK/CLI refuse a non-canonical oracle id and derive the resolution PDA. B4: the generated manifest goes to `artifacts/`. B5: overlapping verifies removed, and `frontend/src/lib/deployment-check-solana.ts` deleted (unused). B6: one field-by-field comparator. Also the C4 rename to `manifest-roundtrip.ts` and the E4 oracle-cli codec table.
  - B2: owner chose option (c), implemented as **SD-42 (approved)**.
- **C, tests:** C1: exact `Arith` 6068 refusal, and the frontend error table over every mapped name. C2: exact hand-derived counts. C3: halted settlement state and the noop-signer view. C4: overlap removed.
- **D, CI:**
  - D0: the SBF job is split into `solana-sbf` (build) → `solana-sbf-workflows`, plus an independent `solana-sbf-memo`; `df -h` runs at the start and end. D1: OpenBook fixture cached. D2: Agave cache saved right after install. D3/D4: TypeScript checks moved and duplicates dropped. D5: parallel jobs. D7: header fixed.
  - D6: a separate `idl-diff` job, path-gated on `solana/programs/**` and `solana/idl/**` (owner decision).
  - actionlint skipped (owner).
- **E, cleanup:**
  - E2: `transaction-errors.ts` checks Solana errors structurally; client static JS 11,098,731 → 11,070,704 B. E5: `SolanaSigningDomain`. E6: risk-sdk tsconfig.
  - E1: kept the direct `@solana/kit` dependency, because CP10 server code imports it; see MAPPING §6.
  - E3: per the owner, the Solana indexer client and its test are deleted until CP11, and the EVM `indexer.ts` is restored byte-identical to `f77c47b`.
  - E4 signing helpers: no net removal available.
- **Docs:** SPEC_DELTAS: SD-04 test wording, SD-08, SD-18, new SD-42. MAPPING §6 is edited in `mapping/overview.md` and regenerated. TESTING: CI layout and the `idl-diff` job. CP09-validation: deep-audit section.
- **Tests (command → exit code), agent F plus the lead's reruns:**
  - clients `check:generated`/`build`/`typecheck`/`check:manifest-schema`/`test` → 0 (2/2)
  - `node --test packages/chain/test/*.test.ts` → 0 (1/1)
  - `npm test --prefix packages/chain` → 0 on the final run (outer 2/2, nested 23/23); an earlier run → 1 (EVM `allocate` `BadState`, intermittent, see CP09-validation)
  - oracle-sdk / feedspec / oracle-cli `bun run typecheck && bun test` → 0 (72 / 163 / 39)
  - risk-sdk `npm test` → 0; `tsc -p packages/risk-sdk` → 0
  - frontend `npm test && npm run typecheck && npm run build` → 0 (160)
  - `anchor build` → 0, and the five normalized IDL diffs are identical; SBF builds → 0 with **0** frame-overflow lines
  - `cargo test --workspace --no-fail-fast` → 0 (209 passed / 4 ignored); fmt → 0; `clippy -D warnings` → 0
  - `cu-check.sh` → 0 (worst case 1,242,890 CU, 11.22% headroom; oracle max 114,640; native max 128,630); `parity.sh` → 0 (12/12)
  - `native-validator.sh` → 0 (904 s)
  - R1 → 0 (931 passed / 17 skipped); R2 → 0 (355); R3 → 0
  - R14: F's run → 1 (`MAPPING.md is stale`, because the lead had edited the generated file). Fixed by moving the edit into `mapping/overview.md` and running `gen_mapping.py`. `check_mapping.py` → 0 (1,145 items); guard tests → 0 (9); `check_deltas.py` → 0 (49 deltas, 116 named tests, 114 present, 2 future)
  - pricefeed build plus `native-dex.test.js` → 0 (3/3)
  - cold `anchor idl build -p eros_engine` → 0, 36.0 s on the local Mac (hosted runners will be slower)
  - workflow and action YAML parse (ruby) → 0
  - `git status`: no test-written files.
- **Standing suite:** EVM pass · reference pass · Rust pass · browser **skipped**: nothing the browser shows changed (the transaction-error messages are identical and covered by the frontend table; the manifest file is unchanged).
- **CI (subsequent hosted evidence):** audit fix `f4d47f5` was pushed and run **46750445602 was red**: market-ops and native validator jobs failed; CRE was skipped because `CRE_API_KEY` was absent. D0's hosted disk-exhaustion regression is closed: SBF and CP09 jobs completed without the prior no-space failure. D7 remains open for the required post-fix hosted runs, per-job timings and `df -h` records. The earlier run 46696688674 failed from disk exhaustion; no estimated after-time is a measured pass.
- **Real vs mock:** the live journeys use a real private validator and real Anvil. The pruned-block path of SD-42 is not covered (no mock RPC).
- **Spec deltas:** SD-42 added (approved). SD-04, SD-08 and SD-18 amended (no trust or economic change). No CU, bound or economic change.
- **Open:** the intermittent EVM journey `BadState` on `allocate` (cause unproven; possibly the +310 s jump crossing `epoch.end`). The `idl-diff` job will not fire on the next push, because no program or IDL changed.
- **Next (updated):** the audit was committed as `f4d47f5` and run 46750445602 supplied the hosted evidence below. The new CP10 corrections still need owner commit/push authorization and the D7 hosted follow-up.

### 2026-12-02 Claude (lead): hosted CI for f4d47f5 (run 46750445602)
- **Push:** the owner asked for it. `origin/port/solana` moved from `046f0c5` to `f4d47f5` (includes CP10 `6ba7f19`).
- **D0 (disk):** fixed on the hosted runner. Every job wrote its logs and exited normally. The SBF build (12.7 min, cold OpenBook cache) and the **CP09 real-validator leg (16.4 min) pass**; CP09's live journeys now have a hosted pass.
- **Passing jobs:** R1/R2/R14 2.9 min · R3 0.6 · R5/R6 6.0 · `idl-diff` 0.1 (gate skipped the diff: no program or IDL change) · R4/R10 11.0 · memo 12.6 · CU/R7/R8 14.0 · transport-publisher 12.1. The panel/CRE job was skipped (no `CRE_API_KEY`). Wall time was about 29 min.
- **Failing jobs:** two CP10 real-validator legs, both running on a hosted runner for the first time. This pass did not touch their code: `git diff 6ba7f19 f4d47f5 -- oracle/services packages/solana-tx` is empty.
  - **native** (14.7 min): `native_lifecycle_yes_and_invalid` panicked at `validator.rs:48`, with `validator rejected "advance"`. The command `agave-ledger-tool --ledger … create-snapshot 668 …` failed. Its stderr is not in the job log.
  - **market-ops** (12.9 min): `keeper_drives_market_and_maker_repairs_stress` failed with `Maker sell failed to place its policy quote: not-ready`. The maker's quote delay never cleared before the harness deadline.
  - Both pass locally (CP10 log). The cause on the hosted runner has not been established.
- **D7:** one run recorded. A second consecutive run and the `df -h` numbers are still needed.

### 2026-12-02 Codex A–G + V: CP10 audit fixes and focused validation
- **Status / base:** `f4d47f5` on `port/solana`; no commit or push. Implementation and local focused validation pass, but CP10 remains **unverified** until a full hosted green run. The owner authorized the orchestrator to start G phase 2 after V, and replaced blanket reruns with focused validation using valid final-source receipts. No protocol bound, CU baseline, economic rule or trust model changed.
- **A:** root `npm run build --prefix packages/solana-tx`, `npm run typecheck --prefix packages/solana-tx` and pinned-Node `npm test --prefix packages/solana-tx` → **0**, **10/10** (9 local, 1 real validator; runner 184.698 s). Terminal failure queries, atomic totals, UTC daily caps/config reopen, deterministic hashing, disk-spooled discovery and shared helpers. Legacy timestamp/lock caveats are retained.
- **B:** `bun run test` in `oracle/services/market-ops` → **0**, **57/57** (Bun runner 818.10 s); root `node --test scripts/ops/market-supervisor.test.mjs` → **0**, **17/17** (Node runner 10.732 s). Both service typechecks and final 674-module bundle/syntax/import checks → **0**. Existing first lifecycle warp now exercises expired-epoch maker repair through the real keeper, retaining all limits. Finalized failures clear pending work durably; service errors remain visible while independent jobs/groups continue.
- **C:** `bun run typecheck` and `bun run test` in panel-runner/watchdog/committee-console/local-integration/listen/resolution → **0**; tests **125/51/33/54/7/15**. Panel/listener Node workflows → **0**, **7/2**; **294** tests total, with focused reruns counted once. Durable failure/dedupe handling, isolated EVM runner policy, fsynced stores and indexed multi-reader history pass, including preserved same-slot migration order.
- **D:** pricefeed build plus native-dex/publisher tests → **0**, **9/9**. Root `bash solana/scripts/native-validator.sh` → **0**, **1/1** (Rust runner 867.51 s), four real lifecycles/eight ROOT snapshots with genesis/state guards intact. Numeric-root/archive and restart-gap port races are reproduced and fixed; the original hosted cause and a separate intermediate Clock timeout remain unproven.
- **E:** frontend `node --import tsx --test tests/solana-automation.test.mjs`, `npm test`, `npm run typecheck`, `npm run build` → **0**, focused **4/4**, suite **161/161**, build **38/38** pages. Server caps reload without wallet overrides; first safe errors and durable failures survive cleanup. Policies remain byte-identical; no live Privy pass is claimed.
- **F:** root `ruby /tmp/cp10-agent-f-checks.rb`, `python3 /tmp/cp10-f-docker-preservation.py`, `bash /tmp/cp10-f-extra.sh` → **0** (**12/12**, **4/4**, **3 YAML / 58 shell bodies**). Approved EVM Docker prerequisites pass three builds/five installs. Fresh npm 11.19 local smoke confirms both pinned Node binaries and three imports. CI preparation is selective, preview WASM builds once, duplicate tests are removed, memo cache saves before tests. Solana Render wiring is deferred to CP14.
- **G:** npm 10.9.4 pricefeed `ci` **1 → 0** after `install` regenerated only the missing optional peer; initial native-dex **3/3**. Added requested bundle/typecheck scripts and refreshed packed dependencies without other lock changes. Corrected docs, commit records, CI layout and audit dispositions; MAPPING is regenerated from `mapping/overview.md`. Exact commands, all red/green attempts and file ownership are in [the audit receipt](CP10-validation.md#cp10-audit-consolidation-2026-12-02).
- **V fresh:** native Linux pricefeed **546/546**, root-cwd native **8/8**, keeper **102/102**; actual panel/committee/CRE fixture **1/1** (four restarts, two committee signatures, one real local CRE invocation); four policy files byte-identical; affected Rust clippy → **0**. Solana/default-EVM production images build → **0** (817.222/513.517 s measured wall time); runtime checks **4/4 / 5/5**, actual linux/amd64+x64 and pinned tools. Each image matches all **69** pre-doc changed/new files. Validation changed none of **3,313** pre-G file hashes or git status. Exact commands and timing provenance are in [CP10-audit-commands.md](CP10-audit-commands.md).
- **Standing suite / scope:** valid A–F runs and unchanged `f4d47f5` baselines are reused under the owner-approved focused scope, not reported as fresh V runs. Programs/IDLs/crates/CU snapshots, contracts, `oracle/src` and Python reference remain unchanged. Post-doc R14 passes: root `python3 solana/scripts/check_mapping.py` → **0** (1,145 items/38 contracts; 2.191 s wall), `python3 -m unittest solana/scripts/test_check_mapping.py solana/scripts/test_check_deltas.py` → **0** (9/9; 17.201 s wall), `python3 solana/scripts/check_deltas.py` → **0** (49 deltas/116 refs/114 present/2 future; 0.263 s wall). Diff/hash/status → **0** (0.255 s wall), 3,314 hashes unchanged during guards; only G's seven intended docs differ from V-start. R12 remains **unverified**.
- **Real vs mock:** A/B/D and V's resolution integration use actual private Agave/SBF/OpenBook/CRE components; C and E service tests use explicit RPC/model/Privy doubles with real local persistence/SDKs. Native Linux pricefeed and both locally emulated amd64 images are fresh passes; the aborted Linux-emulated validator is not a live Linux validator pass. Production DON, live Privy, provider archival/history and deployed Eros devnet checks remain unverified.
- **Earlier audits / CI:** CP09 D0 closed on hosted disk evidence; D2/D4 implementation closed with static checks, new hosted timings pending; E4 skipped/closed under the explicit net-removal exception. D7 remains open. The red baseline run 46750445602 and its per-job seconds are recorded in the audit receipt; no post-fix hosted run or estimate is a pass.
- **Owner actions at this closeout:** complete SD-38/SD-39/SD-41 approval and commit/push authorization were still outstanding; the subsequent owner-approval entry below resolves them. Full hosted green CI and D7 two-run timings/disk records remain outstanding. SD-40/SD-42 stay approved.
- **Ignored local setup / cleanup:** owner-provided devnet access was saved only as server-side `SOLANA_NATIVE_RPC` in ignored `.env` and `frontend/.env.local`, mode 0600, preserving existing entries. Read-only health/genesis checks pass; no URL or credential is recorded here. JSON writer configs/local-only guards are unchanged. Owned validators closed; the temporary Buildx builder/container/volume/tool root were removed and Colima restored to stopped. No public spending/deployment occurred.

### 2026-12-02 Codex G: owner approval and publication authorization
- **Decision:** verified the owner's direct instruction approving complete **SD-38, SD-39 and SD-41**. All three are now **approved**; SD-40 and SD-42 remain approved.
- **Publication:** the owner authorized commit and push. The orchestrator owns publication and will record its result; G made no commit or push.
- **Changes / validation:** updated only `SPEC_DELTAS.md`, this status record and `CP10-validation.md`. Historical validation receipts are preserved. G ran no tests for this approval-only edit; V performs the short affected documentation guards after freeze.
- **Remaining:** CP10 stays **unverified** pending a full hosted green run and the existing external checks. D7 timings/disk evidence, GitHub CRE credentials, live Privy, production DON, archival/deployed-program checks and R12 remain outstanding. Solana Render wiring stays deferred to CP14.

### 2026-12-02 Claude: CP09 closed (R12 pre-existing), standing suite on Linux; CP11 started
- **Did:** reran CP09's exit checks and the standing suite on Linux at `4cbae7d`. On the owner's decision, recorded R12 Journey A's live-data failure as pre-existing (cause: the public Monad testnet history/reserve source, failing since CP08; no CP09 code involved) and marked CP09 `done`. Started CP11.
- **Commits:** this commit.
- **Tests (command → exit code):** Node 24.21.0, Bun 1.3.13, Agave 4.1.2, Anchor 1.2.2, Foundry 1.8.3; `CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0`.
  - CP09 exits, in CI's preparation order: `anchor build` → 0; preview-math build + test → 0 (6/6); clients `check:generated`, `check:manifest-schema`, `npm test` → 0 (2/2); oracle-sdk / feedspec / oracle-cli typecheck + `bun test` → 0; `npm test --prefix packages/risk-sdk` → 0; `npm run typecheck --prefix solana/tests/cp09` → 0; `forge build --root contracts` → 0; `npm test --prefix packages/chain` → 0 (solana adapter journey, manifest round-trip with tamper rejection and the oracle-cli read; evm adapter journey).
  - R1 → 0; R2 → 0; R3 → 0 (isolated venv, numpy 2.5.2); R4 (`npm ci`, test, typecheck) → 0; R6 → 0; R6c → 0; R7 (incl. engine IDL diff, bindings check) → 0; R8 → 0; R9 (incl. testnet oracle, CRE mock forwarder, oracle tests, faucet journey, signature vectors, `cu-check.sh`) → 0; R14 → 0.
  - R5 `cargo test --workspace` → 101: only `cre_journey`'s three tests, which read `target/deploy/mock_forwarder.pubkey` that R9's `build-forwarder.sh` creates; run before R9 on a fresh tree they cannot start. The same tests pass inside R9's `cargo test -p eros-oracle-tests` → 0. Environment ordering, not code.
  - R9b → 101 at `native-validator.sh` only: the validator's ledger hit "No space left on device" (914 MB free). Every other R9b command → 0 (fetch_dex, IDL diff, `eros-native-tests`, pricefeed native-dex, native vectors, native CU). Environment failure (disk); the same lifecycle passed on this machine on 2026-12-01 and in CP09's receipt.
- **Standing suite:** EVM pass · reference pass · Rust pass (R5 ordering and R9b disk recorded above) · browser R12 pre-existing failure recorded (owner decision).
- **Real vs mock:** real SBF programs, real validator for the CP09 journeys; R9's CRE path uses the pinned official mock forwarder.
- **Spec deltas added/changed:** none.
- **CP11 engine check (task 1):** Envio HyperIndex for Solana reads only HyperSync ("the `rpc` field in `config.yaml` is accepted but unused"; endpoints exist for `solana` and `solana-devnet`), so it cannot index a local validator, which CP11's lifecycle, replay and fork workflows require; its docs index inner instructions but do not document Anchor `emit_cpi!` event decoding. CP11 therefore builds `solana/indexer` (the plan's stated alternative). Sources: docs.envio.dev/docs/HyperIndex/solana and /solana/configuration, read 2026-12-02.
- **Open questions / blocked on:** disk space (≈0.9 GB free) for CP11's validator workflows.
- **Next turn:** CP11 indexer core (storage + Hasura-shape GraphQL), then handlers, ingestion, workflows.

### 2026-12-02 Claude: CP11 indexer (in progress)
- **Did (committed):** `5b85999` indexer core: SQLite/Postgres store, Envio-schema entities plus `extend type` additions (`finalized`, `*Base58`), Hasura-shaped GraphQL API proved identical to Envio's surface (`findBreakingChanges` → none), every consumer query extracted automatically from frontend/SDK/services. `db3ad35` handlers (trading, vault, oracle, venue, treasury), decoder (event-CPI authority check, SPL collateral transfers, forwarder reports), projector (confirmed rows with undo images; finalized applied once; dropped-fork rollback), chain source on CP10's `ProgramEventScanner`, service CLI (`--once`, `--replay`, `--port`); CP06 runner made validator-aware (LiteSVM parity unchanged). Proposed **SD-43** (four-part event id).
- **Did (uncommitted, in progress):**
  - Validator workflows: `cp11_validator_scenario` (engine-tests `parity.rs`, CP06 `halt_payout_chunks_claim_once`, plus crash mid-backfill → restart, and a fresh replay from the deploy slot) and `cp11_validator_dispute` (new `oracle-tests/tests/cp11.rs`, CP07 watchdog dispute → void → stuck bond → late arbiter answer, settle, skim). The indexer catches up before each long clock warp (a warp discards older RPC history) and continues on a new scanner segment after it. Checks in `solana/indexer/test/workflows.test.ts`; every expectation is worked out by hand from the scenario script and the EVM oracle's rules.
  - Harness: both test harnesses send a transaction to the validator only when the LiteSVM mirror accepted it, so expected-revert steps stay local. Validator-mode listings get the +900 s setup allowance (CP08/CP09 precedent). The indexer state directories are created 0700 because CP10's journal refuses readable directories, which caused the first run's failure.
  - `solana/scripts/native_validator.ts`: new driver op `cp11` (waits for finalization, runs `solana/indexer/test/support/cp11-runner.ts`). The private validator's epoch was raised from 1M to 2M slots: the CP06 scenario's 7-day warp (≈1.51M slots) was refused with "warp outside the private epoch".
  - Query compatibility: `solana/indexer/test/evm-fixture/export.test.ts` exports the EVM indexer fixture (the real Envio handlers over `oracle/indexer/test/replay.ts` recorded events + `trading.test.ts`'s lifecycle) to `solana/indexer/test/fixtures/evm-indexer-rows.json`; run from `oracle/indexer`: `npx vitest run --root . --dir ../../solana/indexer evm-fixture/export` → 0.
- **Tests so far (command → exit code):**
  - `cd solana/indexer && npm test` → 0 (38/38, incl. `fork_skipped_confirmed_slot_leaves_no_rows`).
  - `EROS_CP11_VALIDATOR=1 node --import tsx --test test/workflows.test.ts` → 1, three attempts: (1) a validator rejection on an expected-revert step, fixed by the mirror filter; (2) `BadUnits` from the live clock, fixed by the setup allowance; (3) journal directory not private, fixed (0700); (4) "warp outside the private epoch", fixed (2M-slot epoch). Re-run pending.
- **Environment:** disk ran out (`No space left on device` compiling); removed only `solana/target/debug/incremental` (rebuildable cache, under the owner's earlier OK); builds now use `CARGO_INCREMENTAL=0`.
- **Update (after `0510cfb`, 20:18:33):** `cp11_validator_dispute` → 0 on the real validator (three segments; indexed state history None→L2Pending→Proposed→Disputed→Voided→Final, Final INVALID/VOID_DEADLINE, treasury ledger Deposited/ListingCommitted/AssertionFunded/Deposited(float)/DisputeFunded/BondStuck+ListingReleased/DisputeClosed/Skimmed 3,000,000; treasury as asserter, disputer and bond recipient, all matching the hand projection). Not yet re-checked by `workflows.test.ts` itself. The CP06 trading run (`cp11_validator_scenario`, after the 2M-slot epoch fix) was started; result not yet recorded. `consumer_queries_match_evm_fixture_shapes` is written (uncommitted, `test/support/compat.ts`) but **not yet run**.
- **SD-43:** approved by the owner (2026-12-02): four-part event id `signature:instructionIndex:innerIndex:position`; the alternatives (CP11's three-part id: not unique for batched engine events; unbatching the engine's events: reopens SD-18/SD-14 and CU snapshots) were presented first.
- **Records:** MAPPING corrected through `gen_mapping.py` rules: `CollateralVault.FeesReclassified` → `eros-engine` event `VaultFeesReclassified`; `CollateralVault.Reentrant` → the Solana runtime's reentrancy refusal (no custom variant). `check_mapping` → 0 (1,145 items), mapping/delta unit tests → 0, `check_deltas` → 0 (50 deltas, 120 named tests, 119 present; 1 pending for CP14). TESTING gains row **R10b** (indexer).
- **Standing suite (in progress):** R4 `npm test --prefix frontend` → **1** (152/161; the 9 failures are live Monad-testnet RPC calls and slow-RPC timing tests, run while the CP11 validator workflow was loading the machine; R4 passed 156/156 at the CP09 closeout). To be re-run on an idle machine before it is recorded. `npm run typecheck --prefix frontend` → 0.
- **Full validator workflow run** (`EROS_CP11_VALIDATOR=1 node --import tsx --test test/workflows.test.ts`) → **1** (1/5): `indexer_restart_and_replay_are_identical` **passed** on the real validator. Failing: (a) CP06 step 50 claim returned 1,000,000,000 vs the script's 1,000,460,000 (trader 1's position apparently settled at its 0.540 trade price, not YES; under investigation, so `indexer_projection_matches_scenario` cannot pass yet); (b) the vault-row check in the CP06 projection; (c) the CP07 projection compared JSON-text list columns unparsed (test reading fixed; expectations unchanged); (d) `consumer_queries_match_evm_fixture_shapes` found a real indexer bug, `PanelResult.labels` stored as an object because eros-oracle's `[u8; 3]` decodes as bytes. Fixed in `src/handlers/oracle.ts` with a regression unit test; `npm test` → 0 (39/39).
- **Diagnosis of the CP06 failures (from the saved run):**
  - Step 33's IOC buy was refused with `OrderRejected` reason 11 (`INVALID_PRICE_OR_SIZE`): "a warm-up quote never trades before the INDEX window is valid". Setup consumed real time, so the samples scripted at t = 0 and 10 landed 1 s apart and the window never filled. With no trade every claim paid 1,000,000,000. **Harness fix** (`parity.rs`, validator mode only): the scripted timeline is shifted once, at its first warp, so it starts at "now"; every interval between timed steps stays as scripted. Not a protocol change; LiteSVM parity unaffected.
  - **Indexer bug:** vault `Deposit` rows had `engine` = the collateral vault. The client decoder copies the `EngineEvents` batch's market into every event, and a deposit's batch market is the vault. Fixed by porting `Trading.ts`'s rule exactly: `engine` is the event's own `engine` input, "" when the EVM ABI event has none (Deposit, FeesPaid). The unit test now feeds the decoder's real shape; `npm test` → 0 (39/39).
- **Second full run** → 1 (1/5): trade now fills and steps 50–52 match. Remaining causes: step 58 `Locked` (real time between the reserve notice and the 7-day warp shortened the scripted 604,800 s; harness fix: in validator mode a long warp lasts at least its scripted interval from now); **indexer bug** `Assertion.oov3AsserterBase58` lost when the oracle's `Asserted` rebuilt the row after the venue's `AssertionMade` in the same transaction (fixed; regression test in the real on-chain order); the query-coverage rule was too blunt (now an exact, hand-derived list of roots each dataset leaves empty).
- **Audit against CP11's text (owner asked "are you strictly following CP11?"):**
  - Fixed: the lifecycle projections compared raw tables; CP11 says "the GraphQL results". The runner now reads every entity and column through the API (`graphql`), and both projection tests use it.
  - Fixed: "kill the indexer mid-backfill" was an in-process thrown error; it is now a real `SIGKILL` of a separate indexer process after it durably staged 3 transactions (staging slowed by a test-only delay).
  - Recorded limits: (1) the CP06/CP07 validator journeys deploy no CP09 manifest, so their replay starts from the engine's ProgramData deployment slot (the service, `src/main.ts`, uses the manifest's `deploySlot`); (2) a validator clock warp discards older RPC history, so the replay comparison covers the pre-warp ledger; (3) CP07's disputed resolution is the watchdog-dispute journey (the CRE-disputed journey needs a mock forwarder the validator driver does not deploy); (4) the Postgres store path (`--postgres` / `INDEXER_POSTGRES_URL`) is implemented but **unverified**: no Postgres is available locally and the owner chose (2026-12-02) to record it as unverified for now rather than free disk for one. Every CP11 test runs on SQLite; the hosted path needs a Postgres run before it is relied on.
- **Third full run** → 1: the real `SIGKILL` found a restart defect the in-process simulation could not: the killed worker's CP10 journal lease (fenced, 30 s expiry) made the restarted indexer fail with "already has an active worker". Fixed in `src/source.ts`: a restarted indexer waits up to 45 s for the dead worker's lease to expire (CP10 unchanged). Re-running.
- **Fourth run** → 1 (2/5): `indexer_restart_and_replay_are_identical` (real SIGKILL + lease wait) and the **CP07 dispute projection passed**. The CP06 trade did not happen in this run but did in a standalone rerun minutes later (steps 0–59 all as scripted): an intermittent race. Cause: the FastTestnet profile's INDEX TWAP needs its 60 s window fully covered (`eros-math` `twap`: `covered_secs == window`), so the trade scripted at t = 60 needs the sample scripted at t = 0 to be ≥ 60 real seconds old; with absolute warp targets that held only when the trade's transaction latency exceeded the first sample's. **Harness rule** (validator mode only): every warp lasts at least its scripted interval from now, so real execution time can lengthen an interval but never shorten it (carry is 120 s, so gaps stay valid). The workflow test can now save each journey's stdout (`EROS_CP11_SAVE_DIR`).
- **Fifth run** (`CARGO_INCREMENTAL=0 EROS_CP11_VALIDATOR=1 EROS_CP11_SAVE_DIR=… node --import tsx --test test/workflows.test.ts` in `solana/indexer`) → **0, 5/5**: script returns/reverts; `indexer_restart_and_replay_are_identical` (real SIGKILL); `indexer_projection_matches_scenario` (CP06, GraphQL results); the CP07 dispute projection (GraphQL results); `consumer_queries_match_evm_fixture_shapes`. Real: private Agave validator, SBF programs, CP10 scanner, SQLite store. A repeat run checks the timing rule's determinism.
- **Open / needed from owner:** R12 Journey A must pass for CP11's exit (pre-existing failure since CP08 needs the owner's decision again if it persists).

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
