import { getBytesDecoder, getI256Decoder, getU256Decoder } from '@solana/kit'
import * as engine from '@eros/solana-clients/engine'
import { decodeBookOrders, getBookMaxFillsDecoder, getTraderAccountEpochDecoder } from '@eros/solana-clients/layouts'
import { SolanaTransactionError } from '@eros/solana-clients/errors'
import { bytesHex, type TxRecord } from '@eros/solana-tx'
// @ts-expect-error The existing, independently tested JavaScript policies remain unchanged.
import { makerPolicy, makerMaintenance, makerQuoteReference, makerBootstrapHold, makerCaptureDelay, makerOrderIsCurrent, retryableMakerAdmission } from '../../../../scripts/e2e/maker-maintenance-policy.mjs'
// @ts-expect-error Existing policy module.
import { makerReadinessDelay } from '../../../../scripts/e2e/maker-readiness-policy.mjs'
// @ts-expect-error Existing policy module.
import { MakerPairedMaintenance } from '../../../../scripts/e2e/maker-paired-maintenance.mjs'
// @ts-expect-error Existing policy module.
import { makerReceiptOutcome } from '../../../../scripts/e2e/maker-receipt.mjs'
// @ts-expect-error Existing policy module.
import { staleMakerOrder, verifiedMakerQuote, cleanupReceiptOutcome, MAKER_CLEANUP_MAX_BATCH, MAKER_CLEANUP_MAX_BATCHES_PER_EPOCH } from '../../../../scripts/e2e/maker-cleanup.mjs'
// @ts-expect-error Existing policy module.
import { repairReceiptOutcome } from '../../../../scripts/e2e/maker-epoch-repair.mjs'
import { SolanaMarketChain } from './solana-chain'
import { SolanaOpsStore, type MarketOpsState } from './solana-store'

export { MakerPairedMaintenance }
const uint = (bytes: Parameters<ReturnType<typeof getU256Decoder>['decode']>[0]) => getU256Decoder().decode(bytes)
/** Maintains only orders proven by this role's finalized journal receipts. */
export class SolanaMaker {
  private wait?: { requestedAt: number; initialPerpAt: bigint }
  private readonly verified = new Set<string>()
  constructor(readonly market: SolanaMarketChain, readonly store: SolanaOpsStore, readonly side: 'buy' | 'sell',
    readonly policy = makerPolicy(), readonly paired = new MakerPairedMaintenance(),
    readonly latestPerpPromotion: () => Promise<bigint> = async () => 0n) {}

  private async finish(record: TxRecord, pending: NonNullable<MarketOpsState['pending']>) {
    const m = pending.maker
    if (!m || !record.receipt || !this.store.state.maker) throw new Error('MISSING_MAKER_JOURNAL_METADATA')
    const state = this.store.state.maker
    const events = record.receipt.events.filter(event => event.programAddress === engine.EROS_ENGINE_PROGRAM_ADDRESS
      && event.data.market === this.market.market).map(event => ({ eventName: event.name, args: event.data }))
    const at = Date.now()
    const live = await this.orders()
    const input = { pending: { ...m, hash: record.signature, functionName: 'batch' }, events,
      trader: m.trader, owner: this.market.options.signer.address, at,
      orders: m.cancelIds.map(id => { const row = live.find(order => order.orderId === id); return row
        ? { ...row, flags: 4 | Number(row.isBuy) } : { size: 0n, flags: 0 } }) }
    if (pending.action === 'cleanup') {
      cleanupReceiptOutcome(input)
      state.cleanupBatches++
    } else {
      const result = pending.action === 'epochRepair' ? repairReceiptOutcome(input).quote : makerReceiptOutcome(input)
      if (pending.action === 'epochRepair') state.cleanupBatches++
      state.actions++
      if (result.kind === 'completed') state.quotes.push({ orderId: result.record.orderId, tick: m.tick,
        size: result.record.size, epoch: m.epoch, trader: m.trader, signature: record.signature, operationId: record.id })
      this.paired.finalized({ hash: record.signature, side: this.side, accepted: result.kind === 'completed', receiptAt: at, now: at })
    }
    state.quotes = state.quotes.filter(quote => !m.cancelIds.includes(quote.orderId))
    state.lastActionAt = at
  }

