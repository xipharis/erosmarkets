import { hexToBytes, type Hex } from 'viem'
import type { MessagePartialSigner } from '@solana/kit'
import type { PanelResult } from '@eros-oracle/oracle-sdk'
import { panelResultInstructions } from '@eros-oracle/oracle-sdk/solana/signing'
import * as oracle from '@eros/solana-clients/oracle'
import { buildUrl } from '@eros-oracle/feedspec'
import type { ProgramEventScanner } from '@eros/solana-tx'
import { SolanaRegistry, bytesToHex } from '../../local-integration/src/solana-registry.js'
import { SolanaServiceStore } from '../../local-integration/src/solana-store.js'

/** Durable watched-market set means a crash after cursor advancement never loses a panel market. */
export function solanaPanelChain(registry: SolanaRegistry, scanner: ProgramEventScanner, state: { path: string; scope: string }) {
  const watched = new SolanaServiceStore<{ id: Hex; to: number }>(state.path, state.scope)
  return {
    now: () => registry.now(),
    async stateChanges() {
      await scanner.scan(async delivery => {
        for (const { event } of delivery.events) if (event.programAddress === oracle.EROS_ORACLE_PROGRAM_ADDRESS && event.name === 'StateChanged') {
          const id = bytesToHex(event.data.marketId as Uint8Array)
          const to = Number(event.data.to)
          if (to === 10) watched.delete(id) // CP07 RState.Final
          else watched.set(id, { id, to })
        }
      })
      return watched.entries().map(([, value]) => value)
    },
    async market(id: Hex) {
      const [r, c] = await Promise.all([registry.resolution(id), registry.core(id)])
      if (r.state === 10) watched.delete(id)
      return { state: r.state, attempts: r.attempts, trustSetId: r.trustSetId, l2StartedAt: r.l2StartedAt, earlyStartedAt: r.earlyStartedAt,
        tau: c.tau, hasFeed: c.hasFeed, gateHash: bytesToHex(c.gateHash), l2DeadlineSecs: BigInt(c.l2DeadlineSecs), earlyTtlSecs: BigInt(c.earlyTtlSecs) }
    },
    async aiConfig(id: Hex) {
      const { ai } = await registry.core(id)
      return { modelIdHashes: ai.modelIdHashes.map(bytesToHex), promptHash: bytesToHex(ai.promptHash), calibratorHash: bytesToHex(ai.calibratorHash),
        categoryId: bytesToHex(ai.categoryId), highConfBps: ai.highConfBps }
    },
    async text(id: Hex) { const { question, rules } = await registry.text(id); return { question, rules } },
    async l1Url(id: Hex) { return buildUrl((await registry.text(id)).feed) },
    async allowList(id: Hex) { return (await registry.text(id)).allowList },
    async activeTrustSetId() { return (await registry.config()).activeTrustSetId },
    async categoryValidated(id: Hex, gateHash: Hex) {
      const key = (await oracle.findCategoryPda({ categoryId: hexToBytes(id) }))[0]
      const c = await registry.account(key, oracle.getCategoryDecoder(), oracle.CATEGORY_DISCRIMINATOR)
      return c.validated && bytesToHex(c.gateHash) === gateHash
    },
  }
}

export async function solanaPanelInstructions(registry: SolanaRegistry, attestor: MessagePartialSigner, result: PanelResult, uri: string) {
  const [config, trust] = await Promise.all([registry.config(), registry.trustSet(result.trustSetId)])
  if (trust.attestorRevoked || trust.cfg.runnerAttestor !== attestor.address) throw new Error('Solana panel attestor does not match the pinned unrevoked trust set')
  return panelResultInstructions(attestor, { programAddress: oracle.EROS_ORACLE_PROGRAM_ADDRESS, clusterTag: config.clusterTag }, {
    marketId: hexToBytes(result.marketId), phase: result.phase, attempt: result.attempt, labels: Uint8Array.from(result.labels), calibratedBps: [...result.calibratedBps],
    evidenceHash: hexToBytes(result.evidenceHash), evidenceUriHash: hexToBytes(result.evidenceURIHash), gateHash: hexToBytes(result.gateHash), flags: result.flags,
    trustSetId: result.trustSetId, deadline: result.deadline,
  }, uri, await registry.panelAccounts(result.marketId, result.trustSetId))
}
