// Port of oracle/indexer/src/handlers/{ResolutionOracle,MarketRegistry,BondTreasury}.ts over eros-oracle's events
// (MAPPING: same names; BondTreasury's BondReturned/BondLost/BondStuck are `BondBooked` with `how` 0/1/2 and
// RewardOwed is `RewardPaid` with `owed`, SD-18). The proposer EVM reads from `tx.from` is the fee payer.
import type { EntityRow } from '../entities.ts'
import { blankMarket, big, hex, lc, num, PATH, refresh, STATE, utf8, type Ctx, type Handler, type IndexedEvent } from './util.ts'

async function market(ctx: Ctx, id: string, ev: IndexedEvent): Promise<EntityRow> {
  return (await ctx.w.get('Market', id)) ?? blankMarket(id, ev)
}
async function save(ctx: Ctx, m: EntityRow, ev: IndexedEvent) {
  const a = m.assertion_id ? await ctx.w.get('Assertion', m.assertion_id as string) : undefined
  await ctx.w.set('Market', refresh(m, a, ev))
}
const base = (ev: IndexedEvent) => ({ block: ev.slot, timestamp: ev.timestamp, txHash: ev.signature })

const resolution: Record<string, Handler> = {
  ResolutionInitialized: async (ev, ctx) => save(ctx, await market(ctx, hex(ev.data.marketId), ev), ev),
  HaltRecorded: async (ev, ctx) => {
    const p = ev.data
    const m = await market(ctx, hex(p.marketId), ev)
    await save(ctx, { ...m, haltedAt: big(p.economicHaltAt), oiHaltLots: big(p.oiHaltLots), voidDeadline: big(p.voidDeadline), trustSetId: num(p.trustSetId) }, ev)
  },
  StateChanged: async (ev, ctx) => {
    const p = ev.data
    const m = await market(ctx, hex(p.marketId), ev)
    const [from, to] = [num(p.from), num(p.to)]
    await ctx.w.set('Resolution', { id: ev.id, market_id: m.id, from, to, fromName: STATE[from] ?? String(from), toName: STATE[to] ?? String(to), ...base(ev) })
    await save(ctx, { ...m, state: to }, ev)
  },
  ResolutionRequested: async (ev, ctx) => {
    const m = await market(ctx, hex(ev.data.marketId), ev)
    await save(ctx, { ...m, requestCount: num(ev.data.requestCount) }, ev)
  },
  ProposedL1: async (ev, ctx) => {
    const p = ev.data
    const m = await market(ctx, hex(p.marketId), ev)
    await ctx.w.set('Proposal', {
      id: ev.id, market_id: m.id, outcome: num(p.outcome), path: 1, pathName: PATH[1], evidenceHash: hex(p.evidenceHash), evidenceURI: undefined,
      valueHash: hex(p.valueHash), observedAt: big(p.observedAt), attempt: m.attempts, proposer: lc(ev.feePayer), proposerBase58: ev.feePayer,
      logIndex: ev.logIndex, ...base(ev),
    })
    await save(ctx, { ...m, proposedOutcome: num(p.outcome), proposedPath: 1, evidenceHash: hex(p.evidenceHash), evidenceURI: undefined, valueHash: hex(p.valueHash), observedAt: big(p.observedAt) }, ev)
  },
  ProposalRecorded: async (ev, ctx) => {
    const p = ev.data
    const m = await market(ctx, hex(p.marketId), ev)
    const path = num(p.path)
    const uri = utf8(p.evidenceUri)
    await ctx.w.set('Proposal', {
      id: ev.id, market_id: m.id, outcome: num(p.outcome), path, pathName: PATH[path] ?? String(path), evidenceHash: hex(p.evidenceHash),
      evidenceURI: uri, valueHash: undefined, observedAt: undefined, attempt: num(p.attempt), proposer: lc(ev.feePayer), proposerBase58: ev.feePayer,
      logIndex: ev.logIndex, ...base(ev),
    })
    await save(ctx, { ...m, proposedOutcome: num(p.outcome), proposedPath: path, evidenceHash: hex(p.evidenceHash), evidenceURI: uri, valueHash: undefined, observedAt: undefined }, ev)
  },
  PanelResultAccepted: async (ev, ctx) => {
    const p = ev.data
    const m = await market(ctx, hex(p.marketId), ev)
    const routedTo = num(p.routedTo)
    await ctx.w.set('PanelResult', {
      id: ev.id, market_id: m.id, phase: num(p.phase), labels: Array.from(p.labels as ArrayLike<number>, num), calibratedBps: Array.from(p.calibratedBps as ArrayLike<number>, num),
      evidenceHash: hex(p.evidenceHash), evidenceURI: utf8(p.evidenceUri), routedTo, routedToName: STATE[routedTo] ?? String(routedTo), ...base(ev),
    })
    await save(ctx, m, ev)
  },
  PanelNotYet: async (ev, ctx) => {
    const m = await market(ctx, hex(ev.data.marketId), ev)
    await save(ctx, { ...m, panelNotYet: (m.panelNotYet as number) + 1 }, ev)
  },
  // ADJ-27: an assertion's attempt is `attempts` before the assertion increments it. eros-oracle pins one venue
  // (SD-18), so `venue` is the eros-venue program; its AssertionMade comes from a CPI in the same transaction.
  Asserted: async (ev, ctx) => {
    const p = ev.data
    const m = await market(ctx, hex(p.marketId), ev)
    const id = hex(p.assertionId)
    const prior = await ctx.w.get('Assertion', id)
    const venue = ctx.env.programs.venue
    const a: EntityRow = {
      id, market_id: m.id, attempt: m.attempts, venue: lc(venue), venueBase58: venue, outcome: num(p.outcome), path: num(p.path), bond: big(p.bond),
      liveness: big(p.liveness), expiresAt: big(p.expiresAt), asserter: lc(String(p.asserter)), asserterBase58: String(p.asserter), assertedAt: ev.timestamp,
      assertedTx: ev.signature, assertedBlock: ev.slot, assertedLogIndex: ev.logIndex,
      oov3Asserter: prior?.oov3Asserter, oov3AsserterBase58: prior?.oov3AsserterBase58, currency: prior?.currency, currencyBase58: prior?.currencyBase58, identifier: prior?.identifier, domainId: prior?.domainId,
      disputed: prior?.disputed ?? false, disputer: prior?.disputer, disputerBase58: prior?.disputerBase58, disputedAt: prior?.disputedAt,
      settled: prior?.settled ?? false, truthful: prior?.truthful, bondRecipient: prior?.bondRecipient, bondRecipientBase58: prior?.bondRecipientBase58,
      settledAt: prior?.settledAt, rejected: false, rejectedMask: undefined, retryOpensAt: undefined,
    }
    await ctx.w.set('Assertion', a)
    await ctx.w.set('Market', refresh({ ...m, attempts: (m.attempts as number) + 1, assertion_id: id }, a, ev))
  },
  Disputed: async (ev, ctx) => {
    const id = hex(ev.data.assertionId)
    const d = await ctx.w.get('Dispute', id)
    await ctx.w.set('Dispute', {
      id, market_id: hex(ev.data.marketId), disputer: d?.disputer, disputerBase58: d?.disputerBase58, caller: d?.caller, callerBase58: d?.callerBase58,
      viaTreasury: d?.viaTreasury ?? false, treasuryBond: d?.treasuryBond, closed: d?.closed ?? false, syncedByOracle: true,
      disputedAt: d?.disputedAt ?? ev.timestamp, txHash: d?.txHash ?? ev.signature,
    })
    const a = await ctx.w.get('Assertion', id)
    if (a) await ctx.w.set('Assertion', { ...a, disputed: true, disputedAt: a.disputedAt ?? ev.timestamp })
    await save(ctx, await market(ctx, hex(ev.data.marketId), ev), ev)
  },
  AssertionRejected: async (ev, ctx) => {
    const p = ev.data
    const m = await market(ctx, hex(p.marketId), ev)
    const a = await ctx.w.get('Assertion', hex(p.assertionId))
    if (a) await ctx.w.set('Assertion', { ...a, rejected: true, rejectedMask: num(p.rejectedMask), retryOpensAt: big(p.retryOpensAt) })
    await save(ctx, { ...m, rejectedMask: num(p.rejectedMask), retryOpensAt: big(p.retryOpensAt), assertion_id: undefined }, ev)
  },
  Finalized: async (ev, ctx) => {
    const m = await market(ctx, hex(ev.data.marketId), ev)
    await save(ctx, { ...m, finalOutcome: num(ev.data.outcome), finalReason: num(ev.data.reason) }, ev)
  },
  Voided: async (ev, ctx) => {
    const m = await market(ctx, hex(ev.data.marketId), ev)
    await save(ctx, { ...m, voidReason: num(ev.data.reason) }, ev)
  },
  TrustSetCreated: async (ev, ctx) => {
    await ctx.w.set('TrustSet', { id: String(num(ev.data.setId)), production: Boolean(ev.data.production), createdAt: ev.timestamp, active: false, activatedAt: undefined, revocations: [] })
  },
  TrustSetActivated: async (ev, ctx) => {
    const id = String(num(ev.data.setId))
    const t = await ctx.w.get('TrustSet', id)
    if (!t) throw new Error(`TrustSetActivated: unknown trust set ${id}`)
    for (const prev of await ctx.w.getWhere('TrustSet', 'active', true)) if (prev.id !== id) await ctx.w.set('TrustSet', { ...prev, active: false })
    await ctx.w.set('TrustSet', { ...t, active: true, activatedAt: ev.timestamp })
  },
  TrustSetRevoked: async (ev, ctx) => {
    const id = String(num(ev.data.setId))
    const t = await ctx.w.get('TrustSet', id)
    if (!t) throw new Error(`TrustSetRevoked: unknown trust set ${id}`)
    await ctx.w.set('TrustSet', { ...t, revocations: [...(t.revocations as string[]), `${num(ev.data.what)}:${hex(ev.data.detail)}`] })
  },
  WatchdogHeartbeat: async (ev, ctx) => {
    const key = String(ev.data.watchdog)
    const id = lc(key)
    const w = await ctx.w.get('Watchdog', id)
    await ctx.w.set('Watchdog', { id, watchdogBase58: key, lastHeartbeat: big(ev.data.at), beats: ((w?.beats as number | undefined) ?? 0) + 1 })
  },
  // MarketRegistry
  MarketListed: async (ev, ctx) => {
    const p = ev.data
    const m = await market(ctx, hex(p.marketId), ev)
    const a = m.assertion_id ? await ctx.w.get('Assertion', m.assertion_id as string) : undefined
    const engine = String(p.engine)
    await ctx.w.set('Market', refresh({
      ...m, engine: lc(engine), engineBase58: engine, tau: big(p.tau), hasFeed: Boolean(p.hasFeed), groupId: hex(p.groupId), rulesHash: hex(p.rulesHash),
      specHash: hex(p.specHash), gateHash: hex(p.gateHash), listedAt: ev.timestamp, listedTx: ev.signature,
    }, a, ev))
  },
  CategorySet: async (ev, ctx) => {
    const p = ev.data
    await ctx.w.set('Category', { id: hex(p.categoryId), gateHash: hex(p.gateHash), u95Bps: num(p.u95Bps), sampleN: big(p.sampleN), validated: Boolean(p.validated), updatedAt: ev.timestamp })
  },
}