  private async book() {
    const s = await this.market.snapshot()
    const bytes = (await this.market.chain.reads({ address: s.data.book, expectedOwner: engine.EROS_ENGINE_PROGRAM_ADDRESS,
      decoder: getBytesDecoder() })).data
    const header = engine.getBookAccountDecoder().decode(bytes)
    if (header.market !== this.market.market || !Buffer.from(header.discriminator).equals(Buffer.from(engine.BOOK_ACCOUNT_DISCRIMINATOR)))
      throw new Error('MAKER_BOOK_BINDING_MISMATCH')
    return { orders: decodeBookOrders(bytes), maxFills: getBookMaxFillsDecoder().decode(bytes) }
  }

  async orders() { return (await this.book()).orders }

  async tick() {
    const c = this.market, pending = await this.store.reconcile(c.options.tx, (r, p) => this.finish(r, p))
    if (pending) return { action: 'reconcile', record: pending }
    const s = await c.snapshot(), trader = await c.trader(c.options.signer.address), now = await c.now()
    if (s.service.halted || now >= s.listing.scheduledT) { this.paired.clear(); return { action: 'halted' } }
    const [riskRaw, warmupRaw, preview, accountEpoch, depth, book] = await Promise.all([
      c.view(engine.getViewMarketRiskInstruction(s.core), engine.getViewMarketRiskReturnDecoder()),
      c.view(engine.getViewWarmupIndexInstruction(s.core), engine.getViewWarmupIndexReturnDecoder()),
      c.view(engine.getViewPreviewAccountInstruction({ ...s.core, trader: trader.id }), engine.getViewPreviewAccountReturnDecoder()),
      c.chain.reads({ address: s.data.traders, expectedOwner: engine.EROS_ENGINE_PROGRAM_ADDRESS, decoder: getTraderAccountEpochDecoder(trader.id) }).then(r => r.data),
      c.view(engine.getViewBookDepthInstruction({ ...s.core, book: s.data.book }), engine.getViewBookDepthReturnDecoder()), this.book(),
    ])
    const orders = book.orders
    const risk = { ...riskRaw, indexWad: uint(riskRaw.indexWad) }, warmup = { ...warmupRaw, pointWad: uint(warmupRaw.pointWad) }
    const delay = makerReadinessDelay(risk, warmup)
    const sourceReady = !!s.service.sourceConfigured && s.service.sourceLastObservedAt <= now && now - s.service.sourceLastObservedAt <= 18n
    const epoch = s.service.marketOrderEpoch.toString(), at = Date.now()
    const state = this.store.state.maker ??= { epoch, actions: 0, cleanupBatches: 0, lastActionAt: 0, quotes: [] }
    if (state.epoch !== epoch) { state.epoch = epoch; state.actions = 0; state.cleanupBatches = 0; this.wait = undefined; this.paired.clear() }
    // Old state stored only signatures. Migrate it once; new proofs use indexed ids.
    if (state.quotes.some(quote => !quote.operationId)) {
      const proofs = new Map(c.options.tx.journal.list({ outcome: 'succeeded' }).map(record => [record.signature, record.id]))
      for (const quote of state.quotes) if (!quote.operationId) {
        quote.operationId = proofs.get(quote.signature)
        if (!quote.operationId) throw new Error('MAKER_QUOTE_RECEIPT_UNAVAILABLE')
      }
      this.store.save()
    }
    for (const quote of state.quotes) {
      if (this.verified.has(quote.signature)) continue
      const proof = c.options.tx.journal.get(quote.operationId!)
      if (proof?.signature !== quote.signature || proof.status !== 'finalized' || proof.outcome !== 'succeeded' || !proof.receipt)
        throw new Error('MAKER_QUOTE_RECEIPT_UNAVAILABLE')
      const events = proof.receipt.events.filter(event => event.programAddress === engine.EROS_ENGINE_PROGRAM_ADDRESS
        && event.data.market === c.market).map(event => ({ eventName: event.name, args: event.data }))
      verifiedMakerQuote({ ...quote, side: this.side }, events, trader.id, c.options.signer.address, state.lastActionAt)
      this.verified.add(quote.signature)
    }
    // The shared policy compares expiryBlock with the number 0 (no expiry); a bigint 0n never equals it, which made every
    // resting quote look expired.
    const asPolicyOrder = (order: typeof orders[number]) => ({ ...order, flags: 4 | Number(order.isBuy), expiryBlock: Number(order.expirySlot) })
    const stale = state.quotes.filter(quote => {
      const order = orders.find(row => row.orderId === quote.orderId)
      return order && staleMakerOrder(asPolicyOrder(order), { ...quote, side: this.side }, { trader: trader.id, side: this.side,
        epoch: s.service.marketOrderEpoch, accountEpoch, blockNumber: s.slot })
    }).map(quote => quote.orderId)
    const submit = async (action: string, cancelIds: number[], tick: number, size: bigint, paired = false, context = '', eligible = false) => {
      const ix = engine.getBatchInstruction({ ...s.write, book: s.data.book, owner: c.options.signer, traderIndex: trader.traderIndex,
        cancels: cancelIds, places: size ? [{ kind: 2, isBuy: this.side === 'buy', reduceOnly: false, tick, size, maxFills: Math.min(8, book.maxFills), expirySlot: 0n }] : [] })
      try {
        const result = await c.simulate(ix)
        if (size && (result.length !== 4 || result.readUInt32LE(0) === 0)) return { action: 'admission-race' }
      }
      catch (error) {
        if (error instanceof SolanaTransactionError && retryableMakerAdmission({ data: { errorName: error.identity?.name } })) return { action: 'admission-race' }
        throw error
      }
      const fresh = await c.snapshot(), freshNow = await c.now()
      if (fresh.version !== s.version || action !== 'cleanup' && freshNow - fresh.service.sourceLastObservedAt > 22n) return { action: 'stale' }
      if (paired && !this.paired.consume({ side: this.side, context, sequence: s.service.sourceLastSequence,
        observedAt: s.service.sourceLastObservedAt, now: Date.now() })) return { action: 'pair-expired' }
      const id = `${bytesHex(c.id)}:maker:${this.side}:${action}:${epoch}:${accountEpoch}:${s.version}:${state.actions}:${state.cleanupBatches}`
      let record: TxRecord | undefined
      try {
        record = await this.store.submit(c.options.tx, id, action, [ix], { side: this.side, epoch, trader: trader.id, tick,
          size: size.toString(), cancelIds })
      } catch (error) {
        if (!this.store.state.pending && error instanceof SolanaTransactionError
          && retryableMakerAdmission({ data: { errorName: error.identity?.name } })) return { action: 'admission-race' }
        throw error
      }
      if (!record) return { action: 'failed-operation' }
      if (action !== 'cleanup') {
        this.paired.signed({ hash: record.signature, side: this.side, context, sequence: s.service.sourceLastSequence,
          observedAt: s.service.sourceLastObservedAt, eligible, paired, now: Date.now() })
        this.wait = undefined
      }
      return { action, record }
    }
    const repair = stale.length === 1 && sourceReady && !delay ? stale[0] : undefined
    if (stale.length && risk.accountingState === 0) {
      if (state.cleanupBatches >= MAKER_CLEANUP_MAX_BATCHES_PER_EPOCH) return { action: 'cleanup-budget' }
      if (repair === undefined) return submit('cleanup', stale.slice(0, MAKER_CLEANUP_MAX_BATCH), 0, 0n)
    }
    if (delay) return { action: 'not-ready', delay }
    if (!sourceReady) return { action: 'source-stale' }
    state.quotes = state.quotes.filter(quote => orders.some(order => order.orderId === quote.orderId))
    this.store.save()
    const live = orders.filter(order => state.quotes.some(quote => quote.orderId === order.orderId)
      && makerOrderIsCurrent(asPolicyOrder(order), trader.id, this.side, s.service.marketOrderEpoch, accountEpoch, s.slot))
    const reference = makerQuoteReference(risk, warmup)
    if (!reference) return { action: 'index-unavailable' }
    const referenceTick = Number(reference.wad / 1_000_000_000_000_000n), tick = referenceTick + (this.side === 'buy' ? -10 : 10)
    if (tick < 1 || tick > 999) return repair !== undefined ? submit('cleanup', [repair], 0, 0n) : { action: 'quote-outside-ticks' }
    const decision = makerMaintenance({ side: this.side, positionLots: getI256Decoder().decode(preview.positionLots),
      reservedLots: preview.orders.bidLots + preview.orders.askLots,
      liveLots: live.reduce((sum, order) => sum + order.size, 0n), tick, liveTick: live[0]?.tick ?? 0,
      depthLots: uint(this.side === 'buy' ? depth.bidDepthLots : depth.askDepthLots), requiredDepthLots: s.listing.depthNLots,
      actions: state.actions, lastActionAt: state.lastActionAt, now: at, policy: this.policy })
    if (decision.action !== 'quote') {
      this.wait = undefined
      return repair !== undefined ? submit('cleanup', [repair], 0, 0n) : { action: decision.reason ?? decision.action }
    }
    if (makerBootstrapHold({ pricingMode: risk.pricingMode, decision, liveTick: live[0]?.tick ?? 0, referenceTick,
      bandTicks: Number(s.listing.bootstrapBandWad / 1_000_000_000_000_000n), marginTicks: this.policy.repriceTicks })) {
      this.wait = undefined
      return { action: 'bootstrap-hold' }
    }
    // Preserve base58 case in the pair identity; EVM's lowercasing helper is not an address codec.
    const context = JSON.stringify([c.market, epoch, risk.riskVersion.toString(), bytesHex(risk.profileHash), risk.pricingMode,
      risk.stage, bytesHex(s.listing.indexSourceId), s.listing.indexSigner, bytesHex(s.listing.indexRulesHash)])
    const pair = { side: this.side, context, sequence: s.service.sourceLastSequence, observedAt: s.service.sourceLastObservedAt, now: at }
    const paired = decision.reason === 'reprice' && this.paired.canUse(pair)
    if (!decision.repair && !paired) {
      const latestPerpAt = await this.latestPerpPromotion()
      if (!this.wait) this.wait = { requestedAt: at, initialPerpAt: latestPerpAt }
      const wait = makerCaptureDelay({ repair: false, ...this.wait, latestPerpAt,
        now: at, maxWaitMs: this.policy.captureWaitMs })
      if (wait) return { action: 'capture-wait', delay: wait }
    }
    if (!live.length && !reference.warmup) {
      const admission = await c.view(engine.getViewPreviewOrderInstruction({ ...s.core, trader: trader.id, side: this.side === 'buy' ? 0 : 1,
        limitTick: tick, lots: decision.size, reduceOnly: false }), engine.getViewPreviewOrderReturnDecoder())
      if (admission.rejection || admission.acceptedCapLots < decision.size)
        return repair !== undefined ? submit('cleanup', [repair], 0, 0n) : { action: 'admission-refused' }
    }
    const result = await submit(repair === undefined ? 'quote' : 'epochRepair', repair === undefined ? live.map(order => order.orderId) : [repair],
      tick, decision.size, paired, context, decision.reason === 'reprice' && !decision.repair)
    return result.action === 'admission-race' && repair !== undefined ? submit('cleanup', [repair], 0, 0n) : result
  }
}
