import * as engine from '@eros/solana-clients/engine'
import { SolanaTransactionError } from '@eros/solana-clients/errors'
import type { Instruction } from '@solana/kit'
import { bytesHex, pda, type TxRecord } from '@eros/solana-tx'
import { keyBytes, SolanaMarketChain } from './solana-chain'
import { SolanaOpsStore } from './solana-store'
import { nextRollover, ROLLOVER_PAGE_SIZE } from './rollover'

/** Permissionless trading upkeep; the existing router keeper owns resolution. */
export class SolanaMarketOps {
  constructor(readonly market: SolanaMarketChain, readonly store: SolanaOpsStore) {}

  rememberPromotion(record: TxRecord) {
    if (record.outcome !== 'succeeded') return
    for (const event of record.receipt?.events ?? []) {
      if (event.programAddress === engine.EROS_ENGINE_PROGRAM_ADDRESS && event.name === 'PerpObservationRecorded'
        && event.data.market === this.market.market && event.data.valid === true && event.data.basisValid === true
        && typeof event.data.t === 'bigint' && event.data.t > BigInt(this.store.state.lastPerpPromotion ?? '0'))
        this.store.state.lastPerpPromotion = event.data.t.toString()
    }
  }

  reconcile() { return this.store.reconcile(this.market.options.tx, async record => this.rememberPromotion(record)) }

  async tick(command: 'upkeep' | 'sample' = 'upkeep') {
    const c = this.market, pending = await this.reconcile()
    if (pending) return { action: 'reconcile', record: pending }
    const s = await c.snapshot(), now = await c.now()
    if (s.service.halted || now >= s.listing.scheduledT) return { action: 'halted' }
    const submit = async (action: string, ix: Instruction, suffix = '') => {
      await c.simulate(ix)
      if ((await c.snapshot()).version !== s.version) return { action: 'stale' }
      const id = `${bytesHex(c.id)}:${action}:${s.version}:${suffix}`
      return { action, record: await this.store.submit(c.options.tx, id, action, [ix]) }
    }
    const roll = nextRollover({ timestamp: now, scheduledT: s.listing.scheduledT, halted: !!s.service.halted,
      epochId: s.service.epochId, epochEnd: s.service.epochEnd, work: s.service.work,
      cursor: s.service.cursor, count: s.service.sweepCount })
    if (roll) return command !== 'upkeep' ? { action: 'rollover-pending' }
      : submit(roll, engine.getRollPagesInstruction({ ...s.write, expectedEpoch: s.service.epochId,
        expectedWork: s.service.work, expectedCursor: s.service.cursor, maxPages: 1 }))
    const risk = await c.view(engine.getViewMarketRiskInstruction(s.core), engine.getViewMarketRiskReturnDecoder())
    // The engine's own flag (views PENDING_FLOOR_SWEEP): set from the backing floor until the sweep is reconciled, so the
    // keeper both starts the sweep (status not started) and continues it.
    if ((risk.pendingWork & 1) !== 0) return command !== 'upkeep' ? { action: 'floor-pending' }
      : submit('floorSweep', engine.getFloorSweepInstruction({ ...s.write, maxAccounts: ROLLOVER_PAGE_SIZE }))
    if (risk.accountingState !== 0) return { action: 'accounting-not-ready' }
    if (command === 'upkeep') {
      if (risk.pricingMode === 0) {
        try { return await submit('activate', engine.getActivatePricingInstruction(s.write)) }
        catch (error) {
          if (!(error instanceof SolanaTransactionError) || error.identity?.name !== 'PricingActivationUnavailable') throw error
        }
      }
    }
    if (command === 'upkeep' && s.service.participants > 0n) {
      const budget = await c.view(engine.getViewLiquidationSlotBudgetInstruction(s.core), engine.getViewLiquidationSlotBudgetReturnDecoder())
      if (budget.cap > 0n && budget.remaining > 0n) {
        for (let n = 0; n < Math.min(32, Number(s.service.participants)); n++) {
          const trader = Math.min(this.store.state.nextTrader ?? 1, Number(s.service.participants))
          this.store.state.nextTrader = trader === Number(s.service.participants) ? 1 : trader + 1
          this.store.save()
          const ix = engine.getLiquidateInstruction({ ...s.write, book: s.data.book, keeper: c.options.signer,
            keeperLedger: await pda(engine.EROS_ENGINE_PROGRAM_ADDRESS, 'keeper', keyBytes(c.market), keyBytes(c.options.signer.address)),
            trader, maxLots: budget.cap, maxExaminations: 3, partner: 0 })
          const result = await c.simulate(ix)
          if (result.length !== 18) throw new Error('INVALID_LIQUIDATION_RESULT')
          if ((result[0] === 3 && result[1] === 2) || result.readBigUInt64LE(2) > 0n || result.readBigUInt64LE(10) > 0n)
            return submit('liquidate', ix, trader.toString())
        }
      }
    }
    // Nothing due. As on EVM, the keeper sends no standing account touch: every engine action begins a new book revision,
    // so a touch between two depth captures discards the pending perp sample, and the perp and basis windows never fill
    // (CP13: pricing never promoted). Trades, liquidations and sweeps touch the accounts they act on.
    if (command === 'upkeep') return { action: 'idle' }
    // The same finalized slot can never receive a second sample from this role.
    return submit('sample', engine.getSamplePerpInstruction({ ...s.write, book: s.data.book }), s.slot.toString())
  }
}
