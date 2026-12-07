// The ported handlers on hand-built decoded events. Expected rows are worked out by hand from oracle/indexer's
// handler rules (Trading.ts, ResolutionOracle.ts, Venue.ts, BondTreasury.ts) and lib.ts.
import assert from 'node:assert/strict'
import { test } from 'node:test'
import { loadEntities } from '../src/schema.ts'
import { openStore } from '../src/store.ts'
import { EntityStore, ensureUndo } from '../src/entities.ts'
import { applyTransaction } from '../src/handlers/index.ts'
import type { DecodedTransaction } from '../src/decode.ts'
import type { Env, IndexedEvent } from '../src/handlers/util.ts'

const entities = loadEntities()
const env: Env = { chainId: 7565165, programs: { engine: 'EngineProg11111111111111111111111111111111', oracle: 'OracleProg11111111111111111111111111111111', venue: 'VenueProg111111111111111111111111111111111' },
  collateralVault: 'VauLt1111111111111111111111111111111111111', bondMint: 'MintUsdc11111111111111111111111111111111111', collateralMint: 'MintUsdc11111111111111111111111111111111111' }
const MARKET = 'MarketPDA1111111111111111111111111111111111'
const OWNER = 'OwnerAbcDEF1111111111111111111111111111111'
const id32 = (n: number) => new Uint8Array(32).fill(n)
const le = (v: bigint) => { const b = new Uint8Array(32); let x = v < 0n ? (1n << 256n) + v : v; for (let i = 0; i < 32; i++) { b[i] = Number(x & 0xffn); x >>= 8n } return b }

let seq = 0
function tx(slot: number, events: Omit<IndexedEvent, 'id' | 'slot' | 'logIndex' | 'timestamp' | 'signature' | 'feePayer'>[], extra: Partial<DecodedTransaction> = {}): DecodedTransaction {
  const signature = `Sig${++seq}`
  return { signature, slot, timestamp: 1_800_000_000n + BigInt(slot), feePayer: 'FeePayer1111111111111111111111111111111111',
    events: events.map((e, k) => ({ ...e, id: `${signature}:0:0:${k}`, slot, logIndex: k, timestamp: 1_800_000_000n + BigInt(slot), signature, feePayer: 'FeePayer1111111111111111111111111111111111' })),
    transfers: [], reports: [], ...extra }
}

async function world() {
  const store = await openStore({ kind: 'sqlite', path: ':memory:' }, entities)
  await ensureUndo(store)
  return { store, w: new EntityStore(store, store.entities) }
}

test('trading: kinds and payload follow the EVM ABI; order identity carries the trader to its cancel', async () => {
  const { store, w } = await world()
  const ctx = { w, env }
  await applyTransaction(tx(100, [
    { program: 'engine', name: 'AccountRegistered', data: { owner: OWNER, index: 2n }, market: MARKET },
    { program: 'engine', name: 'CashAllocated', data: { owner: OWNER, atoms: le(5_000_000n), cashQ: le(-7n) }, market: MARKET },
    { program: 'engine', name: 'OrderPlaced', data: { id: 16777217, trader: 3, tick: 480, size: 100n, flags: 5, expirySlot: 0n }, market: MARKET },
  ]), ctx)
  await applyTransaction(tx(101, [{ program: 'engine', name: 'OrderCancelled', data: { id: 16777217, size: 100n, reason: 0 }, market: MARKET }]), ctx)
  const events = await w.getWhere('TradingEvent', 'engine', MARKET.toLowerCase())
  // Absent values read back as null (SQL NULL).
  assert.deepEqual(events.map((e) => [e.kind, e.trader, e.orderId, e.owner, e.ownerBase58]), [
    ['AccountRegistered', null, null, OWNER.toLowerCase(), OWNER],
    ['CashAllocated', null, null, OWNER.toLowerCase(), OWNER],
    ['OrderPlaced', 3n, 16777217n, null, null],
    ['OrderCancelled', 3n, 16777217n, null, null], // trader recovered from TradingOrderIdentity, as on EVM
  ])
  const placed = events.find((e) => e.kind === 'OrderPlaced')!
  // EVM ABI keys and order; integers as strings; Solana's expirySlot under the EVM key (SD-01).
  assert.equal(placed.payload, JSON.stringify({ id: '16777217', trader: '3', tick: '480', size: '100', flags: '5', expiryBlock: '0' }))
  const cash = events.find((e) => e.kind === 'CashAllocated')!
  assert.equal(cash.payload, JSON.stringify({ owner: OWNER, atoms: '5000000', cashQ: '-7' })) // int256 two's complement
  const reg = await w.get('TradingRegistration', `${env.chainId}-${MARKET.toLowerCase()}-${OWNER.toLowerCase()}`)
  assert.equal(reg?.trader, 3n) // index + 1
  await store.close()
})

