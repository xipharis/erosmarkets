# Eros Markets → Solana port

This folder is the plan for porting the whole Eros Markets (EventPerp) project from Monad to Solana. It is split into checkpoints, and each checkpoint file can be handed to an agent on its own. **Work one checkpoint at a time.** Don't start a checkpoint until every checkpoint it depends on is marked `done` in [`STATUS.md`](STATUS.md).

## Files

| File | Purpose |
|---|---|
| [`STATUS.md`](STATUS.md) | Checkpoint status table and the turn log. Update it at the end of every turn. |
| [`TESTING.md`](TESTING.md) | The standing regression suite, run at the end of every checkpoint, and the browser-check protocol (used only when the frontend's inputs change). |
| [`CP00-ground-rules-and-toolchain.md`](CP00-ground-rules-and-toolchain.md) | Branch, workspace layout, pinned toolchain, new `CLAUDE.md` |
| [`CP01-inventory-and-mapping.md`](CP01-inventory-and-mapping.md) | Map every EVM contract and function to its Solana equivalent; spec-delta log |
| [`CP02-math-kernel.md`](CP02-math-kernel.md) | `eros-math`: the pure math kernel in Rust |
| [`CP03-order-book.md`](CP03-order-book.md) | `eros-book`: the CLOB in Rust |
| [`CP04-risk-and-clearing.md`](CP04-risk-and-clearing.md) | `eros-risk`: the risk, clearing, pricing and settlement state machine |
| [`CP05-engine-program.md`](CP05-engine-program.md) | `eros-engine`: the Anchor program, accounts, instructions and CU budget |
| [`CP06-engine-tests-and-parity.md`](CP06-engine-tests-and-parity.md) | Program-level workflow tests, CU snapshots, EVM↔Solana parity harness |
| [`CP07-oracle-programs.md`](CP07-oracle-programs.md) | `eros-oracle` and `eros-venue`: registry, resolution, bonds, CRE receiver, dispute venue |
| [`CP08-native-market-dex.md`](CP08-native-market-dex.md) | Native YES/NO market on a Solana DEX (replaces Kuru) |
| [`CP09-idls-sdks-manifest.md`](CP09-idls-sdks-manifest.md) | IDLs, Codama clients, SDK replacement, Solana deployment manifest |
| [`CP10-offchain-services.md`](CP10-offchain-services.md) | Publisher, keeper, makers, panel, watchdog, CRE listener, automation, Docker/Render |
| [`CP11-indexer.md`](CP11-indexer.md) | Event indexer with the same GraphQL shape |
| [`CP12-frontend.md`](CP12-frontend.md) | Next.js app on Solana wallets and RPC, with the UI unchanged |
| [`CP13-local-end-to-end.md`](CP13-local-end-to-end.md) | Full local stack and the full market-lifecycle runs |
| [`CP14-devnet-deployment.md`](CP14-devnet-deployment.md) | Devnet deployment, manifest, hosted services |
| [`CP15-cutover-security-retirement.md`](CP15-cutover-security-retirement.md) | Security review, docs, cutover, EVM archive |

Two more files, `MAPPING.md` and `SPEC_DELTAS.md`, are created in CP01. Every later checkpoint must keep them up to date.

## Decisions recorded on 2026-11-29 (by the repository owner)

1. **Full port.** That covers the engine, book, vaults, oracle programs, off-chain services, indexer and frontend. The old project `CLAUDE.md` was removed by the owner. CP00 writes a new one for the port.
2. **Clusters.** Tests run on LiteSVM and a local validator; the hosted target is **Solana devnet**. Mainnet is **not** authorized.
3. **Native market.** It is rebuilt on a Solana order-book DEX in place of Kuru (CP08).
4. **Resolution.**
   - **L1 automated resolution stays on Chainlink CRE.** The listener (`oracle/workflows/listen`) polls finalized program events and passes request data into the HTTP-triggered workflow. CP10 uses the SDK's finalized single-account reads to authenticate the registry data and Solana Write to deliver the report through the forwarder; the program re-verifies it on-chain. The pinned local simulator supports these single-account reads, but not the batch method (SD-41). Local simulation and production DON delivery are separate checks; production credentials remain required.
   - **UMA OOv3 and the DVM are replaced by an Eros-native optimistic assertion venue** (`eros-venue`). It keeps the `IAssertionVenue` surface and the ErosSandboxOracle semantics: bond, liveness window, dispute, then an arbiter decides. The arbiter is the committee/owner multisig.
   - **AI panel and committee results use ed25519 signatures** checked through the Ed25519 precompile, in place of EIP-712/ECDSA.
   - The trust change (from a UMA token-holder vote to an Eros arbiter) is logged in `SPEC_DELTAS.md`.

## Global rules (every checkpoint)

**Don't break what works**
- The EVM tree stays untouched until CP15: `contracts/`, `oracle/src`, the current services and the frontend. Monad testnet stays the live product until the cutover. New Solana code goes under `solana/`. When a shared package (frontend, services, SDKs) needs a Solana path, add it behind a chain adapter. Never edit the EVM path in place before CP15.
- At the end of every checkpoint, run the standing regression suite in [`TESTING.md`](TESTING.md). A checkpoint isn't `done` while any part of it fails.

**Economics don't change**
- The economics in `docs/spec/risk_spec.md` (spec v1.1, economic baseline v1.0) don't change: the DEC-01..DEC-14 decisions, units (Q = USDC atom × 1e18, lot = 0.001 claim, ticks 1..999, `PAYOFF_Q_PER_LOT = 1000·Q`), rounding directions and invariants.
- Anything the chain forces to change goes into `SPEC_DELTAS.md`, with its reason, alternatives, the chosen conservative option and the tests that cover it. Narrowing a numeric bound, changing a trust model or changing a default (such as `maxFills`) needs explicit human approval.
- No floating point anywhere. Use checked arithmetic and explicit signed floor/ceil helpers; never rely on truncation as a rounding policy. Never divide by position size or by equity.

**Tests and evidence**
- Expected values come from the Python `fractions.Fraction` reference in `reference/`, from hand arithmetic or from the spec's worked examples. Never from running the Rust or Solidity code under test.
- A failing test stays failing until the code is fixed. Never weaken, skip or loosen a test to get a pass.
- Tests must exercise **workflows**: multi-step user and keeper journeys, state-machine transitions, adversarial orderings and invariants across sequences. Don't write repetitive single-function or trivial getter tests. Each checkpoint lists the workflows it must cover.
- Every result goes into the turn log: the exact command, its exit code, the commit SHA, and the seeds and fixtures used. Mark every component as real or mocked. A pass that used a mock never counts as a live pass.
- Never invent addresses, keys, calibration inputs, command output or test results. If a tool or command doesn't exist yet, the item is `unverified`. Say so.

**Git**
- All work happens on branch `dev` (renamed from `port/solana` on 2026-12-08). Commit once per task with the checkpoint ID in the message (for example `CP03: bitmap best-price lookup`). Never force-push. `main` changes only by a merge a human asks for.

## Dependency graph

```
CP00 → CP01 → CP02 → CP03 → CP04 → CP05 → CP06 ─┐
              └────→ CP07 (parallel with CP03–CP06) ─┤
                                                    ├→ CP08 (needs CP05 + CP07)
                                                    └→ CP09 (needs CP05 + CP07)
CP09 → CP10, CP11, CP12 → CP13 → CP14 → CP15
```

## How an agent runs a checkpoint

1. `git fetch`. Check that the tree is clean, then fast-forward `dev`. Read `STATUS.md`, especially the last turn-log entry.
2. Read the checkpoint file, then the spec sections and repo paths it lists under **Inputs**.
3. Write the checkpoint's workflow tests first. Make them fail for the right reason, then implement.
4. Run that checkpoint's **Exit criteria**, then the standing suite from `TESTING.md`. Run the browser check only when the change can affect what the browser shows (R12); any "R12 Journey A" in a checkpoint's exit criteria applies only then.
5. Update `STATUS.md` (status plus a turn-log entry). Update `MAPPING.md` and `SPEC_DELTAS.md` if anything changed. Stop and report to the human. Commit and push only when the human asks, using the identity and dates they give for that commit.
