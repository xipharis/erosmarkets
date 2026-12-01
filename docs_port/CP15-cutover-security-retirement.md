# CP15: Security review, cutover and EVM retirement

## Goal
Finish the port safely:
- run a Solana-specific security review;
- close every spec delta and test cross-reference;
- update the public docs;
- with explicit human approval, make Solana the default and archive the Monad/EVM code.

## Prerequisites
CP14 done, with the 24 h soak passed.

## Inputs
Everything in `docs_port/` (`MAPPING.md`, `SPEC_DELTAS.md`, `CAPACITY.md`, `DEVNET_DEPLOYMENT.md`), `README.md`, `docs/`, `docs_oracle/`, `docs_frontend/`, `frontend/README.md`, `nativemarket.md`, `docs/integration/PROTOCOL_AUDIT_20261007.md`, `docs/integration/DEEP_AUDIT_20261007.md`.

## Tasks
1. **Security review checklist.** Run it on every program instruction and record the findings in `docs_port/SECURITY_REVIEW.md`. This is technical validation by the team, not an independent audit, and the document must say so.
   - Account ownership and discriminator checks; signer checks; PDA seeds and canonical bumps.
   - No duplicate mutable accounts; remaining-accounts validation.
   - CPI target program ids pinned; no arbitrary CPI; PDA signer seeds can't be reused by other markets.
   - Checked arithmetic everywhere; rounding direction audited against the spec.
   - Account close and rent reclaim can't be abused (no revival attacks); re-initialisation is blocked.
   - SPL Token vs Token-2022: either reject Token-2022 mints or handle transfer fees and hooks explicitly.
   - Ed25519 introspection checks the exact instruction index, offsets and message bytes.
   - Sim mode is locked on production configs; upgrade authority policy.
   - CU-exhaustion griefing: a user can't make keeper paths or matching fail permanently.
   - Each prior EVM audit finding (`contracts/test/audit/findings`, the audit docs) is checked for a Solana equivalent.
2. **Fuzzing.** Run a coverage-guided fuzz campaign (for example Trident, or `cargo-fuzz` on instruction decoders plus the state machine) for at least the recorded duration. Every crash becomes a regression test.
3. **Spec-delta closure.** Every `SD-xx` is approved or rejected, and every one of its test IDs exists and passes. The CP01 cross-reference check now has to pass.
4. **Docs.** Update `README.md` (Solana prerequisites, quick start, devnet addresses from `DEVNET_DEPLOYMENT.md`, architecture), the runbooks and the frontend README. Leave the Monad deployment documented as historical.
5. **Cutover. This needs explicit human approval and is done as separate commits.**
   - Switch the default `NEXT_PUBLIC_CHAIN` to `solana`.
   - Retire the Monad worker only when the human says so.
   - Move the EVM code to `legacy/evm/`, or keep it in place, as the human decides. Keep the git history. Never delete the code without approval.
   - Remove the EVM adapter path only after a further explicit approval.

## Deliverables
`SECURITY_REVIEW.md`, fuzzing reports, closed `SPEC_DELTAS.md`, updated docs, and the cutover commits (after approval).

## Workflow tests
- **The full standing suite R1–R12** on the final candidate commit, plus `--scenario all` and the chaos pass from CP13, plus the devnet live smoke from CP14.
- **Browser check (required), with `browser-skill`, on the cutover build:** Journeys A, B and C with Solana as the default chain, and Journey A once more on the EVM build if it's still deployed. Screenshots go in `artifacts/port/CP15/browser/`.
- **Upgrade drill on devnet.** Ship a no-op program upgrade through the recorded upgrade authority, re-verify the build hash and the manifest, and run the live smoke again.

## Exit criteria
- `SECURITY_REVIEW.md` has no open high or critical items
- The spec-delta cross-reference check → 0
- R1–R12 pass on the candidate commit, with the SHA recorded
- The human's explicit cutover approval is recorded in `STATUS.md` before any cutover commit

## Don't-break rules
No mainnet deployment. No deleting EVM code or retiring the Monad deployment without explicit approval. Approval for one step doesn't extend to the next.

## Human inputs needed
Approval of each cutover step, the final decision on keeping or archiving the EVM code, and whether to commission an independent audit before any mainnet discussion.

## Risks / notes
Keep the parity harness (R8) running for as long as the EVM code exists. It's the cheapest way to catch a regression in either implementation.