test('vault events: engine is the market ("" without one), source is the collateral vault, VaultFeesReclassified → FeesReclassified', async () => {
  const { store, w } = await world()
  await applyTransaction(tx(5, [
    // As the client decoder delivers it: the batch's market (here the collateral vault) copied into the event.
    { program: 'engine', name: 'Deposit', data: { market: env.collateralVault, owner: OWNER, atoms: le(9n) }, market: env.collateralVault },
    { program: 'engine', name: 'VaultFeesReclassified', data: { market: MARKET, beneficiary: OWNER, protocolQ: le(1n), keeperQ: le(2n) }, market: MARKET },
  ]), { w, env })
  const rows = await w.getWhere('TradingEvent', 'source', env.collateralVault.toLowerCase())
  assert.deepEqual(rows.map((r) => [r.kind, r.engine]), [['Deposit', ''], ['FeesReclassified', MARKET.toLowerCase()]])
  assert.equal(rows[1]!.payload, JSON.stringify({ engine: MARKET, beneficiary: OWNER, protocolQ: '1', keeperQ: '2' }))
  await store.close()
})

test('resolution: listed → asserted → disputed → rejected; state history, live and deadline as lib.ts computes them', async () => {
  const { store, w } = await world()
  const ctx = { w, env }
  const m = id32(1), a = id32(2)
  const mid = '0x' + '01'.repeat(32), aid = '0x' + '02'.repeat(32)
  await applyTransaction(tx(10, [
    { program: 'oracle', name: 'ResolutionInitialized', data: { marketId: m } },
    { program: 'oracle', name: 'MarketListed', data: { marketId: m, engine: MARKET, tau: 5_000n, hasFeed: true, groupId: id32(0), rulesHash: id32(3), specHash: id32(4), gateHash: id32(5), venueConfigHash: id32(6), dryRunHash: id32(7), ambiguityLogHash: id32(8), textHash: id32(9) } },
  ]), ctx)
  await applyTransaction(tx(20, [
    { program: 'oracle', name: 'StateChanged', data: { marketId: m, from: 0, to: 7 } },
    { program: 'oracle', name: 'Asserted', data: { marketId: m, assertionId: a, outcome: 1, path: 4, bond: 2_000_000n, liveness: 300n, expiresAt: 4_000n, asserter: OWNER } },
    { program: 'venue', name: 'AssertionMade', data: { assertionId: a, marketId: m, asserter: OWNER, bond: 2_000_000n, expiresAt: 4_000n, claim: new Uint8Array() } },
  ]), ctx)
  let market = await w.get('Market', mid)
  // Proposed (7) with a live undisputed assertion: deadline = its expiry 4000 (< tau 5000); live; attempts 1.
  assert.deepEqual([market!.state, market!.stateName, market!.live, market!.deadline, market!.attempts, market!.assertion_id, market!.engine], [7, 'Proposed', true, 4_000n, 1, aid, MARKET.toLowerCase()])
  await applyTransaction(tx(21, [
    { program: 'venue', name: 'AssertionDisputed', data: { assertionId: a, disputer: 'Disputer11111111111111111111111111111111111' } },
    { program: 'oracle', name: 'Disputed', data: { marketId: m, assertionId: a } },
    { program: 'oracle', name: 'StateChanged', data: { marketId: m, from: 7, to: 8 } },
  ]), ctx)
  market = await w.get('Market', mid)
  // Disputed (8): the expiry no longer applies, no void deadline yet → deadline = tau.
  assert.deepEqual([market!.state, market!.live, market!.deadline], [8, true, 5_000n])
  const dispute = await w.get('Dispute', aid)
  assert.deepEqual([dispute!.syncedByOracle, dispute!.caller, dispute!.disputer], [true, 'feepayer1111111111111111111111111111111111', 'disputer11111111111111111111111111111111111'])
  await applyTransaction(tx(30, [
    { program: 'oracle', name: 'AssertionRejected', data: { marketId: m, assertionId: a, outcome: 1, rejectedMask: 2, retryOpensAt: 4_500n } },
    { program: 'oracle', name: 'StateChanged', data: { marketId: m, from: 8, to: 5 } },
  ]), ctx)
  market = await w.get('Market', mid)
  // Review (5) after a rejection: deadline = retryOpensAt 4500; the assertion is cleared.
  assert.deepEqual([market!.state, market!.stateName, market!.deadline, market!.assertion_id, market!.rejectedMask], [5, 'Review', 4_500n, null, 2])
  const history = await w.getWhere('Resolution', 'market_id', mid)
  assert.deepEqual(history.map((r) => [r.from, r.to, r.toName]).sort((x, y) => (x[0] as number) - (y[0] as number)), [[0, 7, 'Proposed'], [7, 8, 'Disputed'], [8, 5, 'Review']])
  await store.close()
})

