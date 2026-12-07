// CP11 "query compatibility" helpers: load a dataset into a fresh indexer database, pick query variables from that
// dataset (so the queries return rows rather than empty lists), and compare response shapes.
import { readFileSync } from 'node:fs'
import type { OperationDefinitionNode, TypeNode } from 'graphql'
import { loadEntities } from '../../src/schema.ts'
import { openStore, q, type Store } from '../../src/store.ts'
import { EntityStore, type EntityRow } from '../../src/entities.ts'

type Row = Record<string, unknown>
export const entities = loadEntities()

/** The EVM indexer fixture (test/evm-fixture/export.test.ts): Envio's rows, bigints written as `"<digits>n"`. */
export function evmFixture(): { chainId: number; afterReplayBlock: number; rows: Record<string, Row[]> } {
  return JSON.parse(readFileSync(new URL('../fixtures/evm-indexer-rows.json', import.meta.url), 'utf8'),
    (_, v) => (typeof v === 'string' && /^-?\d+n$/.test(v) ? BigInt(v.slice(0, -1)) : v))
}

/** Writes Envio entity objects through the indexer's own entity writer (all final, as Envio's rows are). */
export async function storeFromEntities(rows: Record<string, Row[]>, meta: Row): Promise<Store> {
  const store = await openStore({ kind: 'sqlite', path: ':memory:' }, entities)
  await store.transaction(async (sql) => {
    const w = new EntityStore(sql, new Map(entities.map((e) => [e.name, e])))
    for (const [name, list] of Object.entries(rows)) for (const r of list) await w.set(name, r as EntityRow)
  })
  await insertMeta(store, meta)
  return store
}

/** Inserts database rows exactly as the Solana indexer stored them (the validator runs' table dumps). */
export async function storeFromTables(tables: Record<string, Row[]>, meta: Row): Promise<Store> {
  const store = await openStore({ kind: 'sqlite', path: ':memory:' }, entities)
  for (const [name, list] of Object.entries(tables)) {
    for (const r of list) {
      const cols = Object.keys(r)
      await store.run(`INSERT INTO ${q(name)} (${cols.map(q).join(',')}) VALUES (${cols.map(() => '?').join(',')})`, cols.map((c) => r[c] as never))
    }
  }
  await insertMeta(store, meta)
  return store
}

async function insertMeta(store: Store, m: Row) {
  const cols = Object.keys(m)
  await store.run(`INSERT INTO "_meta" (${cols.map(q).join(',')}) VALUES (${cols.map(() => '?').join(',')})`, cols.map((c) => m[c] as never))
}

/** `_meta` for a dataset indexed through `block` (Envio's chain metadata row; the projector writes the same columns). */
export const metaRow = (chainId: number, block: number): Row => ({
  chainId, progressBlock: block, eventsProcessed: 1, bufferBlock: block, firstEventBlock: 1, sourceBlock: block, readyAt: '1', isReady: 1, startBlock: 0, endBlock: null,
})

/** Query variables chosen from the dataset's own rows, by name; unknown names fall back to a typed sample. */
export function variablesFor(op: OperationDefinitionNode, pick: Record<string, unknown>): Record<string, unknown> {
  const sample = (t: TypeNode): unknown => {
    if (t.kind === 'NonNullType') return sample(t.type)
    if (t.kind === 'ListType') return [sample(t.type)]
    return ({ Int: 1000, String: 'x', numeric: '1', Boolean: true } as Record<string, unknown>)[t.name.value] ?? null
  }
  return Object.fromEntries((op.variableDefinitions ?? []).map((v) => {
    const name = v.variable.name.value
    return [name, name in pick ? pick[name] : /offset$/i.test(name) ? 0 : /limit$/i.test(name) ? 1000 : sample(v.type)]
  }))
}

/** A response's shape: object keys and value types; a list's shape is that of its elements; null is "absent". */
export type Shape = null | 'string' | 'number' | 'boolean' | { list: Shape } | { [key: string]: Shape }
export function shapeOf(v: unknown): Shape {
  if (v === null || v === undefined) return null
  if (Array.isArray(v)) return { list: v.map(shapeOf).reduce<Shape>((a, b) => merge(a, b, '[]'), null) }
  if (typeof v === 'object') return Object.fromEntries(Object.keys(v as object).sort().map((k) => [k, shapeOf((v as Row)[k])]))
  return typeof v as 'string' | 'number' | 'boolean'
}

/** Merges two shapes; throws where they disagree (a nullable field matches any type; an empty list any list). */
export function merge(a: Shape, b: Shape, path: string): Shape {
  if (a === null) return b
  if (b === null) return a
  if (typeof a === 'string' || typeof b === 'string') {
    if (a !== b) throw new Error(`${path}: ${JSON.stringify(a)} vs ${JSON.stringify(b)}`)
    return a
  }
  const la = 'list' in a && Object.keys(a).length === 1, lb = 'list' in b && Object.keys(b).length === 1
  if (la !== lb) throw new Error(`${path}: list vs object`)
  if (la) return { list: merge((a as { list: Shape }).list, (b as { list: Shape }).list, `${path}[]`) }
  const ka = Object.keys(a).sort(), kb = Object.keys(b).sort()
  if (ka.join() !== kb.join()) throw new Error(`${path}: fields ${ka.join(',')} vs ${kb.join(',')}`)
  return Object.fromEntries(ka.map((k) => [k, merge((a as Record<string, Shape>)[k]!, (b as Record<string, Shape>)[k]!, `${path}.${k}`)]))
}

/** The root fields of a response that returned at least one row. */
export function nonEmptyRoots(data: Row): string[] {
  return Object.entries(data).filter(([, v]) => (Array.isArray(v) ? v.length > 0 : v !== null)).map(([k]) => k)
}
