// Applies one decoded transaction to the entities, in execution order: program events through the ported handlers,
// then the transaction's collateral transfers (CollateralTransfer) and forwarder reports (ReportAttempt).
import type { DecodedTransaction } from '../decode.ts'
import { lc, type Ctx } from './util.ts'
import { trading } from './trading.ts'
import { oracle } from './oracle.ts'
import { venue } from './venue.ts'

export async function applyTransaction(tx: DecodedTransaction, ctx: Ctx): Promise<number> {
  for (const ev of tx.events) {
    await trading(ev, ctx)
    await oracle(ev, ctx)
    await venue(ev, ctx)
  }
  for (const t of tx.transfers) {
    await ctx.w.set('CollateralTransfer', {
      id: t.id, chainId: ctx.env.chainId, token: lc(t.token), tokenBase58: t.token, from: lc(t.from), fromBase58: t.from, to: lc(t.to), toBase58: t.to,
      atoms: t.atoms, block: tx.slot, logIndex: t.logIndex, timestamp: tx.timestamp, txHash: tx.signature,
    })
  }
  // A failed report transaction is never indexed, so every recorded attempt succeeded (SD-43).
  for (const r of tx.reports) {
    await ctx.w.set('ReportAttempt', {
      id: r.id, forwarder: lc(r.forwarder), forwarderBase58: r.forwarder, receiver: lc(r.receiver), receiverBase58: r.receiver,
      workflowExecutionId: r.workflowExecutionId, reportId: r.reportId, result: true, relayer: lc(r.relayer), relayerBase58: r.relayer,
      block: tx.slot, timestamp: tx.timestamp, txHash: tx.signature,
    })
  }
  return tx.events.length + tx.transfers.length + tx.reports.length
}
