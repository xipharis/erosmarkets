# Solana port: status

Branch: `port/solana`. The rules are in [`README.md`](README.md), and the suite to run every turn is in [`TESTING.md`](TESTING.md).

## Checkpoints

Status values: `not_started` · `in_progress` · `blocked` (say on what) · `unverified` (the work exists but a check couldn't run) · `done` (every exit criterion and the standing suite passed, with evidence in the turn log)

| ID | Title | Depends on | Status | Commit | Notes |
|---|---|---|---|---|---|
| CP00 | Ground rules & toolchain | — | done | see turn log | Every exit criterion passed locally. CI is unverified until `port/solana` is pushed. Pre-existing R3 environment failures recorded. |
| CP01 | Inventory & EVM→Solana mapping | CP00 | done | see turn log | 1,145 EVM items mapped; 18 spec deltas (SD-04, SD-05, SD-11 await owner approval); capacity estimates |
| CP02 | Math kernel crate | CP01 | not_started | | |
| CP03 | Order book crate | CP02 | not_started | | |
| CP04 | Risk & clearing crate | CP03 | not_started | | |
| CP05 | Engine program | CP04 | not_started | | |
| CP06 | Engine tests & parity | CP05 | not_started | | |
| CP07 | Oracle programs | CP02 | not_started | | |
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
| CP01 → CP15 | **SD-04**: production upgrade policy for the programs (not needed for devnet) | open |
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
