// CP11 storage: one table per schema entity plus Envio's `_meta` progress rows, on SQLite locally (node:sqlite) or
// Postgres when hosted (pg). Values keep their GraphQL meaning exactly: BigInt (`numeric`) is fixed-width decimal text
// in SQLite (so comparison and ordering stay exact) and NUMERIC(78,0) in Postgres; lists are JSON.
import { DatabaseSync } from 'node:sqlite'
import pg from 'pg'
import { columnFields, refColumn, type Entity, type Field } from './schema.ts'

export type StoreConfig = { kind: 'sqlite'; path: string } | { kind: 'postgres'; url: string }
export type Row = Record<string, unknown>
export type SqlValue = string | number | bigint | null

export interface Sql {
  readonly kind: 'sqlite' | 'postgres'
  all(sql: string, params?: SqlValue[]): Promise<Row[]>
  run(sql: string, params?: SqlValue[]): Promise<void>
}

export interface Store extends Sql {
  readonly entities: ReadonlyMap<string, Entity>
  /** Runs `fn` atomically; nested calls join the outer transaction. */
  transaction<T>(fn: (sql: Sql) => Promise<T>): Promise<T>
  close(): Promise<void>
}

/** Decimal digits of the largest value a numeric column holds (2^256 − 1 has 78). */
export const NUMERIC_DIGITS = 78
export const q = (name: string) => `"${name.replace(/"/g, '""')}"`

export function encodeNumeric(kind: Sql['kind'], v: unknown): SqlValue {
  if (v === null || v === undefined) return null
  const n = typeof v === 'bigint' ? v : BigInt(v as string | number)
  if (n < 0n) throw new Error('numeric: negative values are not indexed')
  const s = n.toString()
  if (s.length > NUMERIC_DIGITS) throw new Error('numeric: value exceeds 78 digits')
  return kind === 'sqlite' ? s.padStart(NUMERIC_DIGITS, '0') : s
}
export function decodeNumeric(v: unknown): string | null {
  if (v === null || v === undefined) return null
  return BigInt(String(v)).toString()
}

/** A JavaScript value for a column of field `f`. */
export function encodeField(kind: Sql['kind'], f: Field, v: unknown): SqlValue {
  if (v === null || v === undefined) return null
  if (f.entity) return String(v)
  if (f.list) return JSON.stringify(v, (_, x) => (typeof x === 'bigint' ? x.toString() : x))
  switch (f.type) {
    case 'BigInt': return encodeNumeric(kind, v)
    case 'Int': {
      const n = Number(v)
      if (!Number.isSafeInteger(n) || n < -(2 ** 31) || n > 2 ** 31 - 1) throw new Error(`Int out of range for ${f.name}: ${v}`)
      return n
    }
    case 'Boolean': return kind === 'sqlite' ? (v ? 1 : 0) : (v ? 'true' : 'false')
    default: return String(v)
  }
}

/** The GraphQL value of a stored column: numeric as a decimal string (Hasura stringifies numerics), Int as a number. */
export function decodeField(f: Field, v: unknown): unknown {
  if (v === null || v === undefined) return null
  if (f.entity) return String(v)
  if (f.list) return JSON.parse(String(v)) as unknown
  switch (f.type) {
    case 'BigInt': return decodeNumeric(v)
    case 'Int': return Number(v)
    case 'Boolean': return v === true || v === 1 || v === '1' || v === 't' || v === 'true'
    default: return String(v)
  }
}

function columnType(kind: Sql['kind'], f: Field): string {
  if (f.entity || f.list) return 'TEXT'
  switch (f.type) {
    case 'BigInt': return kind === 'sqlite' ? 'TEXT' : `NUMERIC(${NUMERIC_DIGITS},0)`
    case 'Int': return kind === 'sqlite' ? 'INTEGER' : 'BIGINT'
    case 'Boolean': return kind === 'sqlite' ? 'INTEGER' : 'BOOLEAN'
    default: return 'TEXT'
  }
}

export const META_COLUMNS = ['chainId', 'progressBlock', 'eventsProcessed', 'bufferBlock', 'firstEventBlock', 'sourceBlock', 'readyAt', 'isReady', 'startBlock', 'endBlock'] as const

