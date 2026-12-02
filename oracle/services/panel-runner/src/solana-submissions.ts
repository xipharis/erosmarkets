import type { Address, AddressesByLookupTableAddress, Instruction } from '@solana/kit'
import type { PanelResult } from '@eros-oracle/oracle-sdk'
import type { SolanaTxJournal, SolanaTxService, TxRecord } from '@eros/solana-tx'
import type { Hex } from 'viem'
import { SolanaServiceStore } from '../../local-integration/src/solana-store.js'
import type { RunResult } from './runner.js'

export type SolanaPanelSubmission = { version: 1; key: string; revision: number; operation: string; status: 'broadcasting' | 'pending' | 'confirmed' | 'reverted';
  transactionStatus?: TxRecord['status']; result: RunResult; payload: Omit<PanelResult, 'deadline'> & { deadline: string } }
const hex = (bytes: unknown) => bytes instanceof Uint8Array || Array.isArray(bytes) ? `0x${Buffer.from(bytes as Uint8Array).toString('hex')}` : ''

export function panelCompletion(record: TxRecord, program: Address, result: Pick<RunResult, 'id' | 'phase' | 'evidenceHash'>): 'pending' | 'reverted' | 'confirmed' {
  if (record.status !== 'finalized') return 'pending'
  if (record.outcome === 'failed') return 'reverted'
  if (record.outcome !== 'succeeded' || !record.receipt) throw new Error('Finalized panel submission has no successful receipt')
  const matching = record.receipt.events.some(e => e.programAddress === program && e.name === 'PanelResultAccepted'
    && hex(e.data.marketId) === result.id.toLowerCase() && Number(e.data.phase) === result.phase
    && hex(e.data.evidenceHash) === result.evidenceHash.toLowerCase())
  if (!matching) throw new Error('Finalized panel transaction has no matching PanelResultAccepted event; operator reconciliation required')
  return 'confirmed'
}

/** Model output is durable before W1 signs/sends; restart always resumes the same immutable operation. */
export class SolanaPanelSubmissions {
  private store: SolanaServiceStore<SolanaPanelSubmission>
  constructor(private readonly o: { path: string; scope: string; program: Address; tx: Pick<SolanaTxService, 'submit' | 'resume'>;
    journal: Pick<SolanaTxJournal, 'get'>; now(): Promise<bigint>; lookupTables?: AddressesByLookupTableAddress; instructions(p: PanelResult, uri: string): Promise<readonly Instruction[]> }) {
    this.store = new SolanaServiceStore(o.path, o.scope)
  }
  ids(): Hex[] { return this.store.entries().map(([id]) => id as Hex) }
  read(id: Hex) { return this.store.get(id.toLowerCase()) }
  prepare(key: string, result: RunResult, payload: PanelResult) {
    const prior = this.read(result.id)
    if (prior && prior.key === key && prior.status !== 'reverted') return
    if (prior && ['broadcasting', 'pending'].includes(prior.status)) throw new Error('Previous panel submission must be finalized before preparing another')
    const revision = (prior?.revision ?? 0) + 1
    const operation = `panel:${result.id.toLowerCase()}:${key}:${result.evidenceHash.toLowerCase()}:${revision}`
    this.store.set(result.id.toLowerCase(), { version: 1, key, revision, operation, status: 'broadcasting', result,
      payload: { ...payload, deadline: String(payload.deadline) } })
  }
  async submit(key: string, result: RunResult, payload: PanelResult): Promise<RunResult> {
    this.prepare(key, result, payload)
    return this.resume(result.id)
  }
  async resume(id: Hex): Promise<RunResult> {
    const saved = this.read(id)
    if (!saved) throw new Error('Missing panel submission metadata')
    if (saved.status === 'confirmed') return saved.result
    const existing = this.o.journal.get(saved.operation)
    const expired = await this.o.now() > BigInt(saved.payload.deadline)
    if (expired && !existing) {
      this.store.set(id.toLowerCase(), { ...saved, status: 'reverted' })
      throw new Error('Unsent panel authorization expired; a fresh run will retry')
    }
    const record = existing ? await this.o.tx.resume(saved.operation, { rebuild: !expired }) : await this.o.tx.submit({ id: saved.operation,
      instructions: await this.o.instructions({ ...saved.payload, deadline: BigInt(saved.payload.deadline) }, saved.result.evidenceURI), lookupTables: this.o.lookupTables })
    const status = record.status === 'expired' ? 'reverted' : panelCompletion(record, this.o.program, saved.result)
    const result = { ...saved.result, signature: record.signature, confirmed: status === 'confirmed' }
    this.store.set(id.toLowerCase(), { ...saved, status, transactionStatus: record.status, result })
    if (status === 'reverted') throw new Error('Panel transaction finalized with execution error; a fresh run may retry')
    return result
  }
}
