# Solana port: status

Branch: `port/solana`. The rules are in [`README.md`](README.md), and the suite to run every turn is in [`TESTING.md`](TESTING.md).

## Checkpoints

Status values: `not_started` · `in_progress` · `blocked` (say on what) · `unverified` (the work exists but a check couldn't run) · `done` (every exit criterion and the standing suite passed, with evidence in the turn log)

| ID | Title | Depends on | Status | Commit | Notes |
|---|---|---|---|---|---|
| CP00 | Ground rules & toolchain | — | in_progress | | Blocked on Solana CLI + Anchor install (needs owner); everything else done, see turn log 2026-11-29 |
| CP01 | Inventory & EVM→Solana mapping | CP00 | not_started | | |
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
| CP00 | Install Agave 4.1.2 and Anchor 1.2.2 (AVM) on the dev machine; commands in `solana/TOOLCHAIN.md`. The agent's sandbox blocked the installer. | open |
| CP00 (R1) | Install Foundry 1.8.3 locally (`foundryup -i 1.8.3`); local 1.5.1 causes 8 gas-test failures and the wrong size limit | open |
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
    - The browser tool rejected some clicks after the page raised "Connection interrupted"; re-opening each page in a fresh session worked.
  - Journeys B and C: unverified (no wallet; not required until CP12).
- **Real vs mock:** EVM tests real (local); frontend real, reading the live Monad testnet; no Solana components yet.
- **Spec deltas:** none (CP01 creates `SPEC_DELTAS.md`).
- **Open questions / blocked on:** the owner installs Agave 4.1.2 + Anchor 1.2.2 (and ideally Foundry 1.8.3), then CP00 finishes with `anchor build` and the reproducibility check.
- **Next turn:** finish CP00 (anchor build, reproducibility, re-run R1 on Foundry 1.8.3), then CP01.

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
