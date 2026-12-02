// CP11 runner, launched by CP08's validator driver (op "cp11") against the validator it owns. Reads one JSON request
// on stdin and prints `CP11_RESULT:<json>`. The indexer state lives in `stateDir` across calls:
//   mode "index"  — rounds until the indexer's finalized slot reaches `untilSlot` (everything the scenario sent so
//                   far), on journal segment `segment` (a new segment after a clock warp discarded older history);
//   mode "crash"  — a real kill: a child indexer process (this runner in mode "index", its staging slowed by
//                   CP11_STAGE_DELAY_MS) is SIGKILLed once it has durably staged `after` transactions, mid-backfill;
//   mode "replay" — a fresh database and journal in `replayDir`, backfilled from the start slot;
//   mode "query"  — runs `queries` against the database (and `replayDir`'s, if given) and returns the data.
import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { columnFields, loadEntities, refColumn } from '../../src/schema.ts'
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
  const delay = Number(process.env.CP11_STAGE_DELAY_MS ?? 0)
  if (delay > 0) {
    const stage = projector.stage.bind(projector)
    projector.stage = async (...args) => { await stage(...args); await new Promise((ok) => setTimeout(ok, delay)) }
  }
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
  const { spawn } = await import('node:child_process')
  const { DatabaseSync } = await import('node:sqlite')
  const after = req.after ?? 1
  const child = spawn(process.execPath, [...process.execArgv, process.argv[1]!], {
    env: { ...process.env, CP11_STAGE_DELAY_MS: '1000' }, stdio: ['pipe', 'ignore', 'inherit'],
  })
  child.stdin.end(JSON.stringify({ ...req, mode: 'index' }))
  const exit = new Promise<{ code: number | null; signal: NodeJS.Signals | null }>((ok) => child.once('exit', (code, signal) => ok({ code, signal })))
  let finished = false
  void exit.then(() => { finished = true })
  // The child's database, read as another process would; its staging table appears with its first round.
  const count = () => {
    try {
      const db = new DatabaseSync(join(req.stateDir, 'indexer.sqlite'), { readOnly: true })
      try { return Number((db.prepare('SELECT COUNT(*) AS n FROM "_pending"').get() as { n: number }).n) } finally { db.close() }
    } catch { return 0 }
  }
  let staged = 0
  for (let i = 0; i < 6000 && !finished; i++) {
    staged = count()
    if (staged >= after) break
    await new Promise((ok) => setTimeout(ok, 20))
  }
  if (!finished) child.kill('SIGKILL')
  const { signal } = await exit
  result = { crashed: signal === 'SIGKILL', staged: count() }
} else if (req.mode === 'replay') {
  result = await indexUntil(req.replayDir!, 0, req.startSlot, req.untilSlot ?? 0)
} else {
  const store = await openStore({ kind: 'sqlite', path: join(req.stateDir, 'indexer.sqlite') }, entities)
  const api = createApi(store, entities)
  const answers: Record<string, unknown> = {}
  for (const [name, { query, variables }] of Object.entries(req.queries ?? {})) answers[name] = JSON.parse(JSON.stringify(await api.execute(query, variables ?? {})))
  const tables = await dump(store)
  // CP11's lifecycle projection compares GraphQL results: every entity, every column, read through the API.
  const graphql: Record<string, unknown> = {}
  for (const e of entities) {
    const r = await api.execute(`{ ${e.name}(order_by: [{ id: asc }]) { ${columnFields(e).map(refColumn).join(' ')} } }`, {})
    if (r.errors?.length) throw new Error(`${e.name}: ${r.errors.map((x) => x.message).join('; ')}`)
    graphql[e.name] = JSON.parse(JSON.stringify((r.data as Record<string, unknown>)[e.name]))
  }
  let replayTables: unknown
  if (req.replayDir) {
    const replay = await openStore({ kind: 'sqlite', path: join(req.replayDir, 'indexer.sqlite') }, entities)
    replayTables = await dump(replay)
    await replay.close()
  }
  await store.close()
  result = { answers, tables, graphql, replayTables }
}
console.log('CP11_RESULT:' + json(result))
