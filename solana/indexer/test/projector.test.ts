// CP11 "Fork handling": feed the processor a confirmed but not finalized slot that is later skipped; its rows
// disappear and no orphans are left. Also the processor half of "Restart and replay": re-delivered finalized
// transactions apply once, and a replay from scratch reproduces the same database. Expectations by hand.
import assert from 'node:assert/strict'
import { test } from 'node:test'
import { loadEntities } from '../src/schema.ts'
import { openStore, q, type Store } from '../src/store.ts'
import { Projector } from '../src/projector.ts'
import type { DecodedTransaction } from '../src/decode.ts'
import type { Env, IndexedEvent } from '../src/handlers/util.ts'

const entities = loadEntities()
const env: Env = { chainId: 7565165, programs: { engine: 'E', oracle: 'O', venue: 'V' }, collateralVault: 'Vault', bondMint: 'Mint', collateralMint: 'Mint' }
const MARKET = 'Market1'
const m = new Uint8Array(32).fill(1)

function tx(signature: string, slot: number, txIndex: number, events: Pick<IndexedEvent, 'program' | 'name' | 'data' | 'market'>[]): DecodedTransaction {
  const timestamp = 1_800_000_000n + BigInt(slot)
  return { signature, slot, timestamp, feePayer: 'Payer', transfers: [], reports: [],
    events: events.map((e, k) => ({ ...e, id: `${signature}:0:0:${k}`, slot, logIndex: txIndex * 1000 + k, timestamp, signature, feePayer: 'Payer' })) }
}
const A = tx('A', 10, 0, [
  { program: 'oracle', name: 'ResolutionInitialized', data: { marketId: m } },
  { program: 'engine', name: 'OrderPlaced', data: { id: 1, trader: 1, tick: 400, size: 5n, flags: 5, expirySlot: 0n }, market: MARKET },
])
const B = tx('B', 12, 0, [ // confirmed only; its slot is later skipped
  { program: 'oracle', name: 'StateChanged', data: { marketId: m, from: 0, to: 7 } },
  { program: 'engine', name: 'OrderPlaced', data: { id: 2, trader: 2, tick: 410, size: 6n, flags: 5, expirySlot: 0n }, market: MARKET },
])
const C = tx('C', 13, 1, [
  { program: 'engine', name: 'OrderCancelled', data: { id: 1, size: 5n, reason: 0 }, market: MARKET },
])

/** Every entity table, every row, by id (the `_meta`, `_undo` and `_applied` bookkeeping excluded). */
async function dump(store: Store) {
  const out: Record<string, unknown[]> = {}
  for (const e of entities) out[e.name] = await store.all(`SELECT * FROM ${q(e.name)} ORDER BY "id"`)
  return out
}
async function fresh() {
  const store = await openStore({ kind: 'sqlite', path: ':memory:' }, entities)
  return { store, p: await Projector.open(store, env, 1) }
}

// A confirmed slot that is later skipped leaves no rows and no orphans.
test('fork_skipped_confirmed_slot_leaves_no_rows', async () => {
  const { store, p } = await fresh()
  await p.round({ finalized: [A], tentative: [B, C], finalizedSlot: 11, headSlot: 13, ready: true })
  let events = await store.all('SELECT "id","finalized" FROM "TradingEvent" ORDER BY "id"')
  assert.deepEqual(events.map((r) => [r.id, r.finalized]), [['A:0:0:1', 1], ['B:0:0:1', 0], ['C:0:0:0', 0]])
  let market = await store.all('SELECT "state","finalized" FROM "Market"')
  assert.deepEqual(market.map((r) => [r.state, r.finalized]), [[7, 0]]) // B's tentative StateChanged
  // Slot 12 is skipped: C finalizes, B never does.
  await p.round({ finalized: [A, C], tentative: [], finalizedSlot: 14, headSlot: 14, ready: true })
  events = await store.all('SELECT "id","finalized" FROM "TradingEvent" ORDER BY "id"')
  assert.deepEqual(events.map((r) => [r.id, r.finalized]), [['A:0:0:1', 1], ['C:0:0:0', 1]])
  market = await store.all('SELECT "state","finalized" FROM "Market"')
  assert.deepEqual(market.map((r) => [r.state, r.finalized]), [[0, 1]]) // back to A's state, final
  assert.deepEqual(await store.all('SELECT * FROM "_undo"'), [])
  // No orphans: the database equals one built from the transactions that finalized, A then C.
  const ref = await fresh()
  await ref.p.round({ finalized: [A, C], tentative: [], finalizedSlot: 14, headSlot: 14, ready: true })
  assert.deepEqual(await dump(store), await dump(ref.store))
  // _meta tracks progress: B's slot never counted.
  const [meta] = await store.all('SELECT "progressBlock","sourceBlock","isReady" FROM "_meta"')
  assert.deepEqual([meta!.progressBlock, meta!.sourceBlock, meta!.isReady], [14, 14, 1])
  await store.close(); await ref.store.close()
})

test('re-delivered finalized transactions apply once; a replay from scratch gives the same database', async () => {
  const a = await fresh()
  await a.p.round({ finalized: [A], tentative: [], finalizedSlot: 11, headSlot: 11, ready: false })
  const once = await a.p.round({ finalized: [A, C], tentative: [], finalizedSlot: 13, headSlot: 13, ready: true })
  assert.equal(once.applied, 1) // A was already applied; only C
  const again = await a.p.round({ finalized: [C, A], tentative: [], finalizedSlot: 13, headSlot: 13, ready: true })
  assert.equal(again.applied, 0)
  const b = await fresh()
  await b.p.round({ finalized: [C, A], tentative: [], finalizedSlot: 13, headSlot: 13, ready: true }) // order restored by slot
  assert.deepEqual(await dump(a.store), await dump(b.store))
  await a.store.close(); await b.store.close()
})

test('the processor refuses rounds that contradict the commitment levels', async () => {
  const { store, p } = await fresh()
  await assert.rejects(p.round({ finalized: [C], tentative: [], finalizedSlot: 12, headSlot: 13, ready: true }), /after the finalized slot/)
  await assert.rejects(p.round({ finalized: [], tentative: [A], finalizedSlot: 11, headSlot: 13, ready: true }), /not after the finalized slot/)
  await store.close()
})
