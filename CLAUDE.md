# CLAUDE.md: Eros Markets on Solana

Eros Markets is a Solana product: four programs (`eros-engine`, `eros-oracle`, `eros-venue`, `eros-native`), the off-chain services, the indexer and the Next.js app. Read `README.md` first.

## Branches and scope
- Development and deploys happen on `dev`. `main` changes only by a merge the owner asks for, and stays Solana-only: a merge never brings EVM code, contracts or docs back.
- Targets: LiteSVM and a local validator for tests; **Solana devnet** for hosting. **Mainnet is not authorized.**
- Never force-push or rewrite pushed history. Commit and push only when the owner asks.
- Commit identity and dates are set only as the owner instructs for each commit. Do not write commit-date or identity instructions into repository files.

## Working on a change
1. Write the workflow tests first, then implement.
2. Run the affected suites: `cargo test --workspace` in `solana/` (programs and crates), the Python reference in `reference/`, and each touched package's type check and tests (`frontend`, `packages/*`, `oracle/*`, `solana/indexer`). Run a browser click-through only when the change can affect what the browser shows; otherwise say why it was skipped.
3. Report what ran, with exit codes, and what is real versus mocked.

## Source of truth
1. `docs/spec/risk_spec.md` (spec v1.1, economic baseline v1.0). Read §1–5 and §10 before any economic code.
2. `docs/spec/book_interface.md` and `docs/spec/oracle_interface.md`.
3. The Python reference in `reference/` (`fractions.Fraction`) for every expected value.

## Math and units (non-negotiable)
- Q = one USDC atom × 1e18; 1 lot = 0.001 claim; ticks 1..999 = tick/1000; `PAYOFF_Q_PER_LOT = 1000·Q`; E0 = c, E1 = c + 1000Q·n. Don't divide by WAD twice.
- No floating point anywhere. Use checked arithmetic and explicit signed floor/ceil helpers; truncation toward zero is not a rounding policy.
- Requirements, hazards, k and adverse probabilities round UP. ε′ and usable assets/payouts round DOWN. Any domain failure returns `fullBackingRequired`.
- Never divide by position size or by equity. x = 0 gives zero margin.
- Keep 256-bit widths unless the owner approves a narrowing change.

## Solana program rules
- Check every account: owner, discriminator, signer, PDA seeds with canonical bump, `has_one`, mint and decimals. Reject duplicate mutable accounts. Validate remaining accounts. Deny by default.
- Large state uses zero-copy accounts created client-side. Sweeps and payouts are chunked with cursors and bounded work.
- Emit every event with `emit_cpi!`. Measure CU for every instruction and keep the CU snapshots green.
- Never type a program id, address or key in by hand. Ids come from `anchor keys sync` and addresses from chain state. Keypairs never enter the repo.

## Tests and honesty
- Tests exercise workflows (multi-step journeys, adversarial orderings, invariants across sequences), not trivial getters or copy-pasted cases. Expected values come from the Python reference, hand arithmetic or spec examples, never from the code under test.
- A failing test stays failing until the code is fixed. Never weaken a test.
- Never invent addresses, keys, calibration inputs, command output or results. A check whose tool is missing is `unverified`, not passed. A mock-only pass never counts as a live pass.
- Journeys that need a wallet are `unverified (no wallet)` until the owner provides one.
