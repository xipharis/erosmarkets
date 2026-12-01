# Solana port: status

Branch: `port/solana`. The rules are in [`README.md`](README.md), and the suite to run every turn is in [`TESTING.md`](TESTING.md).

## Checkpoints

Status values: `not_started` · `in_progress` · `blocked` (say on what) · `unverified` (the work exists but a check couldn't run) · `done` (every exit criterion and the standing suite passed, with evidence in the turn log)

| ID | Title | Depends on | Status | Commit | Notes |
|---|---|---|---|---|---|
| CP00 | Ground rules & toolchain | — | not_started | | |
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
| CP12, CP13 | A browser wallet or Privy test login that the agent's browser profile can use on localnet and devnet | open |
| CP07, CP10, CP14 | Chainlink CRE account and the Solana-write workflow owner key | open |
| CP10, CP14 | RPC provider key with devnet access | open |
| CP14 | Devnet deployer, upgrade-authority and multisig keys; devnet SOL | open |
| CP12, CP14 | Privy app with Solana enabled; Solana delegated-signing policies | open |

## Turn log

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
