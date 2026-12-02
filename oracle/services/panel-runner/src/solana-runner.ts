import { setTimeout as sleep } from 'node:timers/promises'
import type { Hex } from 'viem'
import { evaluatePanel, panelPayload, Phase, RERUN_FIRST_SECS, RState, RunnerConfigError, watchKey, type PanelPolicyDeps } from './runner.js'
import type { SolanaPanelSubmissions, SolanaRunResult } from './solana-submissions.js'

type Deps = PanelPolicyDeps & { solana: SolanaPanelSubmissions }
type Watch = { key: string; runs: number; nextAt: bigint; done: boolean }

/** Solana transport selection stays at this entry; model/routing policy is shared with EVM. */
export class SolanaPanelRunner {
  private readonly seen: Set<Hex>
  private readonly watch = new Map<Hex, Watch>()
  constructor(private readonly d: Deps) { this.seen = new Set(d.solana.ids()) }

  async tick(): Promise<SolanaRunResult[]> {
    const { chain, solana } = this.d
    for (const state of await chain.stateChanges()) this.seen.add(state.id.toLowerCase() as Hex)
    const now = await chain.now(), out: SolanaRunResult[] = []
    for (const id of this.seen) {
      const previous = solana.read(id)
      if (previous?.status === 'pending' || previous?.status === 'broadcasting') {
        try { out.push(await solana.resume(id)) }
        catch (error) { this.d.log?.('error', 'panel submission needs reconciliation', { marketId: id, error: String(error) }) }
        if (solana.read(id)?.status === 'reverted') this.watch.delete(id)
        continue
      }
      const m = await chain.market(id)
      if (m.state === 10) { this.seen.delete(id); this.watch.delete(id); continue } // CP07 RState.Final
      const phase = m.state === RState.EarlyCheck && now < m.earlyStartedAt + m.earlyTtlSecs && now < m.tau ? Phase.EARLY
        : m.state === RState.L2Pending && now < m.l2StartedAt + m.l2DeadlineSecs ? Phase.POST_T : 0
      if (!phase) { this.watch.delete(id); continue }
      const key = watchKey(m)
      if (previous?.status === 'confirmed' && previous.key === key) continue
      let watch = this.watch.get(id)
      if (!watch || watch.key !== key) { watch = { key, runs: 0, nextAt: now, done: false }; this.watch.set(id, watch) }
      if (watch.done || now < watch.nextAt) continue
      try {
        const base = await evaluatePanel(id, this.d, m, phase)
        const result = base.route === 'NotYet' ? { ...base, skipped: 'NOT_YET majority: the market stays in L2Pending' }
          : await solana.submit(key, base, await panelPayload(this.d, m, base))
        out.push(result)
        if (result.confirmed) watch.done = true
        else watch.nextAt = now + (RERUN_FIRST_SECS << BigInt(watch.runs))
      } catch (error) {
        this.d.log?.('error', 'panel run failed', { marketId: id, error: String(error) })
        if (error instanceof RunnerConfigError) watch.done = true
        else watch.nextAt = now + (RERUN_FIRST_SECS << BigInt(watch.runs))
      }
      if (solana.read(id)?.status === 'reverted') this.watch.delete(id)
      watch.runs++
    }
    return out
  }

  async run(pollMs: number, signal: AbortSignal) {
    while (!signal.aborted) {
      try { await this.tick() } catch (error) { this.d.log?.('error', 'tick failed', { error: String(error) }) }
      await sleep(pollMs)
    }
  }
}
