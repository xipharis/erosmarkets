# CP11: Indexer

## Goal
Index Solana program events into the same entities and GraphQL shape as `oracle/indexer/schema.graphql`, so the frontend's history, resolution and activity views work without changing their queries.

## Prerequisites
CP09 done. CP10's `ProgramEventScanner` is available.

## Inputs
- `oracle/indexer/schema.graphql`, `config.yaml`, `config.fresh-testnet.yaml`, `src/*`, `test/*`, `scripts/*`
- `oracle/packages/oracle-sdk/src/indexer.ts`
- Frontend consumers: `frontend/src/lib/history*.ts`, `frontend/src/lib/market-activity.ts`, `frontend/src/server/resolution-events.ts`, `frontend/src/server/price-history.ts`, `frontend/src/app/api/*`

## Tasks
1. **Pick the engine.** Check whether Envio HyperIndex supports Solana program events (Anchor `emit_cpi!`) well enough for every event in `MAPPING.md`. If it does, port `config.yaml` and the handlers. If not, build `solana/indexer`: a Bun/Node service using `ProgramEventScanner`, storing to Postgres (SQLite locally), and serving the same GraphQL schema. Record the decision and evidence in `SPEC_DELTAS.md`.
2. **Handlers.** Port the handlers entity by entity. Event ids become `signature:instructionIndex:innerIndex`. Block numbers become slots, with timestamps from block time.
3. **Commitment.** Index at `confirmed` for UI freshness, and mark rows `finalized` once their slot is finalized. Rows from a dropped fork are removed. The frontend's existing finality wording keeps its meaning.
4. **Backfill and replay.** Start from the manifest's `deploySlot`, keep a resumable cursor, and make the indexer idempotent on replay.

## Deliverables
A working indexer (Envio config or `solana/indexer`), an unchanged GraphQL schema (additions only), backfill and replay tooling, and tests.

## Workflow tests
- **Lifecycle projection.** Run the CP06 `halt_payout_chunks_claim_once` and CP07 disputed-resolution scenarios on a local validator with the indexer attached. The GraphQL results (market state history, resolution stages, trades, claims) equal a projection worked out independently from the scenario script.
- **Restart and replay.** Kill the indexer mid-backfill and restart. Then wipe the database and replay from `deploySlot`. Both final databases are identical.
- **Fork handling.** Feed the processor a confirmed but not finalized slot that is later skipped. Its rows disappear and no orphans are left.
- **Query compatibility.** Run every GraphQL query the frontend and services use (extract them automatically from the code) against both the EVM indexer fixture and the Solana indexer. Both return the same shape.

## Exit criteria
- Indexer test command → 0
- The lifecycle-projection and replay workflows pass
- Standing suite R1–R10 and R12 Journey A pass

## Don't-break rules
The live Envio EVM indexer and its config stay untouched and running.

## Human inputs needed
Envio or hosting account and RPC credentials, if the hosted path is used.

## Risks / notes
Transactions that ran out of compute or failed emit no events. Index only successful transactions, and record failed keeper attempts in service journals, not in the indexer.
