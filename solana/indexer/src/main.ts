// CP11 indexer service and its backfill/replay tooling.
//
//   node --import tsx src/main.ts --rpc URL --manifest FILE --trust FILE --chain-id N --journal FILE
//        (--db FILE | --postgres URL) [--port N] [--interval-ms N] [--once] [--replay] [--start-slot N]
// --start-slot: only for a private validator that no longer has older history (bounded ledger or clock warp); must equal its first available block.
//
// --once runs a single round (backfill to the finalized head plus the confirmed tail) and exits; otherwise rounds
// repeat every --interval-ms while --port serves the GraphQL API. --replay wipes the database and the scanner
// cursors first, so the next round backfills from the manifest's deploySlot (CP11 task 4).
import { existsSync, readFileSync, rmSync } from 'node:fs'
import { loadEntities } from './schema.ts'
import { openStore, q, type StoreConfig } from './store.ts'
import { createApi } from './api.ts'
import { serve } from './server.ts'
import { Projector } from './projector.ts'
import { ChainSource } from './source.ts'

export type Args = {
  rpc: string; manifest: string; trust: string; chainId: number; journal: string; store: StoreConfig
  port?: number; intervalMs: number; once: boolean; replay: boolean; startSlot?: number
}

export function parseArgs(argv: string[]): Args {
  const get = (name: string) => { const i = argv.indexOf(`--${name}`); return i >= 0 ? argv[i + 1] : undefined }
  const need = (name: string) => { const v = get(name); if (!v) throw new Error(`--${name} is required`); return v }
  const db = get('db'), pg = get('postgres') ?? process.env.INDEXER_POSTGRES_URL
  if (!!db === !!pg) throw new Error('exactly one of --db (SQLite) or --postgres is required')
  const chainId = Number(need('chain-id'))
  if (!Number.isSafeInteger(chainId) || chainId <= 0 || chainId > 2 ** 31 - 1) throw new Error('--chain-id must be a positive 32-bit integer')
  const port = get('port') === undefined ? undefined : Number(get('port'))
  return {
    rpc: need('rpc'), manifest: need('manifest'), trust: need('trust'), chainId, journal: need('journal'),
    store: db ? { kind: 'sqlite', path: db } : { kind: 'postgres', url: pg! }, port, intervalMs: Number(get('interval-ms') ?? 2_000),
    once: argv.includes('--once'), replay: argv.includes('--replay'),
    ...(get('start-slot') === undefined ? {} : { startSlot: Number(get('start-slot')) }),
  }
}

/** Removes every indexed row and bookkeeping table and the scanner cursors: the next round starts at deploySlot. */
export async function wipe(args: Pick<Args, 'store' | 'journal'>) {
  if (args.store.kind === 'sqlite') {
    for (const f of [args.store.path, `${args.store.path}-wal`, `${args.store.path}-shm`]) if (existsSync(f)) rmSync(f)
  } else {
    const entities = loadEntities()
    const store = await openStore(args.store, entities)
    for (const t of [...entities.map((e) => e.name), '_meta', '_undo', '_applied', '_pending']) await store.run(`DROP TABLE IF EXISTS ${q(t)}`)
    await store.close()
  }
  for (const f of [args.journal, `${args.journal}-wal`, `${args.journal}-shm`]) if (existsSync(f)) rmSync(f)
}

export async function run(args: Args, log: (s: string) => void = (s) => console.log(s)) {
  if (args.replay) await wipe(args)
  const entities = loadEntities()
  const store = await openStore(args.store, entities)
  const source = await ChainSource.open({
    rpcUrl: args.rpc, manifest: JSON.parse(readFileSync(args.manifest, 'utf8')), trusted: JSON.parse(readFileSync(args.trust, 'utf8')),
    journalPath: args.journal, chainId: args.chainId, ...(args.startSlot === undefined ? {} : { startSlot: args.startSlot }),
  })
  const projector = await Projector.open(store, source.env, Number(source.manifest.deploySlot))
  const server = args.port === undefined ? undefined : await serve(createApi(store, entities), args.port)
  const stop = new AbortController()
  const abort = () => stop.abort()
  process.on('SIGINT', abort); process.on('SIGTERM', abort)
  try {
    do {
      const round = await source.collect(projector)
      const r = await projector.round(round)
      log(`indexer: finalized ${round.finalizedSlot} head ${round.headSlot}: applied ${r.applied}, tentative ${r.tentative}, rolled back ${r.rolledBack}`)
      if (args.once) break
      await new Promise((ok) => { const t = setTimeout(ok, args.intervalMs); stop.signal.addEventListener('abort', () => { clearTimeout(t); ok(null) }, { once: true }) })
    } while (!stop.signal.aborted)
  } finally {
    process.off('SIGINT', abort); process.off('SIGTERM', abort)
    if (server) await new Promise((ok) => server.close(ok))
    source.close()
    await store.close()
  }
}

if (import.meta.url === `file://${process.argv[1]}`) {
  run(parseArgs(process.argv.slice(2))).catch((e) => { console.error(`indexer: ${e instanceof Error ? e.message : e}`); process.exit(1) })
}