export function ddl(kind: Sql['kind'], entities: Entity[]): string[] {
  const out: string[] = []
  for (const e of entities) {
    const cols = columnFields(e).map((f) => `${q(refColumn(f))} ${columnType(kind, f)}${f.name === 'id' ? ' PRIMARY KEY' : ''}`)
    out.push(`CREATE TABLE IF NOT EXISTS ${q(e.name)} (${cols.join(', ')})`)
    for (const f of columnFields(e)) if (f.index || f.entity) out.push(`CREATE INDEX IF NOT EXISTS ${q(`${e.name}_${refColumn(f)}`)} ON ${q(e.name)} (${q(refColumn(f))})`)
  }
  const int = kind === 'sqlite' ? 'INTEGER' : 'BIGINT'
  const bool = kind === 'sqlite' ? 'INTEGER' : 'BOOLEAN'
  out.push(`CREATE TABLE IF NOT EXISTS "_meta" ("chainId" ${int} PRIMARY KEY, "progressBlock" ${int} NOT NULL, "eventsProcessed" ${int} NOT NULL, "bufferBlock" ${int} NOT NULL, "firstEventBlock" ${int}, "sourceBlock" ${int} NOT NULL, "readyAt" TEXT, "isReady" ${bool} NOT NULL, "startBlock" ${int} NOT NULL, "endBlock" ${int})`)
  return out
}

class SqliteSql implements Sql {
  readonly kind = 'sqlite' as const
  constructor(readonly db: DatabaseSync) {}
  async all(sql: string, params: SqlValue[] = []) { return this.db.prepare(sql).all(...(params as never[])) as Row[] }
  async run(sql: string, params: SqlValue[] = []) { this.db.prepare(sql).run(...(params as never[])) }
}

/** `?` placeholders → Postgres `$n`, outside quoted strings and identifiers. */
export function toPostgresParams(sql: string): string {
  let n = 0, out = '', quote = ''
  for (const ch of sql) {
    if (quote) { if (ch === quote) quote = ''; out += ch; continue }
    if (ch === "'" || ch === '"') { quote = ch; out += ch; continue }
    out += ch === '?' ? `$${++n}` : ch
  }
  return out
}

class PostgresSql implements Sql {
  readonly kind = 'postgres' as const
  constructor(readonly client: pg.Pool | pg.PoolClient) {}
  async all(sql: string, params: SqlValue[] = []) {
    return (await this.client.query(toPostgresParams(sql), params.map((p) => (typeof p === 'bigint' ? p.toString() : p)))).rows as Row[]
  }
  async run(sql: string, params: SqlValue[] = []) { await this.all(sql, params) }
}

export async function openStore(config: StoreConfig, entities: Entity[]): Promise<Store> {
  const byName = new Map(entities.map((e) => [e.name, e]))
  if (config.kind === 'sqlite') {
    const db = new DatabaseSync(config.path, { timeout: 5_000 })
    db.exec('PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL; PRAGMA foreign_keys=OFF')
    const sql = new SqliteSql(db)
    for (const s of ddl('sqlite', entities)) db.exec(s)
    let depth = 0
    return {
      kind: 'sqlite', entities: byName, all: sql.all.bind(sql), run: sql.run.bind(sql),
      async transaction(fn) {
        if (depth > 0) return fn(sql)
        depth++
        db.exec('BEGIN IMMEDIATE')
        try {
          const r = await fn(sql)
          db.exec('COMMIT')
          return r
        } catch (e) {
          db.exec('ROLLBACK')
          throw e
        } finally { depth-- }
      },
      async close() { db.close() },
    }
  }
  // Postgres: numerics arrive as strings; BIGINT columns hold slots and indices that fit in a JS number.
  pg.types.setTypeParser(20, (v) => Number(v))
  const pool = new pg.Pool({ connectionString: config.url, max: 4 })
  const root = new PostgresSql(pool)
  for (const s of ddl('postgres', entities)) await root.run(s)
  let active: PostgresSql | undefined
  // Reads (the API) always use the pool, so they see committed data only; a writer uses the `sql` its transaction gets.
  return {
    kind: 'postgres', entities: byName,
    all: (s, p) => root.all(s, p),
    run: (s, p) => root.run(s, p),
    async transaction(fn) {
      if (active) return fn(active)
      const client = await pool.connect()
      active = new PostgresSql(client)
      try {
        await client.query('BEGIN')
        const r = await fn(active)
        await client.query('COMMIT')
        return r
      } catch (e) {
        await client.query('ROLLBACK')
        throw e
      } finally {
        active = undefined
        client.release()
      }
    },
    async close() { await pool.end() },
  }
}
