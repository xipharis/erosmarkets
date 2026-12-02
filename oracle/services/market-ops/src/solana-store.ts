import { closeSync, existsSync, fsyncSync, mkdirSync, openSync, readFileSync, renameSync, unlinkSync, writeFileSync } from 'node:fs'
import { dirname } from 'node:path'
import { assertPrivatePath, exclusiveProcessLock, type SolanaTxService, type TxRecord } from '@eros/solana-tx'
import type { AddressesByLookupTableAddress, Instruction } from '@solana/kit'

export type MakerPending = { side: 'buy' | 'sell'; epoch: string; trader: number; tick: number; size: string; cancelIds: number[] }
export type MakerState = { epoch: string; actions: number; cleanupBatches: number; lastActionAt: number;
  quotes: { orderId: number; tick: number; size: string; epoch: string; trader: number; signature: string; operationId?: string }[] }
export type MarketOpsState = {
  binding: string
  pending?: { id: string; action: string; maker?: MakerPending }
  lastFailure?: { id: string; action: string; signature: string }
  lastPerpPromotion?: string
  nextTrader?: number
  maker?: MakerState
}

/** A single local operator owns this state file; the transaction journal fences signed writes. */
export class SolanaOpsStore {
  readonly state: MarketOpsState
  private readonly lock: string
  private readonly release: () => void
  constructor(readonly path: string, binding: string, readonly lookupTables?: AddressesByLookupTableAddress) {
    mkdirSync(dirname(path), { recursive: true, mode: 0o700 })
    this.lock = path + '.lock'
    this.release = exclusiveProcessLock(this.lock + '.sqlite')
    try {
      // Retain the PID marker while an old launcher may still use that fence.
      if (existsSync(this.lock)) {
        const pid = Number(readFileSync(this.lock, 'utf8'))
        if (!Number.isSafeInteger(pid) || pid <= 0) throw new Error('INVALID_OPERATOR_LOCK')
        try { process.kill(pid, 0); throw new Error('OPERATOR_ALREADY_RUNNING') }
        catch (error) { if ((error as NodeJS.ErrnoException).code !== 'ESRCH') throw error }
        unlinkSync(this.lock)
      }
      const fd = openSync(this.lock, 'wx', 0o600)
      try { writeFileSync(fd, String(process.pid)); fsyncSync(fd) } finally { closeSync(fd) }
    } catch (error) { this.release(); throw error }
    try {
      if (existsSync(path)) assertPrivatePath(path, { dir: false })
      this.state = existsSync(path) ? JSON.parse(readFileSync(path, 'utf8')) : { binding }
      if (this.state.binding !== binding) throw new Error('SOLANA_OPERATOR_BINDING_MISMATCH')
    } catch (error) { this.close(); throw error }
  }
  save() {
    const temp = this.path + '.next'
    const fd = openSync(temp, 'w', 0o600)
    try { writeFileSync(fd, JSON.stringify(this.state)); fsyncSync(fd) } finally { closeSync(fd) }
    renameSync(temp, this.path)
    const dir = openSync(dirname(this.path), 'r')
    try { fsyncSync(dir) } finally { closeSync(dir) }
  }
  close() { try { unlinkSync(this.lock) } finally { this.release() } }

  async reconcile(tx: SolanaTxService, finalized?: (record: TxRecord, pending: NonNullable<MarketOpsState['pending']>) => Promise<void>): Promise<TxRecord | undefined> {
    const pending = this.state.pending
    if (!pending) return
    const known = tx.journal.get(pending.id)
    // A crash after reserving the operation but before signing cannot have sent it.
    if (!known) { delete this.state.pending; this.save(); return }
    const record = await tx.resume(pending.id)
    if (record.status === 'finalized') {
      if (record.outcome === 'failed') {
        this.state.lastFailure = { id: pending.id, action: pending.action, signature: record.signature }
      } else {
        if (record.outcome !== 'succeeded' || !record.receipt) throw new Error('SOLANA_FINALIZED_RECEIPT_UNAVAILABLE')
        await finalized?.(record, pending)
      }
      delete this.state.pending
      this.save()
      if (record.outcome === 'failed') console.error(JSON.stringify({ ...this.state.lastFailure, outcome: 'failed' }))
    }
    return record
  }

  async submit(tx: SolanaTxService, id: string, action: string, instructions: readonly Instruction[], maker?: MakerPending) {
    if (this.state.pending) throw new Error('SOLANA_OPERATION_PENDING')
    // A failed id is terminal. Replanning may choose a new id after chain state changes.
    if (tx.journal.get(id)?.outcome === 'failed') return
    this.state.pending = { id, action, ...(maker && { maker }) }
    this.save()
    try { return await tx.submit({ id, instructions, lookupTables: this.lookupTables }) }
    catch (error) {
      // A refusal before W1 durably signed anything has no transaction to
      // reconcile. Once signed, every failure keeps this pending operation.
      if (!tx.journal.get(id)) { delete this.state.pending; this.save() }
      throw error
    }
  }
}