// BondTreasury → TreasuryLedger rows and the treasury side of Dispute.
const ledger = (ev: IndexedEvent, kind: string, amount: bigint, f: Record<string, unknown> = {}) => ({
  id: ev.id, kind, ledger: undefined, market_id: undefined, attempt: undefined, account: undefined, accountBase58: undefined, assertionId: undefined,
  amount, ...base(ev), ...f,
})
const account = (key: unknown) => ({ account: lc(String(key)), accountBase58: String(key) })
const HOW = ['BondReturned', 'BondLost', 'BondStuck'] as const

const treasury: Record<string, Handler> = {
  Deposited: async (ev, { w }) => w.set('TreasuryLedger', ledger(ev, 'Deposited', big(ev.data.amount), { ledger: num(ev.data.ledger), ...account(ev.data.from) })),
  Withdrawn: async (ev, { w }) => w.set('TreasuryLedger', ledger(ev, 'Withdrawn', big(ev.data.amount), { ledger: num(ev.data.ledger), ...account(ev.data.to) })),
  ListingCommitted: async (ev, { w }) => w.set('TreasuryLedger', ledger(ev, 'ListingCommitted', big(ev.data.bondAtCap), { ledger: 0, market_id: hex(ev.data.marketId) })),
  ListingReleased: async (ev, { w }) => w.set('TreasuryLedger', ledger(ev, 'ListingReleased', big(ev.data.amount), { ledger: 0, market_id: hex(ev.data.marketId) })),
  // One pinned venue (SD-18): the account is the eros-venue program.
  AssertionFunded: async (ev, { w, env }) => w.set('TreasuryLedger', ledger(ev, 'AssertionFunded', big(ev.data.bond), {
    ledger: 0, market_id: hex(ev.data.marketId), attempt: num(ev.data.attempt), ...account(env.programs.venue),
  })),
  BondBooked: async (ev, { w }) => {
    const how = num(ev.data.how)
    const kind = HOW[how]
    if (!kind) throw new Error(`BondBooked: unknown how ${how}`)
    await w.set('TreasuryLedger', ledger(ev, kind, big(ev.data.amount), { ledger: 0, market_id: hex(ev.data.marketId), attempt: num(ev.data.attempt) }))
  },
  DisputeFunded: async (ev, { w }) => {
    const id = hex(ev.data.assertionId)
    await w.set('TreasuryLedger', ledger(ev, 'DisputeFunded', big(ev.data.bond), { ledger: 1, market_id: hex(ev.data.marketId), assertionId: id }))
    const d = await w.get('Dispute', id)
    await w.set('Dispute', {
      id, market_id: hex(ev.data.marketId), disputer: d?.disputer, disputerBase58: d?.disputerBase58, caller: d?.caller, callerBase58: d?.callerBase58,
      viaTreasury: true, treasuryBond: big(ev.data.bond), closed: d?.closed ?? false, syncedByOracle: d?.syncedByOracle ?? false,
      disputedAt: d?.disputedAt ?? ev.timestamp, txHash: d?.txHash ?? ev.signature,
    })
  },
  DisputeClosed: async (ev, { w }) => {
    const id = hex(ev.data.assertionId)
    await w.set('TreasuryLedger', ledger(ev, 'DisputeClosed', 0n, { ledger: 1, assertionId: id }))
    const d = await w.get('Dispute', id)
    if (d) await w.set('Dispute', { ...d, closed: true })
  },
  RewardPaid: async (ev, { w }) => w.set('TreasuryLedger', ledger(ev, ev.data.owed ? 'RewardOwed' : 'RewardPaid', big(ev.data.amount), {
    ledger: 2, market_id: hex(ev.data.marketId), ...account(ev.data.proposer),
  })),
  OwedClaimed: async (ev, { w }) => w.set('TreasuryLedger', ledger(ev, 'OwedClaimed', big(ev.data.amount), { ledger: 2, ...account(ev.data.proposer) })),
  Skimmed: async (ev, { w }) => w.set('TreasuryLedger', ledger(ev, 'Skimmed', big(ev.data.amount))),
}

export const oracle: Handler = async (ev, ctx) => {
  if (ev.program !== 'oracle') return
  const h = resolution[ev.name] ?? treasury[ev.name]
  if (h) await h(ev, ctx)
}
