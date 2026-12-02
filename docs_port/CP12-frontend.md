# CP12: Frontend on Solana

## Goal
Run the Next.js trading app on Solana wallets, RPC and programs with the **UI and UX unchanged**. Same pages, same components, same numbers and same wording. Only the chain layer changes.

## Prerequisites
CP09 done. CP10 and CP11 are needed for live data, and their local versions are enough.

## Inputs
- `frontend/src/config/{chain,deployment,native}.ts`, `frontend/src/config/public-manifest*.json`
- Chain layer:
  - `frontend/src/lib/`: public-client, read-rpc-transport, rpc-proxy, reads, order-reads, history-reads, oracle-reads, collateral-queries, pinned-read, tx, transaction-lock, transaction-errors, finality, instant-calls, delegated-*, trade-intent, close-to-wallet, wallet-safety, deployment-check, units, capabilities
- Wallet: `frontend/src/components/{providers,privy-wallet-provider,wallet*,test-usdc-faucet}.tsx`
- Server: `frontend/src/server/*`, `frontend/src/app/api/*` (rpc, trade, permissions, protection, price-history, resolution-events, market-activity, kuru-trades)
- Tests: `frontend/tests/*`, `frontend/e2e/*`, `frontend/playwright.config.mjs`
- Frontend docs: `frontend/AGENTS.md`, `frontend/CLAUDE.md`, `frontend/DESIGN.md`, `frontend/PRODUCT.md`

## Tasks
1. **Chain selection.** `NEXT_PUBLIC_CHAIN=evm|solana` picks the `@eros/chain` adapter and the manifest. EVM stays the default until CP15.
2. **Wallets.** Use Privy Solana embedded wallets and external Solana wallets through Privy (wallet-standard). Port the wallet picker, the session, embedded-wallet export, and the wallet-safety checks (wrong cluster, wrong program, unexpected instructions).
3. **Reads.** Fetch accounts with the generated decoders, batched with `getMultipleAccounts` and pinned to a slot (`pinned-read` semantics). Computed views go through `simulateTransaction` of `view_*` instructions, or through the preview-math package. The RPC proxy keeps the provider key server-side (`MONAD_RPC_URL` becomes `SOLANA_RPC_URL`).
4. **Transactions.** `tx.ts` builds instructions, sets the CU limit (from simulation) and the priority fee, uses ALTs, signs through Privy, sends, then confirms at `confirmed` and shows the existing finality states at `finalized`. Keep the transaction lock and the user-facing errors (via the CP09 error map).
5. **Units and display.** Addresses are base58, with the same shortening. Explorer links point to the devnet explorer. All amounts still go through `lib/units.ts`, with Q, lots and ticks unchanged.
6. **Faucet.** The test USDC faucet calls the CP07 faucet instruction. Add a SOL airdrop helper on localnet and devnet.
7. **Native spot UI.** Wire the CP08 DEX trades route. Spot-terminal order placement and cancellation were deferred from CP08 and remain open in this task, after the CP09 adapter/SDK.
8. **Delegated trading and protection.** Wire the CP10 automation for Solana. Permissions UI grants and revokes Privy Solana signers.

## Deliverables
A frontend that builds and runs with `NEXT_PUBLIC_CHAIN=solana` against the local stack and with `evm` against Monad, updated unit tests, and Playwright specs for both chains.

## Workflow tests
- **Unit and integration (no trivial tests).**
  - Ticket preview → built instruction → the simulated result matches the preview's margin and fees.
  - Pinned reads stay consistent across a slot change in the middle of a render.
  - Wallet-safety rejects a transaction aimed at another program or cluster.
- **Playwright (both chains).** The journeys in `TESTING.md` R12 A and B, automated, on the local Solana stack and on the EVM fixture. They run in CI.
- **Hands-on browser check with `browser-skill` (required).**
  1. Load the `browser-skill` skill and start the app with `NEXT_PUBLIC_CHAIN=solana` against the local stack.
  2. Click through Journey A: markets list, a market page, docs, resolution, portfolio.
  3. Click through Journey B with the human-provided test wallet: faucet → deposit → passive limit order → cancel → crossing order fills → close → withdraw.
  4. At each step, check the UI numbers against an on-chain read made with the SDK.
  5. Read the console for errors, and save screenshots to `artifacts/port/CP12/browser/`.
  6. Repeat Journey A with `NEXT_PUBLIC_CHAIN=evm` to prove the EVM app didn't break.

## Exit criteria
- `npm run typecheck --prefix frontend` and `npm test --prefix frontend` → 0
- `npm run build --prefix frontend` → 0 for both `NEXT_PUBLIC_CHAIN` values
- Playwright → 0 on both chains
- R12 Journeys A and B on Solana pass by hand with `browser-skill`, with screenshots. Journey B is marked `unverified` only if no wallet was provided.
- Standing suite R1–R10 pass

## Don't-break rules
Don't redesign anything. Visual diffs on the market page and ticket (Playwright screenshots, EVM vs Solana, with the same fixture data) must show no layout change beyond the address format.

## Human inputs needed
A test wallet or Privy test login usable from the agent's browser profile, and a Privy app with Solana enabled.

## Risks / notes
Privy's Solana support and its React APIs differ from the wagmi connector. Keep the wallet code behind the adapter so components don't care which chain is active.
