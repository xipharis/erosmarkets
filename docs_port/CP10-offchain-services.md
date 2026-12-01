# CP10: Off-chain services on Solana

## Goal
Move every off-chain service to the Solana adapter while keeping its safety properties: durable journals, no duplicate submissions, finalized-only state changes, and operator recovery. That covers the price publisher, market operators (keeper, makers, samplers), resolution services (panel runner, watchdog, snapshotter, committee console, CRE listener) and Privy automation.

## Prerequisites
CP09 done.

## Inputs
- Price publisher: `packages/pricefeed/src/*`, especially `monad-*.ts` (budget, gas quote, keys, lifecycle, nonce recovery, pipeline, preflight, rpc, service, signers), `durable-*.ts`, `nonce-recovery-journal.ts`, `local-*`, `polymarket.ts`, `publication.ts`, `receipts.ts`; `packages/pricefeed/test/*`
- Market ops: `oracle/services/market-ops`, `oracle/services/keeper`, `scripts/e2e/*.mjs|ts` (makers, keeper-observer, samplers, leveraged/live traders, policies), `scripts/ops/*` (market-supervisor, auto-topup, gas-runway, runner-handoff, render-entrypoint)
- Resolution: `oracle/services/panel-runner`, `watchdog`, `snapshotter`, `committee-console`, `local-integration`, `oracle/workflows/{listen,resolution,dryrun}`
- Automation: `services/automation/worker.ts`, `frontend/src/server/{automation,policy,protection-rule-store,reconcile,trade,privy}.ts`, `frontend/privy-policies/*`, `frontend/scripts/privy-policies.ts`
- `Dockerfile`, `render.yaml`, `docs/integration/RENDER_WORKER.md`, `oracle/services/README.md`

## Tasks
1. **Transaction pipeline (shared).** A `solana-tx` module for every service:
   - keypair or KMS signer;
   - compute-unit estimate from simulation plus a margin;
   - priority fee from recent fees, capped by budget;
   - ALT use.
   Send and confirm at `confirmed`. Mark state final only at `finalized`. A journal records the signature, the last valid block height and the status. This replaces EVM nonces and `nonce-recovery-journal`. The rules:
   - re-send the **same signed tx** until its blockhash expires;
   - after expiry, re-check by signature before building a new tx;
   - never double-apply.
   Port `monad-budget` and `gas-runway` to SOL balance and fee runway.
2. **Price publisher.** Polymarket collection stays the same. Signing becomes ed25519 over the CP07 domain digest. Publication becomes an `submit_observation` transaction carrying the Ed25519 precompile instruction. Port the durable relay and pipeline, and keep the recovery journals' guarantees.
3. **Market ops.** Port keeper loops (touch, sweeps with cursors, liquidation, payout chunks, finalize via router), makers (quote placement, epoch repair, cleanup, paired maintenance, readiness), samplers (book depth capture) and the supervisor to the adapter. Keep the existing policy modules and their tests; only the chain I/O changes.
4. **Event scanning.** Replace log range scans with a `ProgramEventScanner`:
   - `getSignaturesForAddress` (paged, `finalized`) → `getTransaction` → decode `emit_cpi!` events;
   - a durable cursor (last processed signature and slot);
   - an idempotent processor.
   Use it in the panel runner, watchdog, snapshotter and CRE listener.
5. **Panel runner.** The submission journal stores the tx signature and moves pending → confirmed → finalized. "Complete" requires a finalized transaction containing the matching `PanelResultAccepted` event (market, phase, evidence hash), the same rule as today.
6. **CRE listener.** Poll `ResolutionRequested` events. For each request, read the FeedSpec from the registry and invoke the CRE workflow with an HTTP-trigger payload: market id, spec hash, FeedSpec. The workflow writes through the Solana Write capability to `on_report`. Keep the durable queue and checkpoint from `oracle/workflows/listen`.
7. **Watchdog, snapshotter, committee console.** Port reads, heartbeats, disputes (through `eros-venue`) and committee ed25519 multi-signing.
8. **Automation.** Switch to Privy Solana embedded wallets with delegated signing. Regenerate the policies so they allow only specific `eros-engine` instructions on allowlisted market accounts, and keep protection orders reduce-only. Port reconciliation to signatures.
9. **Packaging.** In the Dockerfile, replace `cast` with the pinned Solana CLI. Add `solana` targets to the supervisor config. Keep the EVM path selectable until CP15. Update `render.yaml` only by adding a second worker definition. Don't change the live one.

## Deliverables
`solana-tx` and `ProgramEventScanner` modules, Solana adapters for each service, updated Privy policy files (Solana), and Docker/Render updates as additions.

## Workflow tests
- **Publisher outage and recovery.** Kill the publisher mid-send. On restart, the journal resolves the in-flight signature with no duplicate observation and no skipped sequence. Then let a blockhash expire and check the rebuild-after-check path.
- **Keeper drives a market from trading to claims.** On a local validator with the engine and oracle programs: the keeper alone walks a market through wind-down stages, halt, chunked preparation and finalize, with the RPC failing intermittently (fault-injecting proxy). The keeper never submits work out of order and always converges.
- **Maker under stress.** Makers quote both sides. Epochs change (cancel-all), the index moves and fills come in. The makers repair and re-quote within policy, and never leave orders at a stale epoch.
- **Panel runner exactly-once.** Restart the runner at each journal stage. No market ever gets two accepted panel results, and finalized-only completion holds.
- **CRE path.** The listener detects a request, runs the CRE workflow simulation, and the report lands through the sim forwarder. A second run for the same request is a no-op.
- **Automation policy enforcement.** With a test Privy app (if available): the delegated signer can place a reduce-only protection order, but transfer, a different program and a non-reduce-only order are all rejected **by Privy**. Without a Privy app this row is `unverified`; local doubles don't count.
- Keep every existing policy unit test in `scripts/e2e/*.test.*`, `scripts/ops/*.test.*` and `packages/pricefeed/test/*` passing **unchanged**.

## Exit criteria
- Every service's test command → 0 (list each command in the turn log; together they are R10)
- The keeper-drives-market and publisher-recovery workflows pass on a local validator
- Standing suite R1–R10 and R12 Journey A pass, and the live EVM supervisor's config is untouched

## Don't-break rules
The EVM services remain deployable from the same image. Never point a Solana service at an EVM key, or the other way round. Keys stay separate per chain and per role.

## Human inputs needed
CRE account and workflow owner, RPC provider key, Privy Solana app and policies.

## Risks / notes
Solana RPC `getSignaturesForAddress` paging and retention differ between providers. Choose a provider with full history for devnet, or make the indexer (CP11) the source of truth.
