import assert from 'node:assert/strict'
import { mkdirSync } from 'node:fs'
import { join } from 'node:path'
import { address, createKeyPairSignerFromBytes, createSolanaRpc, getU256Encoder, type Instruction } from '@solana/kit'
import { createSolanaChain, solanaServiceError } from '@eros/chain/solana'
import { getOracleGroupDecoder } from '@eros/chain/solana-state'
import { SolanaTxJournal, SolanaTxService, type TxRecord } from '@eros/solana-tx'
import * as engine from '@eros/solana-clients/engine'
import { ed25519Instruction, signObservation } from '@eros-oracle/oracle-sdk/solana'
import { startFaultProxy } from '../../../../packages/solana-tx/test/fault-proxy'
import { SolanaMarketChain } from '../src/solana-chain'
import { SolanaOpsStore } from '../src/solana-store'
import { SolanaMaker, MakerPairedMaintenance } from '../src/solana-maker'
import { SolanaKeeper } from '../../keeper/src/solana'

let input = ''
for await (const chunk of process.stdin) input += chunk.toString()
const f = JSON.parse(input) as { rpcUrl: string; genesisHash: string; artifact: string; phase: 'maker' | 'maker-rollover' | 'keeper' | 'claims';
  payer: number[]; buy: number[]; sell: number[]; taker: number[]; indexSigner: number[];
  clusterTag: number[]; sourceId: number[]; sourceRulesHash: number[]; groupVector: number[]; market: { id: number[]; market: string } }
const group = (await getOracleGroupDecoder()).decode(Uint8Array.from(f.groupVector))
assert.deepEqual([...group.groupId], Array(32).fill(31)); assert.equal(group.exclusive, true)
assert.deepEqual([...group.yesLockHolder], Array(32).fill(47)); assert.deepEqual([...group.finalYes], Array(32).fill(59)); assert.equal(group.bump, 251)
const directory = join(f.artifact, 'cp10-market-ops')
mkdirSync(directory, { recursive: true, mode: 0o700 })
const proxy = await startFaultProxy(f.rpcUrl)
let rpcFaults = 0, sends = 0, finalizedTransactions = 0
proxy.setFault(call => call.method === 'getGenesisHash' ? 'before' : undefined)
await assert.rejects(createSolanaRpc(proxy.url).getGenesisHash().send(), error => solanaServiceError(error) === 'HTTP_503')
rpcFaults++
proxy.setFault(call => {
  if (call.method === 'sendTransaction' && ++sends % 3 === 1) { rpcFaults++; return 'after' }
  if (call.method === 'getSignatureStatuses' && call.index % 17 === 0) { rpcFaults++; return 'before' }
})
const budget = { computeUnitMarginBps: 1_000n, maxPriorityFeeMicroLamports: 0n, maxFeeLamports: 100_000n,
  totalFeeLamports: 100_000_000n, maxTransactions: 1_000n, minBalanceLamports: 1n }
