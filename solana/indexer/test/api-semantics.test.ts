// Hasura semantics on known rows. Every expectation below is worked out by hand from the rows written here.
import assert from 'node:assert/strict'
import { after, before, test } from 'node:test'
import { loadEntities } from '../src/schema.ts'
import { openStore } from '../src/store.ts'
import { createApi } from '../src/api.ts'
import { EntityStore, ensureUndo, rollbackTentative } from '../src/entities.ts'

const entities = loadEntities()
/** What an HTTP client receives: the JSON form of the result data. */
const data = (r: { data?: unknown }) => JSON.parse(JSON.stringify(r.data ?? null))

async function fixture() {
  const store = await openStore({ kind: 'sqlite', path: ':memory:' }, entities)
  await ensureUndo(store)
  const api = createApi(store, entities)
  const w = new EntityStore(store, store.entities)
  const ev = (id: string, block: number, logIndex: number, kind: string, extra: Record<string, unknown> = {}) => w.set('TradingEvent', {
    id, chainId: 7, engine: 'e1', source: 'e1', kind, owner: undefined, trader: undefined, maker: undefined, taker: undefined,
    orderId: undefined, block, logIndex, timestamp: 1_800_000_000n + BigInt(block), txHash: `sig${id}`, payload: '{}', ...extra,
  })
  await ev('a', 10, 2, 'Fill', { trader: 3n, maker: 3n })
  await ev('b', 10, 1, 'OrderPlaced', { owner: 'alice', trader: 3n, orderId: (1n << 70n) + 5n })
  await ev('c', 12, 0, 'OrderCancelled', { owner: 'bob', trader: 4n })
  await ev('d', 9, 7, 'ObservationAccepted')
  const market = (id: string, state: number, deadline: bigint) => w.set('Market', {
    id, engine: 'e1', tau: 100n, hasFeed: true, groupId: '', rulesHash: 'r', specHash: 's', gateHash: 'g', listedAt: 1n, listedTx: 't',
    state, stateName: 'x', live: state === 7, deadline, requestCount: 0, attempts: 0, proposedOutcome: 0, proposedPath: 0, rejectedMask: 0,
    panelNotYet: 0, finalOutcome: 0, updatedAt: 1n,
  })
  await market('m1', 7, 50n)
  await market('m2', 10, 20n)
  for (const [id, b] of [['r1', 3], ['r2', 1], ['r3', 2]] as const) {
    await w.set('Resolution', { id, market_id: 'm1', from: 0, to: b, fromName: 'None', toName: 'x', block: b, timestamp: 1n, txHash: 't' })
  }
  await store.run('INSERT INTO "_meta" VALUES (7, 12, 4, 12, 9, 15, NULL, 1, 9, NULL)')
  return { store, api, w }
}

// Read-only cases share rows; the rollback case below owns its mutable store.
let readOnly: Awaited<ReturnType<typeof fixture>>
before(async () => { readOnly = await fixture() })
after(async () => { await readOnly?.store.close() })

test('filters: _or across fields, _in on numerics beyond 64 bits, _lte on the slot', async () => {
  const { api } = readOnly
  const r = await api.execute(`query($t:numeric!){TradingEvent(where:{block:{_lte:11},_or:[{owner:{_eq:"alice"}},{trader:{_eq:$t}}]},order_by:[{block:asc},{logIndex:asc}]){id trader orderId}}`, { t: '3' })
  // Rows with block ≤ 11 and (owner alice or trader 3): b (10,1) then a (10,2). c is block 12, d has neither.
  assert.deepEqual(data(r), { TradingEvent: [{ id: 'b', trader: '3', orderId: (2n ** 70n + 5n).toString() }, { id: 'a', trader: '3', orderId: null }] })
  const big = await api.execute(`{TradingEvent(where:{orderId:{_in:["${(2n ** 70n + 5n).toString()}"]}}){id}}`)
  assert.deepEqual(data(big), { TradingEvent: [{ id: 'b' }] })
  const gt = await api.execute(`{TradingEvent(where:{orderId:{_gt:"18446744073709551615"}}){id}}`) // 2^64 − 1 < 2^70 + 5
  assert.deepEqual(data(gt), { TradingEvent: [{ id: 'b' }] })
})

test('order_by: desc puts nulls first, asc puts them last; ties break by id; offset without limit', async () => {
  const { api } = readOnly
  const desc = await api.execute('{TradingEvent(order_by:[{trader:desc}]){id}}')
  // trader: a 3, b 3, c 4, d null → desc nulls first: d, c, then the 3s by id: a, b.
  assert.deepEqual((data(desc).TradingEvent as { id: string }[]).map((x) => x.id), ['d', 'c', 'a', 'b'])
  const asc = await api.execute('{TradingEvent(order_by:[{trader:asc}]){id}}')
  assert.deepEqual((data(asc).TradingEvent as { id: string }[]).map((x) => x.id), ['a', 'b', 'c', 'd'])
  const off = await api.execute('{TradingEvent(order_by:[{block:asc},{logIndex:asc}],offset:2){id}}')
  // block/logIndex order: d (9,7), b (10,1), a (10,2), c (12,0) → after skipping 2: a, c.
  assert.deepEqual((data(off).TradingEvent as { id: string }[]).map((x) => x.id), ['a', 'c'])
  const lim = await api.execute('{TradingEvent(order_by:[{block:desc},{logIndex:desc}],limit:1,offset:1){id}}')
  assert.deepEqual(data(lim), { TradingEvent: [{ id: 'a' }] })
})