test('treasury: BondBooked how 0/1/2 → BondReturned/BondLost/BondStuck; RewardPaid owed → RewardOwed', async () => {
  const { store, w } = await world()
  const m = id32(1)
  await applyTransaction(tx(40, [
    { program: 'oracle', name: 'BondBooked', data: { marketId: m, attempt: 0, amount: 10n, how: 0 } },
    { program: 'oracle', name: 'BondBooked', data: { marketId: m, attempt: 1, amount: 11n, how: 1 } },
    { program: 'oracle', name: 'BondBooked', data: { marketId: m, attempt: 2, amount: 12n, how: 2 } },
    { program: 'oracle', name: 'RewardPaid', data: { marketId: m, proposer: OWNER, amount: 5n, owed: true } },
  ]), { w, env })
  const rows = await w.getWhere('TreasuryLedger', 'market_id', '0x' + '01'.repeat(32))
  assert.deepEqual(rows.map((r) => [r.kind, r.amount, r.ledger]).sort(), [['BondLost', 11n, 0], ['BondReturned', 10n, 0], ['BondStuck', 12n, 0], ['RewardOwed', 5n, 2]])
  await store.close()
})

test('collateral transfers and forwarder reports are recorded with owners and lowercase twins', async () => {
  const { store, w } = await world()
  await applyTransaction(tx(50, [], {
    transfers: [{ id: 'SigT:0:1:0', logIndex: 3, token: env.collateralMint, from: OWNER, to: env.collateralVault, atoms: 1_000_000n }],
    reports: [{ id: 'SigT:0:0:0', forwarder: 'Fwd1111111111111111111111111111111111111111', receiver: env.programs.oracle, workflowExecutionId: '0x' + 'ab'.repeat(32), reportId: '0x0001', relayer: OWNER }],
  }), { w, env })
  const t = await w.get('CollateralTransfer', 'SigT:0:1:0')
  assert.deepEqual([t!.from, t!.fromBase58, t!.to, t!.atoms, t!.logIndex], [OWNER.toLowerCase(), OWNER, env.collateralVault.toLowerCase(), 1_000_000n, 3])
  const r = await w.get('ReportAttempt', 'SigT:0:0:0')
  assert.deepEqual([r!.result, r!.reportId, r!.receiverBase58], [true, '0x0001', env.programs.oracle])
  await store.close()
})

test('panel results: u8 labels (decoded as bytes) are stored and served as lists, as Envio serves uint8[3]', async () => {
  const { store, w } = await world()
  const m = id32(7)
  await applyTransaction(tx(300, [
    { program: 'oracle', name: 'ResolutionInitialized', data: { marketId: m } },
    { program: 'oracle', name: 'PanelResultAccepted', data: { marketId: m, phase: 2, labels: new Uint8Array([1, 1, 2]), calibratedBps: [9500, 9400, 9300],
      evidenceHash: id32(8), evidenceUri: new TextEncoder().encode('ipfs://e'), routedTo: 7 } },
  ]), { w, env })
  const { createApi } = await import('../src/api.ts')
  const r = await createApi(store, entities).execute('{ PanelResult { labels calibratedBps routedToName evidenceURI } }', {})
  assert.deepEqual(JSON.parse(JSON.stringify(r)), { data: { PanelResult: [{ labels: [1, 1, 2], calibratedBps: [9500, 9400, 9300], routedToName: 'Proposed', evidenceURI: 'ipfs://e' }] } })
  await store.close()
})

test('assertion: the venue AssertionMade (inner CPI, first on chain) survives the oracle Asserted in the same transaction', async () => {
  const { store, w } = await world()
  const m = id32(9), a = id32(10)
  const TREASURY = 'TreasuryPda11111111111111111111111111111111'
  await applyTransaction(tx(400, [
    { program: 'oracle', name: 'ResolutionInitialized', data: { marketId: m } },
    { program: 'venue', name: 'AssertionMade', data: { assertionId: a, marketId: m, asserter: TREASURY, bond: 2_000_000n, expiresAt: 4_000n, claim: new Uint8Array() } },
    { program: 'oracle', name: 'Asserted', data: { marketId: m, assertionId: a, outcome: 1, path: 2, bond: 2_000_000n, liveness: 300n, expiresAt: 4_000n, asserter: TREASURY } },
  ]), { w, env })
  const row = await w.get('Assertion', `0x${'0a'.repeat(32)}`)
  assert.deepEqual([row?.asserterBase58, row?.oov3Asserter, row?.oov3AsserterBase58, row?.currencyBase58], [TREASURY, TREASURY.toLowerCase(), TREASURY, env.bondMint])
  await store.close()
})
