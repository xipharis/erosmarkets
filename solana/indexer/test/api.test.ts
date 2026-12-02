// CP11 "query compatibility", part 1: the Solana indexer serves Envio's API surface for the unchanged schema (plus
// additions only), and every query the frontend and services send validates and executes against it. Part 2 (the
// same queries against the EVM fixture and a Solana projection, compared by shape) is in workflows.test.ts.
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { test } from 'node:test'
import { findBreakingChanges, parse, validate, type OperationDefinitionNode, type TypeNode } from 'graphql'
import { apiSchema, loadEntities, BASE_SDL_PATH, ROOT } from '../src/schema.ts'
import { openStore } from '../src/store.ts'
import { createApi } from '../src/api.ts'
import { hasuraSchema } from './support/envio-surface.ts'
import { allQueries, extractFromSources } from './support/queries.ts'

const base = readFileSync(BASE_SDL_PATH, 'utf8')
const envio = hasuraSchema(base)
const entities = loadEntities()
const ours = apiSchema(entities)
const roots = new Set([...entities.flatMap((e) => [e.name, `${e.name}_by_pk`]), '_meta'])

test('the Envio surface copy is verbatim from oracle/indexer/test/queries.test.ts', () => {
  const source = readFileSync(ROOT + 'oracle/indexer/test/queries.test.ts', 'utf8')
  const copy = readFileSync(new URL('./support/envio-surface.ts', import.meta.url), 'utf8')
  const verbatim = /\/\/ BEGIN VERBATIM\n([\s\S]*?)\/\/ END VERBATIM/.exec(copy)![1]!.replace('export function hasuraSchema', 'function hasuraSchema')
  assert.ok(source.includes(verbatim.trimEnd()), 'envio-surface.ts drifted from the EVM query test')
})

test('our API adds to Envio’s surface for the unchanged schema and breaks nothing', () => {
  assert.deepEqual(findBreakingChanges(envio, ours).map((c) => c.description), [])
  // The additions are really there (so the comparison above is not vacuous).
  assert.ok(ours.getType('TradingEvent')?.toString() && 'finalized' in (ours.getType('TradingEvent') as any).getFields())
  assert.ok(!('finalized' in (envio.getType('TradingEvent') as any).getFields()))
})

test('the schema loader refuses additions that are not purely additive', () => {
  assert.throws(() => loadEntities(base, 'type NewThing {\n  id: ID!\n}'), /only `extend type`/)
  assert.throws(() => loadEntities(base, 'extend type Market {\n  state: Int!\n}'), /already exists/)
  assert.throws(() => loadEntities(base, 'extend type Market {\n  extra: Int!\n}'), /nullable/)
})

const queries = allQueries(roots)

test('query extraction finds the SDK’s and the frontend’s queries, interpolations resolved', () => {
  const fromSource = extractFromSources(roots)
  const sources = new Set(fromSource.map((q) => q.source))
  for (const s of ['frontend/src/lib/history.ts', 'frontend/src/lib/market-discovery.ts']) assert.ok(sources.has(s), `no query extracted from ${s}`)
  assert.ok(queries.some((q) => q.name === 'oracle-sdk:MARKET_DETAIL'))
  assert.ok(fromSource.every((q) => !q.text.includes('${')), 'every interpolation is resolved')
  assert.ok(queries.length >= 15, `expected at least 15 distinct queries, found ${queries.length}`)
})

for (const q of queries) {
  test(`${q.name}: valid against Envio’s surface and ours`, () => {
    assert.deepEqual(validate(envio, q.document).map((e) => e.message), [], 'Envio surface')
    assert.deepEqual(validate(ours, q.document).map((e) => e.message), [], 'Solana indexer surface')
  })
}

/** A value for each declared variable, by its GraphQL type. */
export function sampleVariables(op: OperationDefinitionNode): Record<string, unknown> {
  const value = (t: TypeNode): unknown => {
    if (t.kind === 'NonNullType') return value(t.type)
    if (t.kind === 'ListType') return [value(t.type)]
    return ({ Int: 1_000_000, String: 'x', numeric: '1', Boolean: true } as Record<string, unknown>)[t.name.value] ?? null
  }
  return Object.fromEntries((op.variableDefinitions ?? []).map((v) => [v.variable.name.value, value(v.type)]))
}

test('every consumer query executes against the Solana indexer without errors', async () => {
  const store = await openStore({ kind: 'sqlite', path: ':memory:' }, entities)
  const api = createApi(store, entities)
  for (const q of queries) {
    const op = q.document.definitions.find((d): d is OperationDefinitionNode => d.kind === 'OperationDefinition')!
    const result = await api.execute(q.text, sampleVariables(op))
    assert.equal(result.errors?.length ?? 0, 0, `${q.name}: ${result.errors?.map((e) => e.message).join('; ')}`)
    assert.ok(result.data, `${q.name}: no data`)
  }
  await store.close()
})

test('a malformed query is refused, as Hasura refuses it', async () => {
  const store = await openStore({ kind: 'sqlite', path: ':memory:' }, entities)
  const api = createApi(store, entities)
  for (const bad of ['{ Market { nope } }', '{ Market(where: { live: { _eq: "x" } }) { id } }', '{ Market(order_by: [{ deadline: up }]) { id } }']) {
    assert.ok((await api.execute(bad, {})).errors?.length, bad)
  }
  await store.close()
})

void parse
