# CP14: Devnet deployment

## Goal
Deploy the Solana product to **devnet** with the same seriousness as the current Monad testnet deployment: verifiable builds, recorded authorities, a manifest generated from chain state, always-on services and a working hosted frontend. Mainnet is not authorized.

## Prerequisites
CP13 done. The human inputs below have been provided.

## Inputs
- `docs/integration/DEPLOYMENT_RUNBOOK.md`, `DEPLOYMENT_PROGRESS.md`, `TESTNET_OPERATIONS.md`, `RENDER_WORKER.md`
- `contracts/script/DeployTestnetRiskBook.s.sol`, `oracle/script/*.s.sol` (deploy, trust set, list market, fund treasury, lock production, native scripts)
- `frontend/src/config/public-manifest.json` (EVM, the reference for the record's shape), `oracle/deployments/*`
- `Dockerfile`, `render.yaml`, `scripts/ops/*`

## Tasks
1. **Verifiable builds** (`solana-verify` or the Anchor verifiable build) of every program. Record the build hashes.
2. **Deploy** with the human-provided deployer key. Hand the upgrade authority to the human-provided multisig (or record it explicitly if it stays a single key on devnet). Never put keys in the repo or in logs.
3. **Initialise.** Create the test USDC mint (6 decimals) with the faucet, `Global`, the registry `Globals` and categories, the oracle trust set (CRE workflow owner and ids, attestors, committee, watchdog), the venue arbiter and the bond treasury funding. Bind `OracleConfig.governance` to a timelock-controlled multisig execution authority (SD-31); verify its controller program, authority derivation, threshold and delay from chain state.
4. **List markets.** The Polymarket-referenced market(s) that mirror the current listings, with made-up calibration clearly marked synthetic, as today. Then the native market on the chosen DEX. Seed the reserves.
5. **Services.** Add a devnet supervisor config and a **new** Render worker for the Solana services, with a persistent disk for journals. Start the publisher, keeper, makers, samplers, panel runner, watchdog, snapshotter, CRE listener and indexer.
6. **Manifest.** Generate `frontend/src/config/public-manifest.solana.json` from chain state, and verify it with the CP09 verifier.
7. **Frontend.** A preview deployment with `NEXT_PUBLIC_CHAIN=solana`, the devnet RPC through the proxy and the Privy Solana app.
8. **Records.** Add `docs_port/DEVNET_DEPLOYMENT.md` with every address, PDA, mint, program hash, authority, deploy slot and the transaction signatures for each step. Every value must come from the chain.

## Deliverables
The devnet deployment, the Solana manifest, the deployment record, the new worker definition and a hosted frontend preview.

## Workflow tests
- **Live smoke on devnet** (same scenarios as CP13, against devnet with short-window listings): `perp_yes` and `disputed_resolution` end to end through the real CRE (Solana Write, not simulated) if the CRE account is live, otherwise the sim forwarder clearly labelled.
- **Manifest verification** of the live manifest → 0.
- **Treasury governance:** `treasury_governance_is_a_timelocked_multisig` verifies the deployed SD-31 controller, refuses execution before the delay and allows an authorized withdrawal/limit change after the delay.
- **Service soak.** 24 hours of continuous operation. Check the journals for stuck entries, the SOL runway, the CU and priority-fee spend, and indexer lag. Record the numbers.
- **Browser check (required), with `browser-skill`, on the hosted preview:**
  - Journeys A and B on devnet with the test wallet.
  - Journey C on the short-window market once it resolves.
  - Screenshots go in `artifacts/port/CP14/browser/`.
  - Repeat Journey A on the live EVM frontend to show it's unaffected.

## Exit criteria
- Every program is deployed, its verifiable-build hash matches, and the authorities are recorded
- The live manifest verifier → 0
- The live smoke scenarios pass, with each component marked real vs sim
- The 24 h soak has no stuck journals
- R12 A, B and C pass on devnet with screenshots
- Standing suite R1–R11 pass

## Don't-break rules
The Monad deployment, its Render worker and its manifest stay live and untouched. The Solana services use a separate worker, disk and keys.

## Human inputs needed
- Deployer, upgrade-authority and multisig keys; devnet SOL.
- CRE account and workflow owner.
- RPC provider key, Privy Solana app, and Render account access for the new worker.

## Risks / notes
Devnet faucets are rate-limited. Budget SOL for program deploys (rent for large `.so` files), large market accounts and the services' fee runway before starting.
