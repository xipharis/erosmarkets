// CP11 runner, launched by CP08's validator driver (op "cp11") against the validator it owns. Reads one JSON request
// on stdin and prints `CP11_RESULT:<json>`. The indexer state lives in `stateDir` across calls:
//   mode "index"  — rounds until the indexer's finalized slot reaches `untilSlot` (everything the scenario sent so
//                   far), on journal segment `segment` (a new segment after a clock warp discarded older history);
//   mode "crash"  — a round that dies after staging `after` transactions, mid-backfill (no projection);
//   mode "replay" — a fresh database and journal in `replayDir`, backfilled from the start slot;
//   mode "query"  — runs `queries` against the database (and `replayDir`'s, if given) and returns the data.
import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { loadEntities } from '../../src/schema.ts'
import { openStore, q, type Store } from '../../src/store.ts'
import { createApi } from '../../src/api.ts'
import { Projector } from '../../src/projector.ts'
import { ChainSource } from '../../src/source.ts'

type Request = {
  rpcUrl: string; mode: 'index' | 'crash' | 'replay' | 'query'; stateDir: string; replayDir?: string
  chainId: number; segment?: number; startSlot?: number; untilSlot?: number; after?: number
  queries?: Record<string, { query: string; variables?: Record<string, unknown> }>
}

const entities = loadEntities()
const req = JSON.parse(readFileSync(0, 'utf8')) as Request
const json = (v: unknown) => JSON.stringify(v, (_, x) => (typeof x === 'bigint' ? x.toString() : x))

async function open(dir: string, segment: number, startSlot?: number) {
  // A later segment starts where the warped ledger's history starts; every earlier transaction is already applied.
  if (segment > 0 && startSlot === undefined) {
    const { createSolanaRpc } = await import('@solana/kit')
    startSlot = Number(await createSolanaRpc(req.rpcUrl).getFirstAvailableBlock().send())
  }
  const store = await openStore({ kind: 'sqlite', path: join(dir, 'indexer.sqlite') }, entities)
  const source = await ChainSource.openChainOnly({ rpcUrl: req.rpcUrl, journalPath: join(dir, `journal-${segment}.sqlite`), chainId: req.chainId, ...(startSlot !== undefined ? { startSlot } : {}) })
  const projector = await Projector.open(store, source.env, Number(source.manifest.deploySlot))
  return { store, source, projector }
}

async function indexUntil(dir: string, segment: number, startSlot: number | undefined, until: number) {
  const { store, source, projector } = await open(dir, segment, startSlot)
  try {
    let rounds = 0, applied = 0, finalizedSlot = 0
    for (;;) {
      const round = await source.collect(projector)
      const r = await projector.round(round)
      rounds++; applied += r.applied; finalizedSlot = round.finalizedSlot
      if (round.finalizedSlot >= until) break
      if (rounds > 400) throw new Error(`indexer did not reach slot ${until}`)
      await new Promise((ok) => setTimeout(ok, 500))
    }
    return { rounds, applied, finalizedSlot }
  } finally { source.close(); await store.close() }
}

async function dump(store: Store) {
  const out: Record<string, unknown[]> = {}
  for (const e of entities) out[e.name] = await store.all(`SELECT * FROM ${q(e.name)} ORDER BY "id"`)
  return out
}

let result: unknown
if (req.mode === 'index') {
  result = await indexUntil(req.stateDir, req.segment ?? 0, req.startSlot, req.untilSlot ?? 0)
} else if (req.mode === 'crash') {
  const { store, source, projector } = await open(req.stateDir, req.segment ?? 0, req.startSlot)
  let staged = 0
  const crashing = Object.assign(Object.create(Object.getPrototypeOf(projector)), projector, {
    stage: async (signature: string, slot: number, raw: string) => {
      if (staged >= (req.after ?? 1)) throw new Error('CP11 simulated crash mid-backfill')
      staged++
      return projector.stage(signature, slot, raw)
    },
  })
  let crashed = false
  try { await source.collect(crashing) } catch (e) { crashed = /simulated crash/.test(String(e)) || String(e).includes('simulated crash') }
  source.close(); await store.close()
  result = { crashed, staged }
} else if (req.mode === 'replay') {
  result = await indexUntil(req.replayDir!, 0, req.startSlot, req.untilSlot ?? 0)
} else {
  const store = await openStore({ kind: 'sqlite', path: join(req.stateDir, 'indexer.sqlite') }, entities)
  const api = createApi(store, entities)
  const answers: Record<string, unknown> = {}
  for (const [name, { query, variables }] of Object.entries(req.queries ?? {})) answers[name] = JSON.parse(JSON.stringify(await api.execute(query, variables ?? {})))
  const tables = await dump(store)
  let replayTables: unknown
  if (req.replayDir) {
    const replay = await openStore({ kind: 'sqlite', path: join(req.replayDir, 'indexer.sqlite') }, entities)
    replayTables = await dump(replay)
    await replay.close()
  }
  await store.close()
  result = { answers, tables, replayTables }
}
console.log('CP11_RESULT:' + json(result))
