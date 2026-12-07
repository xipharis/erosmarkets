// CP11 indexer service and its backfill/replay tooling.
//
//   node --import tsx src/main.ts --rpc URL --manifest FILE --trust FILE --chain-id N --journal FILE
//        (--db FILE | --postgres URL) [--port N] [--host ADDR, default 127.0.0.1] [--interval-ms N] [--once] [--replay] [--start-slot N]
// --start-slot: only for a private validator that no longer has older history (bounded ledger or clock warp); must equal its first available block.
//
// --once runs a single round (backfill to the finalized head plus the confirmed tail) and exits; otherwise rounds
// repeat every --interval-ms while --port serves the GraphQL API. --replay wipes the database and the scanner
// cursors first, so the next round backfills from the manifest's deploySlot (CP11 task 4). The two stores are reset
// only after the manifest and RPC verify, behind a durable marker: a start that finds the marker (an interrupted
// replay) finishes the reset before reading or serving anything, so an empty database never pairs with advanced cursors.
import { closeSync, existsSync, fsyncSync, openSync, readFileSync, rmSync, writeSync } from 'node:fs'
import { dirname } from 'node:path'
import { loadEntities } from './schema.ts'
import { openStore, q, type StoreConfig } from './store.ts'
import { createApi } from './api.ts'
import { serve } from './server.ts'
import { Projector } from './projector.ts'
import { ChainSource } from './source.ts'
import { keepIndexing } from './recover.ts'

export type Args = {
  rpc: string; manifest: string; trust: string; chainId: number; journal: string; store: StoreConfig
  port?: number; host?: string; intervalMs: number; once: boolean; replay: boolean; startSlot?: number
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
    store: db ? { kind: 'sqlite', path: db } : { kind: 'postgres', url: pg! }, port, ...(get('host') ? { host: get('host')! } : {}), intervalMs: Number(get('interval-ms') ?? 2_000),
    once: argv.includes('--once'), replay: argv.includes('--replay'),
    ...(get('start-slot') === undefined ? {} : { startSlot: Number(get('start-slot')) }),
  }
}

/** The durable "replay in progress" marker, next to the journal. */
export const replayMarker = (journal: string) => `${journal}.replay`

const durable = (path: string) => {
  const fd = openSync(path, 'w'); writeSync(fd, 'replay in progress\n'); fsyncSync(fd); closeSync(fd)
  const dir = openSync(dirname(path), 'r'); fsyncSync(dir); closeSync(dir)
}

/**
 * Removes every indexed row and bookkeeping table and the scanner cursors: the next round starts at deploySlot.
 * The marker is written (and synced) first and removed last; the journal goes before the database, so even without
 * the marker an interruption leaves rows with reset cursors (replay is idempotent: `_applied`), never the reverse.
 * `remove` is injectable only so tests can interrupt the reset.
 */
export async function wipe(args: Pick<Args, 'store' | 'journal'>, remove: (file: string) => void = (f) => rmSync(f)) {
  const marker = replayMarker(args.journal)
  durable(marker)
  for (const f of [args.journal, `${args.journal}-wal`, `${args.journal}-shm`]) if (existsSync(f)) remove(f)
  if (args.store.kind === 'sqlite') {
    for (const f of [args.store.path, `${args.store.path}-wal`, `${args.store.path}-shm`]) if (existsSync(f)) remove(f)
  } else {
    const entities = loadEntities()
    const store = await openStore(args.store, entities)
    try {
      for (const t of [...entities.map((e) => e.name), '_meta', '_undo', '_applied', '_pending']) await store.run(`DROP TABLE IF EXISTS ${q(t)}`)
    } finally { await store.close() }
  }
  rmSync(marker)
}

/**
 * Before the stores are opened: resets them when `--replay` asks or an interrupted replay left its marker, but only
 * after `verify` (the chain source's manifest, trust and RPC checks) passes, so a refused replay keeps the last
 * usable projection. Returns whether it reset.
 */
export async function prepareStores(args: Pick<Args, 'store' | 'journal' | 'replay'>, verify: () => Promise<unknown>) {
  if (!args.replay && !existsSync(replayMarker(args.journal))) return false
  await verify()
  await wipe(args)
  return true
}

/** Waits `ms` or until `signal` aborts, whichever is first; leaves no listener behind either way (one per poll). */
export function pause(ms: number, signal: AbortSignal): Promise<void> {
  if (signal.aborted) return Promise.resolve()
  return new Promise((ok) => {
    const done = () => { clearTimeout(timer); signal.removeEventListener('abort', done); ok() }
    const timer = setTimeout(done, ms)
    signal.addEventListener('abort', done, { once: true })
  })
}

export async function run(args: Args, log: (s: string) => void = (s) => console.log(s)) {
  const config = {
    rpcUrl: args.rpc, manifest: JSON.parse(readFileSync(args.manifest, 'utf8')), trusted: JSON.parse(readFileSync(args.trust, 'utf8')),
    journalPath: args.journal, chainId: args.chainId, ...(args.startSlot === undefined ? {} : { startSlot: args.startSlot }),
  }
  if (await prepareStores(args, () => ChainSource.verify(config))) log('indexer: database and scanner cursors reset; backfilling from the deploy slot')
  const entities = loadEntities()
  const store = await openStore(args.store, entities)
  // A chain source and its projector, opened as a process start does; reopened after an RPC outage (recover.ts).
  const open = async () => {
    const source = await ChainSource.open(config)
    const projector = await Projector.open(store, source.env, Number(source.manifest.deploySlot))
    return {
      round: async () => {
        const round = await source.collect(projector)
        const r = await projector.round(round)
        log(`indexer: finalized ${round.finalizedSlot} head ${round.headSlot}: applied ${r.applied}, tentative ${r.tentative}, rolled back ${r.rolledBack}`)
        if (args.once) stop.abort()
      },
      close: () => source.close(),
    }
  }
  const stop = new AbortController()
  let server: Awaited<ReturnType<typeof serve>> | undefined
  const abort = () => stop.abort()
  process.on('SIGINT', abort); process.on('SIGTERM', abort)
  try {
    const first = await open() // startup checks fail closed, before the API is served
    server = args.port === undefined ? undefined : await serve(createApi(store, entities), args.port, args.host)
    let reuse: typeof first | undefined = first
    await keepIndexing({ open: async () => { const o = reuse ?? await open(); reuse = undefined; return o },
      signal: stop.signal, intervalMs: args.intervalMs, pause, log })
  } finally {
    process.off('SIGINT', abort); process.off('SIGTERM', abort)
    if (server) await new Promise((ok) => server!.close(ok))
    await store.close()
  }
}

if (import.meta.url === `file://${process.argv[1]}`) {
  run(parseArgs(process.argv.slice(2))).catch((e) => { console.error(`indexer: ${e instanceof Error ? e.message : e}`); process.exit(1) })
}
