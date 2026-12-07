// The planners' view of a market and the jobs they return. The Solana keeper (solana.ts) builds the views from
// program accounts and turns each job into its program instruction.
import type { Resolution as ResolutionAccount } from '@eros/solana-clients/oracle'
import type { Hex } from 'viem'

/** A market's `Resolution` account as the Solana keeper reads it, with the assertion id as hex. */
export type Resolution = Omit<ResolutionAccount, 'assertionId'> & { assertionId: Hex }

/** The market's engine: one engine program serves every Solana market. */
export type EngineIdentity = { kind: 'book-risk' }

/** A contract named in deployments/<network>.json, or a market's engine (`address`). */
export type Target = 'ResolutionOracle' | 'KeeperRouter' | 'BondTreasury' | 'Engine'

/** Sent at most once per `(marketId, stateVersion, action)`, and only while the market is still at `stateVersion`. */
export type Job = {
  marketId: Hex
  stateVersion: Hex
  action: string
  target: Target
  functionName: string
  args: readonly unknown[]
  /** A stable name for the call. */
  gasKey: string
  engineIdentity?: EngineIdentity & { address: Hex }
  /** True when the simulated result means nothing would change (default: the call returned false). */
  isNoop?: (result: unknown) => boolean
  /** Jobs with the same batch key that pass their checks in one tick are sent as one call. */
  batch?: Batch
  /** For target 'Engine'. */
  address?: Hex
  /** For a job whose state is not the market's resolution: the current version, which must still be `stateVersion`. */
  freshVersion?: () => Promise<Hex>
}

export type Batch = {
  key: string
  max: number
  /** The one call that does the whole batch. */
  call(ids: Hex[]): Pick<Job, 'target' | 'functionName' | 'args'>
}

/** Fixed at listing, so read once. */
export type MarketInfo = {
  tau: bigint
  hasFeed: boolean
  bufferSecs: bigint // feed markets only (0 otherwise)
  l1TimeoutSecs: bigint // feed markets only (0 otherwise)
  l2DeadlineSecs: bigint
  earlyTtlSecs: bigint
  engine: Hex
  groupId: Hex // 0 = none
  groupExclusive: boolean
}

export type AssertionStatus = { exists: boolean; disputed: boolean; settled: boolean; truthful: boolean; expiresAt: bigint }

/** Lazy reads beyond the resolution. */
export interface MarketReads {
  assertionStatus(): Promise<AssertionStatus>
  assertionLedger(): Promise<bigint>
  /** The bond `assertProposal` would post now. */
  bondFor(): Promise<bigint>
  /** From the globals version the market pinned. */
  minRequestIntervalSecs(): Promise<bigint>
  /** The market that finalized YES in this market's exclusive group (0 = none). */
  groupFinalYes(): Promise<Hex>
  settlementStatus(): Promise<SettlementStatus>
}

export type SettlementStatus = {
  halted: boolean
  finalOutcome: number // EngineOutcome numbering
  invalidPriceReady: boolean
  snapshotCursor: bigint
  payoutCursor: bigint
  accountCount: bigint
  claimsEnabled: boolean
  accountingComplete: boolean
  recoveryRequired: boolean
}

export type MarketView = {
  id: Hex
  resolution: Resolution
  stateVersion: Hex
  now: bigint
  info: MarketInfo
  engineIdentity: EngineIdentity
  reads: MarketReads
  /** Logged at error level with `alert: true`, for paging. */
  alert(msg: string, data?: Record<string, unknown>): void
}

/** Returns the market's due jobs, most urgent first. */
export type Planner = (m: MarketView) => Job[] | Promise<Job[]>
