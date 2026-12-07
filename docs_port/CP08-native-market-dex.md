# CP08: Native market on a Solana DEX (replaces Kuru)

## Goal
Rebuild the Eros-native market on Solana. YES/NO outcome tokens are SPL mints, issued by an outcome vault and traded on a Solana order-book DEX. A perp on the same event uses the DEX YES price as its index, and both resolve through `eros-oracle`.

## Prerequisites
CP05 and CP07 done.

## Inputs
- `contracts/src/native/NativeOutcomeVault.sol`, `OutcomeToken.sol`, `INativeMarketReads.sol`
- `oracle/src/native/SpotMarketFactory.sol`, `SpotResolutionAnchor.sol`
- `contracts/test/native/*`, `oracle/test/native/*`
- `packages/pricefeed/src/native/*`, `packages/pricefeed/scripts/native-spot/*`, `scripts/native-market/*.sh`
- `frontend/src/config/native.ts`, `frontend/src/lib/native.ts`, `frontend/src/lib/spot.ts`, `frontend/src/lib/spot-math.ts`, `frontend/src/components/spot-terminal.tsx`, `frontend/src/server/kuru-trades.ts`, `frontend/src/app/api/kuru-trades/[engine]/route.ts`, `frontend/src/abi/kuru.ts`, `frontend/src/abi/nativeVault.ts`
- `nativemarket.md`, `oracle/deployments/native/*`

## Tasks
1. **Pick the DEX.** Check at the time of this checkpoint which order-book DEX:
   - is deployed and usable on **devnet**;
   - has a maintained Rust crate or IDL;
   - allows permissionless market creation for arbitrary SPL mints;
   - exposes an order book that can be read on-chain (for the index) and off-chain (for the UI).
   The candidates are Phoenix and OpenBook v2. Record the evidence: program ids, crate versions, docs links. If neither qualifies, the fallback is an Eros spot program that reuses `eros-book` with spot settlement, and that is logged as a spec delta.
2. **`eros-native` program.**
   - `create_outcome_mints`: YES and NO mints, with the vault PDA as mint authority. Decimals are chosen so that 1 YES + 1 NO = 1 USDC exactly.
   - `split`: USDC → YES + NO. `merge`: YES + NO → USDC.
   - `redeem` after resolution: YES pays 1 or 0; INVALID follows the spec's INVALID price.
   Vault backing invariant: USDC held = outstanding pairs.
3. **Spot factory.** Create the DEX markets for YES/USDC and NO/USDC through CPI or client scripts, and record them in the registry's native config.
4. **Index source.** Add a `DexIndexSource` that reads the DEX YES book (best bid and ask, plus depth) and produces observations for `eros-engine` through the existing SourceGuards (freshness, spread and depth rules from `pricing/SourceGuards.sol`). Decide in SPEC_DELTAS whether it is read on-chain via a CPI-free account read, or by the publisher signing the observations as today.
5. **Resolution anchor.** Port `SpotResolutionAnchor` so that native spot and perp resolve together from one oracle outcome.
6. **Services and UI.**
   - Port the native publisher, arb, breaker, quotes and keeper scripts (`scripts/native-market/*`) to the DEX SDK.
   - Replace `kuru-trades` with `dex-trades` (route + server).
   - Update the spot terminal to place and cancel DEX orders, behind the same component API.

## Deliverables
`solana/programs/eros-native`, the DEX integration crate and TS module, the DEX evidence note in `SPEC_DELTAS.md`, ported native scripts, and the frontend spot path for Solana.

## Workflow tests
- **Native market lifecycle.**
  1. Create mints and the DEX markets.
  2. A maker splits USDC and quotes YES; a taker buys YES on the DEX.
  3. The perp index follows the DEX mid through the guards.
  4. A perp trade opens.
  5. The oracle resolves YES, and spot and perp settle together.
  6. YES holders redeem 1 USDC, NO holders 0, and perp payouts match the reference.
  Run it again for INVALID.
- **Vault solvency under churn.** Property test with random split, merge, trade and redeem. Vault USDC always equals outstanding pairs. No mint without matching deposits.
- **Index manipulation guard.** A thin or crossed DEX book, a stale book or a one-sided book must make the guards refuse the observation, so the perp falls back as the spec requires instead of following the manipulated price.
- **Browser (R12 Journey C step 3).** Split, trade YES on the spot terminal, merge, then redeem after resolution, on the local stack once CP12/CP13 exist. Until then, this is covered by the scripted test above.

## Exit criteria
- `cargo test -p eros-native-tests` → 0 (against the real DEX program loaded into LiteSVM or a local validator; a mock DEX doesn't count)
- The native lifecycle workflow passes on a local validator with the real DEX program. Owner-approved SD-12 audit correction: use the pinned official-source build because the old devnet executable lacks FillOrKill.
- Standing suite R1–R9 and R12 Journey A pass

## Don't-break rules
The Monad native market (Kuru) keeps running until CP15. The Kuru code paths stay intact behind the chain adapter.

## Human inputs needed
Confirm the chosen DEX. Any DEX listing fees or market-creation costs on devnet.

## Risks / notes
DEX programs and IDLs change. Pin the program id, source, SDK, dependencies and executable. CP08 local integration uses the approved official-source build (SD-12); CP14 must verify the deployed executable supports that interface before public use.
