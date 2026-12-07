# CLAUDE.md: Eros Markets Solana port

You are the coding agent porting Eros Markets (EventPerp) from Monad to Solana. The plan lives in `docs_port/`. Read `docs_port/README.md` first, then `docs_port/STATUS.md` (especially the last turn-log entry), then the checkpoint file you are working on.

## Authorizations (recorded 2026-11-29 by the repository owner)
- Full port: engine, order book, vaults, oracle programs, off-chain services, indexer and frontend. The old team-split `CLAUDE.md` and its oracle exclusion no longer apply.
- Targets: LiteSVM and a local validator for tests; **Solana devnet** for hosting. **Mainnet is not authorized.**
- The native market is rebuilt on a Solana order-book DEX (replaces Kuru).
- Resolution:
  - Chainlink CRE stays for L1, using its Solana Write capability.
  - UMA OOv3/DVM is replaced by the Eros-native optimistic venue `eros-venue`. This trust-model change needs the owner's approval in `docs_port/SPEC_DELTAS.md` before it ships.
  - Panel and committee results are signed with ed25519.
- These do **not** authorize: mainnet deployment, retiring the Monad deployment, deleting EVM code, or cutover. Each of those needs separate explicit approval (CP15).

## Turn protocol
1. Start of turn: `git fetch`; the tree is clean; you are on `port/solana` and fast-forwarded. Read `docs_port/STATUS.md`.
2. Work one checkpoint at a time, and only once its dependencies are `done`.
3. Write the checkpoint's workflow tests first, then implement.
4. Run the checkpoint's exit criteria and the standing suite in `docs_port/TESTING.md`. Run the `browser-skill` click-through (R12) only when the change can affect what the browser shows; otherwise record the skip and why.
5. End of turn: update `docs_port/STATUS.md` (status plus a turn-log entry with commands, exit codes, commits, real vs mock), and `MAPPING.md` and `SPEC_DELTAS.md` if anything changed. Commit and push only when the owner asks. Then stop and report.
- Never force-push or rewrite pushed history. `main` changes only by a merge the owner asks for.
- Commit identity and dates are set only as the owner instructs for each commit. Do not write commit-date or identity instructions into repository files.

## Don't break the live product
- Until CP15, the EVM tree (`contracts/`, `oracle/src`, current services, the frontend's EVM path, `render.yaml`'s live worker) is read-only for behaviour. New Solana code goes under `solana/`. Shared packages gain a Solana path behind the `@eros/chain` adapter; never edit the EVM path in place.
- A checkpoint is not `done` while any standing-suite row fails, unless that failure is recorded as pre-existing with its cause.

## Source of truth
1. `docs/spec/risk_spec.md` (spec v1.1, economic baseline v1.0). Read §1–5 and §10 before any economic code. DEC-01..DEC-14 are closed.
2. `docs/spec/book_interface.md`, `docs/spec/oracle_interface.md`, `docs/spec/integration_gates.json`.
3. `docs_port/MAPPING.md` (from CP01) and `docs_port/SPEC_DELTAS.md`. Every chain-forced deviation is a numbered delta; economics never change.
4. The Python reference in `reference/` (`fractions.Fraction`) for every expected value.

## Math and units (non-negotiable)
- Q = one USDC atom × 1e18; 1 lot = 0.001 claim; ticks 1..999 = tick/1000; `PAYOFF_Q_PER_LOT = 1000·Q`; E0 = c, E1 = c + 1000Q·n. Don't divide by WAD twice.
- No floating point anywhere. Use checked arithmetic and explicit signed floor/ceil helpers; truncation toward zero is not a rounding policy.
- Requirements, hazards, k and adverse probabilities round UP. ε′ and usable assets/payouts round DOWN. Any domain failure returns `fullBackingRequired`.
- Never divide by position size or by equity. x = 0 gives zero margin.
- Keep 256-bit widths for exact parity unless the owner approves a narrowing delta.

## Solana program rules
- Check every account: owner, discriminator, signer, PDA seeds with canonical bump, `has_one`, mint and decimals. Reject duplicate mutable accounts. Validate remaining accounts. Deny by default.
- Large state uses zero-copy accounts created client-side. Sweeps and payouts are chunked with cursors and bounded work.
- Emit every event with `emit_cpi!`. Measure CU for every instruction and keep the CU snapshots green.
- Never type a program id, address or key in by hand. Ids come from `anchor keys sync` and addresses from chain state. Keypairs never enter the repo.

## Tests and honesty
- Tests exercise workflows (multi-step journeys, adversarial orderings, invariants across sequences), not trivial getters or copy-pasted cases. Expected values come from the Python reference, hand arithmetic or spec examples, never from the code under test.
- A failing test stays failing until the code is fixed. Never weaken a test.
- Never invent addresses, keys, calibration inputs, command output or results. A check whose tool is missing is `unverified`, not passed. A mock-only pass never counts as a live pass.
- The browser check (only when R12 applies) uses the `browser-skill` skill to click through the real app. Journeys that need a wallet are `unverified (no wallet)` until the owner provides one.

## End-of-turn report
Checkpoint(s) attempted and their status (done / in_progress / unverified / blocked, and why); commands with exit codes; files changed; spec deltas; open questions; what's needed from the owner; next step.
