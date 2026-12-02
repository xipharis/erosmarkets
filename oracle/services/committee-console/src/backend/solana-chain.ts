import type { ProgramEventScanner } from '@eros/solana-tx'
import type { Address } from '@solana/kit'
import { buildUrl } from '@eros-oracle/feedspec'
import type { Hex } from 'viem'
import { SolanaRegistry, bytesToHex, oracleProgram } from '../../../local-integration/src/solana-registry.js'
import { SolanaServiceStore } from '../../../local-integration/src/solana-store.js'
import type { CaseReads, PanelEvent } from './types.js'

type Saved = { id: Hex; to?: number; at: string; panel?: Omit<PanelEvent, 'at'> }

export function solanaCaseChain(registry: SolanaRegistry, scanner: ProgramEventScanner, state: { path: string; scope: string }): CaseReads<Address> {
  const store = new SolanaServiceStore<Saved>(state.path, state.scope)
  let scanning: Promise<void> | undefined
  const sync = () => scanning ??= (async () => {
    await scanner.scan(async delivery => {
      const time = await registry.rpc.getBlockTime(delivery.slot).send()
      if (time === null) throw new Error('Panel event block time unavailable')
      for (const { id, event } of delivery.events) {
        if (store.get(id) || event.programAddress !== oracleProgram || !['StateChanged', 'PanelResultAccepted'].includes(event.name)) continue
        const d = event.data
        store.set(id, { id: bytesToHex(d.marketId as Uint8Array), at: String(time), ...(event.name === 'StateChanged' ? { to: Number(d.to) }
          : { panel: { phase: Number(d.phase), labels: Array.from(d.labels as Uint8Array), calibratedBps: d.calibratedBps as number[],
            evidenceHash: bytesToHex(d.evidenceHash as Uint8Array), evidenceURI: new TextDecoder().decode(d.evidenceUri as Uint8Array), routedTo: Number(d.routedTo) } }) })
      }
    })
  })().finally(() => { scanning = undefined })
  return {
    now: () => registry.now(), resolution: id => registry.resolution(id),
    async core(id) { const c = await registry.core(id); return { tau: c.tau, hasFeed: c.hasFeed, gateHash: bytesToHex(c.gateHash), l2DeadlineSecs: BigInt(c.l2DeadlineSecs), earlyTtlSecs: BigInt(c.earlyTtlSecs) } },
    async text(id) { const t = await registry.text(id); return { question: t.question, rules: t.rules } },
    async allowList(id) { return (await registry.text(id)).allowList },
    async l1Url(id) { return (await registry.core(id)).hasFeed ? buildUrl((await registry.text(id)).feed) : undefined },
    async activeTrustSetId() { return (await registry.config()).activeTrustSetId },
    async committee(id) { const t = await registry.trustSet(id); return { members: t.cfg.committee, threshold: t.cfg.threshold, revoked: t.cfg.committee.map((_key, i) => (t.memberRevoked & (1 << i)) !== 0) } },
    async lastPanelResult(id) { await sync(); const event = store.entries().map(([, e]) => e).filter(e => e.id === id.toLowerCase() && e.panel).at(-1); return event?.panel ? { ...event.panel, at: BigInt(event.at) } : null },
    async enteredAt(id, state) { await sync(); const event = store.entries().map(([, e]) => e).filter(e => e.id === id.toLowerCase() && e.to === state).at(-1); return event ? BigInt(event.at) : null },
    async markets() { await sync(); return [...new Set(store.entries().map(([, e]) => e.id))] },
  }
}