const opened: { store: SolanaOpsStore; journal: SolanaTxJournal }[] = []
const delay = (ms: number) => new Promise<void>(done => setTimeout(done, ms))
const role = async (name: string, key: number[]) => {
  const signer = await createKeyPairSignerFromBytes(Uint8Array.from(key)), rpc = createSolanaRpc(proxy.url)
  const chain = createSolanaChain({ rpcUrl: proxy.url, signer, commitment: 'finalized' })
  const journal = new SolanaTxJournal({ path: join(directory, name + '.sqlite'), identity: { genesisHash: f.genesisHash, role: name, payer: signer.address }, budget })
  const tx = new SolanaTxService({ chain, rpc, signer, journal })
  const store = new SolanaOpsStore(join(directory, name + '.json'), `${f.genesisHash}:${name}:${signer.address}`)
  opened.push({ store, journal })
  return { market: await SolanaMarketChain.connect({ rpcUrl: proxy.url, genesisHash: f.genesisHash, marketId: Uint8Array.from(f.market.id), signer, tx }), store }
}
const waitRecord = async (market: SolanaMarketChain, record: TxRecord) => {
  for (let n = 0; record.status !== 'finalized' && n < 300; n++) {
    await delay(100)
    try { record = await market.options.tx.resume(record.id) } catch (error) {
      if (!(error instanceof Error) || !/503|HTTP/i.test(error.message)) throw error
    }
  }
  assert.equal(record.status, 'finalized'); assert.equal(record.outcome, 'succeeded'); assert.ok(record.receipt)
  finalizedTransactions++
  return record
}
try {
  const fixtureRpc = createSolanaRpc(f.rpcUrl)
  const setupSlot = await fixtureRpc.getSlot({ commitment: 'confirmed' }).send()
  for (let n = 0; await fixtureRpc.getSlot({ commitment: 'finalized' }).send() < setupSlot; n++) {
    assert.ok(n < 300, 'fixture setup reaches real finality before the services start')
    await delay(100)
  }
  assert.ok((await fixtureRpc.getAccountInfo(address(f.market.market), { encoding: 'base64', commitment: 'finalized' }).send()).value)
  const k = await role('keeper', f.payer), keeper = new SolanaKeeper(k.market, k.store)
  const send = async (market: SolanaMarketChain, id: string, instructions: Instruction[]) =>
    waitRecord(market, await market.options.tx.submit({ id, instructions }))
  if (f.phase === 'maker' || f.phase === 'maker-rollover') {
    const source = await createKeyPairSignerFromBytes(Uint8Array.from(f.indexSigner))
    const initial = await k.market.snapshot()
    if (f.phase === 'maker-rollover')
      assert.ok(await k.market.now() >= initial.service.epochEnd, 'maker restart has real rollover work due')
    let sequence = initial.service.sourceLastSequence
    let sourcePrice = 500_000_000_000_000_000n
    const publish = async (history = false) => {
      const now = await k.market.now(), s = await k.market.snapshot()
      const obs = { marketId: Uint8Array.from(f.market.id), sourceId: Uint8Array.from(f.sourceId), sequence: ++sequence,
        observedAt: history ? now - 65n : now, publishedAt: now, priceWad: getU256Encoder().encode(sourcePrice),
        impactBidWad: getU256Encoder().encode(sourcePrice - 10_000_000_000_000_000n),
        impactAskWad: getU256Encoder().encode(sourcePrice + 10_000_000_000_000_000n),
        bidDepthLots: getU256Encoder().encode(500n), askDepthLots: getU256Encoder().encode(500n), sourceRulesHash: Uint8Array.from(f.sourceRulesHash) }
      await send(k.market, 'fixture-observation:' + sequence, [ed25519Instruction([await signObservation(source,
        { programAddress: engine.EROS_ENGINE_PROGRAM_ADDRESS, clusterTag: Uint8Array.from(f.clusterTag) }, obs)]),
      engine.getSubmitObservationInstruction({ ...s.write, obs })])
    }
    await publish(true)
    await publish()
    const b = await role('maker-buy', f.buy), a = await role('maker-sell', f.sell), t = await role('taker', f.taker)
    const pair = new MakerPairedMaintenance()
    const policy = { targetLots: 1_000n, maximumPositionLots: 4_000n, maxActionsPerEpoch: 12, cooldownMs: 5_000, repriceTicks: 5, captureWaitMs: 1_000 }
    const buy = new SolanaMaker(b.market, b.store, 'buy', policy, pair), sell = new SolanaMaker(a.market, a.store, 'sell', policy, pair)
    const quote = async (maker: SolanaMaker, excluded: number[] = []) => {
      let lastAction = 'not-run'
      for (let n = 0; n < 30; n++) {
        const result = await maker.tick()
        lastAction = result.action
        if (result.record) { await waitRecord(maker.market, result.record); await maker.tick() }
        if (maker.store.state.maker?.quotes.some(quote => !excluded.includes(quote.orderId))) return
        if (result.action === 'source-stale') await publish()
        // Production schedules the keeper alongside makers. Waiting alone cannot
        // clear an expired epoch; drive the same service here before retrying.
        if (result.action === 'not-ready') {
          const upkeep = await keeper.tick()
          if ('record' in upkeep && upkeep.record) {
            await waitRecord(k.market, upkeep.record)
            await keeper.operations.reconcile()
          }
        }
        await delay(100)
      }
      const snapshot = await maker.market.snapshot()
      const risk = await maker.market.view(engine.getViewMarketRiskInstruction(snapshot.core), engine.getViewMarketRiskReturnDecoder())
      throw new Error(`Maker ${maker.side} failed to place its policy quote: ${lastAction}; ` + JSON.stringify({
        accountingState: risk.accountingState, pendingWork: risk.pendingWork, indexAvailable: risk.indexAvailable,
        now: String(await maker.market.now()), epochEnd: String(snapshot.service.epochEnd),
        sourceObservedAt: String(snapshot.service.sourceLastObservedAt),
      }))
    }
    const previousBuy = b.store.state.maker?.quotes.map(quote => quote.orderId) ?? []
    const previousSell = a.store.state.maker?.quotes.map(quote => quote.orderId) ?? []
    await quote(buy, previousBuy); await quote(sell, previousSell)
    assert.equal(b.store.state.maker!.quotes[0].tick, 490)
    assert.equal(a.store.state.maker!.quotes[0].tick, 510)
    // A current quote (no expiry slot) rests: the next maintenance pass must not cancel it as stale (CP13 run 25, where
    // every quote was cancelled at once and the perp window never filled).
    for (const maker of [buy, sell]) {
      const resting = maker.store.state.maker!.quotes[0].orderId, next = await maker.tick()
      assert.notEqual(next.action, 'cleanup', `${maker.side} maker cancelled its current quote`)
      if (next.record) await waitRecord(maker.market, next.record)
      assert.ok((await maker.orders()).some(order => order.orderId === resting), `${maker.side} quote still rests`)
    }
    if (f.phase === 'maker') {
      const old = [b.store.state.maker!.quotes[0].orderId, a.store.state.maker!.quotes[0].orderId]
      // Same approved cancel-all instruction as the EVM maker epoch-repair journey.
      for (const maker of [buy, sell]) {
        const s = await maker.market.snapshot(), trader = await maker.market.trader(maker.market.options.signer.address)
        await send(maker.market, 'fixture-cancel-all', [engine.getCancelAllInstruction({ ...s.write, book: s.data.book,
          owner: maker.market.options.signer, traderIndex: trader.traderIndex })])
        while (maker.store.state.maker!.quotes.some(quote => old.includes(quote.orderId))) {
          const result = await maker.tick()
          if (result.record) { await waitRecord(maker.market, result.record); await maker.tick() }
          else if (result.action === 'source-stale') await publish()
          else throw new Error('Epoch cleanup did not progress: ' + result.action)
        }
      }
      // A genuine INDEX move has to age through the unchanged 60-second window.
      const movedAt = await k.market.now()
      sourcePrice = 540_000_000_000_000_000n
      do { await publish(); await delay(1_000) } while (await k.market.now() < movedAt + 61n)
      for (const maker of [buy, sell]) {
        const previous = maker.store.state.maker!.quotes.map(quote => quote.orderId)
        const s = await maker.market.snapshot(), trader = await maker.market.trader(maker.market.options.signer.address)
        await send(maker.market, 'fixture-cancel-all-after-index-move', [engine.getCancelAllInstruction({ ...s.write, book: s.data.book,
          owner: maker.market.options.signer, traderIndex: trader.traderIndex })])
        await quote(maker, previous)
      }
      assert.ok(b.store.state.maker!.quotes[0].tick > 490, 'maker follows the moved INDEX')
      assert.ok(a.store.state.maker!.quotes[0].tick > 510, 'opposite maker follows the moved INDEX')
      const s = await t.market.snapshot(), trader = await t.market.trader(t.market.options.signer.address)
      const sellTick = a.store.state.maker!.quotes[0].tick
      const fill = await send(t.market, 'fixture-fill', [engine.getPlaceOrderInstruction({ ...s.write, book: s.data.book,
        traderIndex: trader.traderIndex, owner: t.market.options.signer, args: { kind: 1, isBuy: true, reduceOnly: false,
          tick: sellTick, size: 750n, maxFills: 8, expirySlot: 0n } })])
      assert.ok(fill.receipt!.events.some(event => event.name === 'Fill'), 'the real taker fills the quote')
      const firstSell = a.store.state.maker!.quotes[0].orderId
      for (let n = 0; n < 20 && a.store.state.maker!.quotes.some(quote => quote.orderId === firstSell); n++) {
        await publish()
        const result = await sell.tick()
        if (result.record) { await waitRecord(sell.market, result.record); await sell.tick() }
        else await delay(500)
      }
      assert.ok(!a.store.state.maker!.quotes.some(quote => quote.orderId === firstSell), 'maker repairs filled depth within policy')
      assert.ok((await buy.orders()).every(order => !old.includes(order.orderId)), 'cancel-all leaves no journal-owned stale generation')
      assert.ok(a.store.state.maker!.actions <= 12 && b.store.state.maker!.actions <= 12)
    } else {
      assert.equal((await k.market.snapshot()).service.epochId, initial.service.epochId + 1n,
        'shipped keeper completes the expired epoch before makers can quote')
      assert.ok((await buy.orders()).every(order => !previousBuy.concat(previousSell).includes(order.orderId)),
        'maker restart clears quotes from the expired market epoch')
    }
    console.log('CP09_RESULT:' + JSON.stringify({ passed: true, trade: { staleMakerOrders: 0, rpcFaults, finalizedTransactions } }))
  } else {
    const actions: string[] = []
    for (let n = 0; n < 60; n++) {
      let result
      try { result = await keeper.tick() } catch (error) {
        if (error instanceof Error && /503|HTTP/i.test(error.message)) continue
        throw error
      }
      actions.push(result.action)
      if ('record' in result && result.record) {
        await waitRecord(k.market, result.record); await keeper.tick()
        continue
      }
      if (result.action === 'claims' || f.phase === 'keeper' && ['idle', 'halted', 'accounting-not-ready'].includes(result.action)) break
      if (f.phase === 'keeper' && actions.length > 12) break
    }
    const s = await k.market.snapshot(), settlement = await k.market.view(engine.getViewSettlementStatusInstruction(s.core), engine.getViewSettlementStatusReturnDecoder())
    if (f.phase === 'claims') {
      assert.equal(settlement.claimsEnabled, true, 'keeper converges through router finality and settlement chunks')
      const order = ['void', 'capture-invalid-price', 'snapshot-chunk', 'payout-chunk', 'finish-preparation']
      const work = actions.filter(action => order.includes(action))
      assert.deepEqual(work, [...work].sort((a, b) => order.indexOf(a) - order.indexOf(b)), 'no settlement stage executes out of order')
    }
    console.log('CP09_RESULT:' + JSON.stringify({ passed: true, trade: { claimsEnabled: settlement.claimsEnabled,
      finalOutcome: settlement.finalOutcome, rpcFaults, finalizedTransactions } }))
  }
} finally {
  for (const { store, journal } of opened) { store.close(); journal.close() }
  await proxy.close()
}
