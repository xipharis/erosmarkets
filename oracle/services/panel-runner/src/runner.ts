// The panel policy, shared by the Solana panel runner. For a market in EarlyCheck (before T) or L2Pending (after T):
//   1. check the market pins this runner's models, prompt and calibration (else the run is refused)
//   2. take a fresh snapshot and keep it under its evidenceHash
//   3. scan for injection, ask the models, calibrate; keep `<evidenceHash>.panel.json` for the committee console
//   4. pre-check the route (the oracle decides): a NOT_YET majority after T is not sent and re-runs after
//      15 min, 30 min, 1 h, … until the L2 deadline
// Signing, sending and confirmation belong to the transport (solana-runner.ts).
import { type ModelCall, modelIdHash, type PanelResult } from '@eros-oracle/oracle-sdk'
import { canonicalBytes, evidenceHash, type Item, type Snapshot, type SnapshotRequest } from '@eros-oracle/snapshotter'
import { mkdirSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { type Hex, keccak256, stringToBytes } from 'viem'
import { type CalibrationMap, type Candidate, calibrate, calibratorHash, candidate } from './calibration'
import type { Scan } from './injection'
import type { ModelOutcome } from './models/client'
import { buildCall, type PinnedPrompt, promptFor } from './prompts'

export const RState = { None: 0, EarlyCheck: 1, EarlyReview: 2, L1Pending: 3, L2Pending: 4, Review: 5 } as const
export const Phase = { EARLY: 1, POST_T: 2 } as const
export const LABEL = { ABSTAIN: 0, YES: 1, NO: 2, INVALID: 3, NOT_YET: 4 } as const
export const RERUN_FIRST_SECS = 15n * 60n // then doubling
export const SIGNATURE_TTL_SECS = 3600n

export type AIConfig = { modelIdHashes: readonly Hex[]; promptHash: Hex; calibratorHash: Hex; categoryId: Hex; highConfBps: number }
export type MarketView = {
  state: number
  attempts: number
  trustSetId: number
  l2StartedAt: bigint
  earlyStartedAt: bigint
  tau: bigint
  hasFeed: boolean
  gateHash: Hex
  l2DeadlineSecs: bigint
  earlyTtlSecs: bigint
}

/** The reads the panel policy needs from the chain. */
export type PanelChain = {
  now(): Promise<bigint>
  /** StateChanged logs since the last call. */
  stateChanges(): Promise<{ id: Hex; to: number }[]>
  market(id: Hex): Promise<MarketView>
  aiConfig(id: Hex): Promise<AIConfig>
  text(id: Hex): Promise<{ question: string; rules: string }>
  l1Url(id: Hex): Promise<string | undefined>
  allowList(id: Hex): Promise<string[]>
  activeTrustSetId(): Promise<number>
  categoryValidated(categoryId: Hex, gateHash: Hex): Promise<boolean>
}

export type Route = 'EarlyReview' | 'None' | 'Review' | 'AutoPropose' | 'NotYet'

export type RunResult = {
  id: Hex
  phase: number
  route: Route
  evidenceHash: Hex
  evidenceURI: string
  outcomes: ModelOutcome[]
  calibratedBps: number[]
  scan: Scan
  sent?: Hex
  confirmed?: boolean
  skipped?: string
}

/** `<evidenceHash>.panel.json`, for the committee console. Not hashed or signed. */
export type PanelRecord = {
  version: 1
  marketId: Hex
  phase: number
  evidenceHash: Hex
  evidenceURI: string
  outcomes: { model: string; label: string; labelCode: number; confidence: number | null; cited: number[]; rationale: string; abstainReason?: string }[]
  calibratedBps: number[]
  flags: number
  findings: Scan['findings']
  candidate: Candidate
}

/** Chain-neutral snapshot/model policy; the transport owns signing, sending and confirmation. */
export type PanelPolicyDeps = {
  chain: PanelChain
  prompts: readonly PinnedPrompt[]
  /** A market's modelIdHashes pick three of these. */
  models: readonly string[]
  maps: readonly CalibrationMap[]
  takeSnapshot(req: SnapshotRequest): Promise<Snapshot>
  scan(snapshot: Snapshot, prompt: PinnedPrompt): Promise<Scan>
  askPanel(models: readonly string[], call: ModelCall, items: readonly Item[]): Promise<ModelOutcome[]>
  /** Extra evidence pages per market. */
  pagesFor?(id: Hex): string[]
  snapshotDir: string
  log?: (level: 'info' | 'warn' | 'error', msg: string, data?: Record<string, unknown>) => void
}

export class RunnerConfigError extends Error {}

/** In modelIdHashes order; throws when one is not configured. */
export function pinnedModels(ai: AIConfig, models: readonly string[]): string[] {
  return ai.modelIdHashes.map((h) => {
    const m = models.find((x) => modelIdHash(x) === h.toLowerCase())
    if (!m) throw new RunnerConfigError(`modelIdHash ${h} is not one of the configured models`)
    return m
  })
}

const unanimousKnown = (labels: number[]) => labels[0] === labels[1] && labels[1] === labels[2] && [LABEL.YES, LABEL.NO, LABEL.INVALID].includes(labels[0] as 1 | 2 | 3)
const unanimousBinary = (labels: number[]) => labels[0] === labels[1] && labels[1] === labels[2] && (labels[0] === LABEL.YES || labels[0] === LABEL.NO)
export const watchKey = (m: MarketView) => m.state === RState.EarlyCheck ? `early:${m.earlyStartedAt}` : `l2:${m.l2StartedAt}:${m.attempts}`

/** The oracle's expected route, so a result the oracle would not act on is not sent. */
export function preRoute(phase: number, labels: number[], bps: number[], flags: number, ai: AIConfig, categoryValidated: boolean): Route {
  if (phase === Phase.EARLY) return flags !== 0 || (unanimousKnown(labels) && bps.every((b) => b >= ai.highConfBps)) ? 'EarlyReview' : 'None'
  if (labels.filter((l) => l === LABEL.NOT_YET).length >= 2) return 'NotYet'
  const couldAuto = flags === 0 && categoryValidated && unanimousBinary(labels) && bps.every((b) => b >= ai.highConfBps)
  return couldAuto ? 'AutoPropose' : 'Review'
}

export async function evaluatePanel(id: Hex, d: PanelPolicyDeps, m: MarketView, phase: number): Promise<RunResult> {
  const c = d.chain
  const ai = await c.aiConfig(id)
  const models = pinnedModels(ai, d.models)
  const prompt = promptFor(d.prompts, ai.categoryId, ai.promptHash)
  const maps = models.map((model) => {
    const map = d.maps.find((x) => x.model === model)
    if (!map) throw new RunnerConfigError(`no calibration map for ${model}`)
    return map
  })
  if (calibratorHash(maps) !== ai.calibratorHash.toLowerCase()) throw new RunnerConfigError(`the market pins calibratorHash ${ai.calibratorHash}; these maps hash to ${calibratorHash(maps)}`)

  const snapshot = await d.takeSnapshot({ marketId: id, l1Url: m.hasFeed ? await c.l1Url(id) : undefined, allowList: await c.allowList(id), pages: d.pagesFor?.(id) ?? [] })
  const evHash = evidenceHash(snapshot)
  mkdirSync(d.snapshotDir, { recursive: true })
  writeFileSync(join(d.snapshotDir, `${evHash}.json`), canonicalBytes(snapshot))
  const uri = `eros-snapshot:${evHash}`

  const scan = await d.scan(snapshot, prompt)
  const outcomes = await d.askPanel(models, buildCall(prompt, { ...(await c.text(id)), tau: m.tau }, snapshot), snapshot.items)
  const bps = calibrate(outcomes, maps)
  const labels = outcomes.map((o) => o.labelCode)
  const record: PanelRecord = {
    version: 1,
    marketId: id,
    phase,
    evidenceHash: evHash,
    evidenceURI: uri,
    outcomes: outcomes.map((o) => ({ model: o.model, label: o.label, labelCode: o.labelCode, confidence: o.confidence, cited: o.cited, rationale: o.rationale, ...(o.abstainReason ? { abstainReason: o.abstainReason } : {}) })),
    calibratedBps: bps,
    flags: scan.flags,
    findings: scan.findings,
    candidate: candidate(outcomes, bps),
  }
  writeFileSync(join(d.snapshotDir, `${evHash}.panel.json`), JSON.stringify(record, null, 2) + '\n')
  const validated = phase === Phase.POST_T && (await c.categoryValidated(ai.categoryId, m.gateHash))
  const route = preRoute(phase, labels, bps, scan.flags, ai, validated)
  const base: RunResult = { id, phase, route, evidenceHash: evHash, evidenceURI: uri, outcomes, calibratedBps: bps, scan }
  return base
}

export async function panelPayload(d: PanelPolicyDeps, m: MarketView, base: RunResult): Promise<PanelResult> {
  return {
    marketId: base.id,
    phase: base.phase,
    attempt: m.attempts,
    labels: base.outcomes.map(o => o.labelCode) as [number, number, number],
    calibratedBps: base.calibratedBps as [number, number, number],
    evidenceHash: base.evidenceHash,
    evidenceURIHash: keccak256(stringToBytes(base.evidenceURI)),
    gateHash: m.gateHash,
    flags: base.scan.flags,
    trustSetId: base.phase === Phase.EARLY ? await d.chain.activeTrustSetId() : m.trustSetId,
    deadline: (await d.chain.now()) + SIGNATURE_TTL_SECS,
  }
}
