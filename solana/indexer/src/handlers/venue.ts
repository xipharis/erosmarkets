// Port of oracle/indexer/src/handlers/Venue.ts. eros-venue replaces UMA OOv3 + the UmaAdapter + the sandbox DVM
// (SD-11; MAPPING: VenueAsserted → AssertionMade, VenueDisputed and PriceRequested → AssertionDisputed, PricePushed →
// AssertionResolved, VenueResolved → AssertionSettled). Only this deployment's venue exists, so no recipient filter is
// needed. OOv3-only fields (identifier, domainId) have no Solana counterpart and stay unset; SandboxRequest rows are not
// produced: the arbiter's decision is the AssertionResolved/Settled record on the Assertion (SD-43).
import type { EntityRow } from '../entities.ts'
import { big, hex, lc, type Handler, type IndexedEvent } from './util.ts'

const blank = (id: string): EntityRow => ({
  id, market_id: '', attempt: 0, venue: '', outcome: 0, path: 0, bond: 0n, liveness: 0n, expiresAt: 0n, asserter: '', assertedAt: 0n,
  assertedTx: '', assertedBlock: 0, assertedLogIndex: 0, oov3Asserter: undefined, currency: undefined, identifier: undefined, domainId: undefined,
  disputed: false, disputer: undefined, disputedAt: undefined, settled: false, truthful: undefined, bondRecipient: undefined, settledAt: undefined,
  rejected: false, rejectedMask: undefined, retryOpensAt: undefined,
})

const handlers: Record<string, Handler> = {
  AssertionMade: async (ev, { w, env }) => {
    const p = ev.data
    const id = hex(p.assertionId)
    const a = (await w.get('Assertion', id)) ?? blank(id)
    const asserter = String(p.asserter)
    await w.set('Assertion', {
      ...a, market_id: a.market_id || hex(p.marketId), oov3Asserter: lc(asserter), oov3AsserterBase58: asserter,
      currency: lc(env.bondMint), currencyBase58: env.bondMint,
      expiresAt: (a.expiresAt as bigint) || big(p.expiresAt), bond: (a.bond as bigint) || big(p.bond),
    })
  },
  AssertionDisputed: async (ev, { w }) => {
    const id = hex(ev.data.assertionId)
    const a = await w.get('Assertion', id)
    if (!a) return
    const disputer = String(ev.data.disputer)
    await w.set('Assertion', { ...a, disputed: true, disputer: lc(disputer), disputerBase58: disputer, disputedAt: ev.timestamp })
    const d = await w.get('Dispute', id)
    await w.set('Dispute', {
      id, market_id: (a.market_id as string) || undefined, disputer: lc(disputer), disputerBase58: disputer,
      caller: lc(ev.feePayer), callerBase58: ev.feePayer, viaTreasury: d?.viaTreasury ?? false, treasuryBond: d?.treasuryBond,
      closed: d?.closed ?? false, syncedByOracle: d?.syncedByOracle ?? false, disputedAt: ev.timestamp, txHash: ev.signature,
    })
  },
  // The arbiter's answer: recorded when the venue settles (AssertionSettled carries the same verdict and the payout).
  AssertionResolved: async () => {},
  AssertionSettled: async (ev: IndexedEvent, { w }) => {
    const a = await w.get('Assertion', hex(ev.data.assertionId))
    if (!a) return
    const truthful = Boolean(ev.data.truthful)
    // eros-venue pays the bond to the winner: the asserter when truthful, else the disputer (SD-11a).
    const recipient = truthful ? (a.oov3AsserterBase58 as string | undefined) ?? (a.asserterBase58 as string | undefined) : (a.disputerBase58 as string | undefined)
    await w.set('Assertion', {
      ...a, settled: true, truthful, bondRecipient: recipient ? lc(recipient) : undefined, bondRecipientBase58: recipient, settledAt: ev.timestamp,
    })
  },
}

export const venue: Handler = async (ev, ctx) => {
  if (ev.program !== 'venue') return
  await handlers[ev.name]?.(ev, ctx)
}