test('relations, _by_pk and _meta', async () => {
  const { api } = readOnly
  const r = await api.execute('{Market_by_pk(id:"m1"){id state live deadline resolutions(order_by:[{block:asc}],limit:2){id block} } nope: Market_by_pk(id:"zz"){id}}')
  assert.deepEqual(data(r), { Market_by_pk: { id: 'm1', state: 7, live: true, deadline: '50', resolutions: [{ id: 'r2', block: 1 }, { id: 'r3', block: 2 }] }, nope: null })
  const live = await api.execute('{Market(where:{live:{_eq:true}},order_by:[{deadline:asc}]){id}}')
  assert.deepEqual(data(live), { Market: [{ id: 'm1' }] })
  const meta = await api.execute('{_meta(where:{chainId:{_eq:7}}){chainId progressBlock sourceBlock isReady firstEventBlock readyAt endBlock}}')
  assert.deepEqual(data(meta), { _meta: [{ chainId: 7, progressBlock: 12, sourceBlock: 15, isReady: true, firstEventBlock: 9, readyAt: null, endBlock: null }] })
  const none = await api.execute('{_meta(where:{chainId:{_eq:8}}){chainId}}')
  assert.deepEqual(data(none), { _meta: [] })
})

test('tentative writes roll back exactly: updated rows restore, inserted rows disappear, finalized marks', async () => {
  const { store, api, w } = await fixture()
  w.tentativeSlot = 20n
  const m1 = await w.get('Market', 'm1')
  await w.set('Market', { ...m1!, state: 10, live: false })
  await w.set('Resolution', { id: 'r9', market_id: 'm1', from: 7, to: 10, fromName: 'Proposed', toName: 'Final', block: 20, timestamp: 2n, txHash: 'u' })
  let r = await api.execute('{Market_by_pk(id:"m1"){state finalized resolutions{id}}}')
  assert.deepEqual(data(r), { Market_by_pk: { state: 10, finalized: false, resolutions: [{ id: 'r1' }, { id: 'r2' }, { id: 'r3' }, { id: 'r9' }] } })
  assert.equal(await rollbackTentative(store, store.entities, 20n), 2)
  r = await api.execute('{Market_by_pk(id:"m1"){state finalized resolutions{id}}}')
  assert.deepEqual(data(r), { Market_by_pk: { state: 7, finalized: true, resolutions: [{ id: 'r1' }, { id: 'r2' }, { id: 'r3' }] } })
  await store.close()
})

test('the HTTP endpoint answers as Hasura does: POST /v1/graphql, data or errors, open CORS', async () => {
  const { serve } = await import('../src/server.ts')
  const { api } = readOnly
  const server = await serve(api, 0)
  const port = (server.address() as { port: number }).port
  const post = (body: unknown) => fetch(`http://127.0.0.1:${port}/v1/graphql`, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(body) })
  const ok = await post({ query: '{Market(order_by:[{id:asc}]){id}}' })
  assert.equal(ok.status, 200)
  assert.equal(ok.headers.get('access-control-allow-origin'), '*')
  assert.deepEqual(await ok.json(), { data: { Market: [{ id: 'm1' }, { id: 'm2' }] } })
  const bad = await (await post({ query: '{Market{nope}}' })).json() as { errors?: unknown[] }
  assert.ok(bad.errors?.length)
  assert.equal((await post('not an object')).status, 400)
  assert.equal((await fetch(`http://127.0.0.1:${port}/healthz`)).status, 200)
  await new Promise((r) => server.close(r))
})

// A document with two named operations: the request's operationName selects one (as Hasura does); without it the
// request is ambiguous and must be an error, not the first operation's answer.
test('the HTTP endpoint selects the named operation and refuses an ambiguous document', async () => {
  const { serve } = await import('../src/server.ts')
  const { api } = readOnly
  const server = await serve(api, 0)
  const port = (server.address() as { port: number }).port
  try {
  const post = async (body: unknown) => (await fetch(`http://127.0.0.1:${port}/v1/graphql`, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(body) })).json() as Promise<{ data?: unknown; errors?: { message: string }[] }>
  const query = 'query First { Market(order_by:[{id:asc}]) { id } } query Second($id:String!) { Market_by_pk(id:$id) { id state } }'
  assert.deepEqual(await post({ query, operationName: 'Second', variables: { id: 'm2' } }), { data: { Market_by_pk: { id: 'm2', state: 10 } } })
  assert.deepEqual(await post({ query, operationName: 'First' }), { data: { Market: [{ id: 'm1' }, { id: 'm2' }] } })
  const ambiguous = await post({ query })
  assert.equal(ambiguous.data, undefined)
  assert.match(ambiguous.errors?.[0]?.message ?? '', /operation name/i)
  assert.match((await post({ query, operationName: 'Third' })).errors?.[0]?.message ?? '', /Third/)
  } finally {
    await new Promise((r) => server.close(r))
  }
})
