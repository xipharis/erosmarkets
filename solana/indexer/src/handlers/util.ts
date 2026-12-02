// Shared handler types and value helpers. Ported from oracle/indexer/src/lib.ts (enum names, `blankMarket`,
// `deadlineOf`, `refresh`) with Solana value encodings: ids and hashes as lowercase 0x-hex (as Envio delivers EVM
// bytes32), addresses lowercased in the schema's fields with the exact base58 in the `*Base58` additions.
import type { EntityRow, EntityStore } from '../entities.ts'

/** One decoded program event, positioned in the chain (CP11 task 2). */
export type IndexedEvent = {
  program: 'engine' | 'oracle' | 'venue'
  /** The Solana event (EngineEvent variant for engine batches). */
  name: string
  data: Record<string, unknown>
  /** `signature:instructionIndex:innerIndex:position` (SPEC_DELTAS SD-43). */
  id: string
  slot: number
  /** Order of the event within its slot (SD-43). */
  logIndex: number
  /** Block time, unix seconds. */
  timestamp: bigint
  signature: string
  feePayer: string
  /** For engine events: the batch's market (EngineEvents.market). */
  market?: string
}

export type Env = {
  chainId: number
  programs: { engine: string; oracle: string; venue: string }
  /** The engine's collateral vault PDA (the EVM vault's address). */
  collateralVault: string
  /** The venue's bond mint (VenueConfig.bond_mint), the OOv3 `currency`. */
  bondMint: string
  /** The engine's collateral mint (Global.mint): CollateralTransfer's `token`. */
  collateralMint: string
}

export type Ctx = { w: EntityStore; env: Env }
export type Handler = (ev: IndexedEvent, ctx: Ctx) => Promise<void>

export const STATE = ['None', 'EarlyCheck', 'EarlyReview', 'L1Pending', 'L2Pending', 'Review', 'Open', 'Proposed', 'Disputed', 'Voided', 'Final'] as const
export const PATH = ['NONE', 'L1', 'L2_AUTO', 'REVIEWED', 'PERMISSIONLESS'] as const
export const RS = { Review: 5, Open: 6, Proposed: 7, Disputed: 8, Final: 10 } as const
export const LIVE_STATES: readonly number[] = [RS.Proposed, RS.Disputed, RS.Review, RS.Open]

export const lc = (s: string) => s.toLowerCase()
export function hex(v: unknown): string {
  if (!(v instanceof Uint8Array)) throw new Error('expected bytes')
  return '0x' + Buffer.from(v).toString('hex')
}
export function utf8(v: unknown): string {
  if (!(v instanceof Uint8Array)) throw new Error('expected bytes')
  return new TextDecoder('utf-8', { fatal: true }).decode(v)
}
export function big(v: unknown): bigint {
  if (typeof v === 'bigint') return v
  if (typeof v === 'number' && Number.isSafeInteger(v)) return BigInt(v)
  throw new Error(`expected an integer, got ${typeof v}`)
}
export function num(v: unknown): number {
  const n = typeof v === 'bigint' ? Number(v) : v
  if (typeof n !== 'number' || !Number.isSafeInteger(n)) throw new Error('expected a safe integer')
  return n
}
/** A 32-byte little-endian integer (ethnum `to_le_bytes`), two's complement when signed. */
export function wide(v: unknown, signed: boolean): bigint {
  if (!(v instanceof Uint8Array) || v.length !== 32) throw new Error('expected 32 little-endian bytes')
  let n = 0n
  for (let i = 31; i >= 0; i--) n = (n << 8n) | BigInt(v[i]!)
  return signed && v[31]! & 0x80 ? n - (1n << 256n) : n
}

/** Defaults for a market seen before its MarketListed event (the oracle initialises it inside create_market). */
export function blankMarket(id: string, ev: IndexedEvent): EntityRow {
  return {
    id, engine: '', engineBase58: undefined, tau: 0n, hasFeed: false, groupId: '', rulesHash: '', specHash: '', gateHash: '', listedAt: ev.timestamp,
    listedTx: ev.signature, state: 0, stateName: STATE[0], live: false, deadline: 0n, haltedAt: undefined, voidDeadline: undefined,
    oiHaltLots: undefined, trustSetId: undefined, requestCount: 0, attempts: 0, proposedOutcome: 0, proposedPath: 0, evidenceHash: undefined,
    evidenceURI: undefined, valueHash: undefined, observedAt: undefined, assertion_id: undefined, rejectedMask: 0, retryOpensAt: undefined,
    panelNotYet: 0, finalOutcome: 0, finalReason: undefined, voidReason: undefined, updatedAt: ev.timestamp,
  }
}

/** lib.ts `deadlineOf`: the soonest of a live undisputed assertion's expiry, Review's retry, the void deadline; else tau. */
export function deadlineOf(m: EntityRow, a: EntityRow | undefined): bigint {
  const candidates: bigint[] = []
  if (m.state === RS.Proposed && a && !a.disputed && !a.settled) candidates.push(a.expiresAt as bigint)
  if (m.state === RS.Review && m.retryOpensAt !== undefined && m.retryOpensAt !== null) candidates.push(m.retryOpensAt as bigint)
  if (m.voidDeadline !== undefined && m.voidDeadline !== null) candidates.push(m.voidDeadline as bigint)
  if (candidates.length === 0) return m.tau as bigint
  return candidates.reduce((x, y) => (y < x ? y : x))
}

/** lib.ts `refresh`: recomputes stateName, live, deadline and updatedAt. */
export function refresh(m: EntityRow, a: EntityRow | undefined, ev: IndexedEvent): EntityRow {
  const state = m.state as number
  const next = { ...m, stateName: STATE[state] ?? String(state), live: LIVE_STATES.includes(state), updatedAt: ev.timestamp }
  return { ...next, deadline: deadlineOf(next, a) }
}
