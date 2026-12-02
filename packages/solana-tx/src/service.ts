import {
  address, getBase64Decoder, getBase64EncodedWireTransaction, isSignerRole, signature,
  type Instruction, type TransactionMessageBytesBase64, type TransactionSigner,
} from '@solana/kit';
import { restoreSolanaTransaction, serializeSolanaTransaction } from '@eros/chain/solana';
import { SolanaTransactionError } from '@eros/solana-clients/errors';
import { MAX_TRANSACTION_COMPUTE_UNITS, priorityFeeQuote, sizeComputeUnits } from './budget.js';
import { hashState, SolanaTxJournal, type JournalLease, type StoredAttempt, type StoredOperation, type StoredRequest } from './journal.js';
import type { SolanaTxRequest, SolanaTxServiceOptions, TxRecord } from './types.js';

function requestBytes(request: SolanaTxRequest): StoredRequest {
  if (!request.id.trim() || !request.instructions.length) throw new Error('An operation id and instructions are required.');
  return { id: request.id, instructions: request.instructions.map(ix => ({ programAddress: ix.programAddress,
    accounts: (ix.accounts ?? []).map(a => ({ address: a.address, role: a.role })), data: Array.from(ix.data ?? []) })),
    ...(request.lookupTables && { lookupTables: Object.fromEntries(Object.entries(request.lookupTables).sort(([a], [b]) => a < b ? -1 : a > b ? 1 : 0)) }) };
}

/** One call does one reconciliation/broadcast step. The caller schedules later steps. */
export class SolanaTxService {
  private readonly options: SolanaTxServiceOptions;
  readonly journal: SolanaTxJournal;
  private readonly signers = new Map<string, TransactionSigner>();

  constructor(options: SolanaTxServiceOptions & { journal: SolanaTxJournal }) {
    this.options = options; this.journal = options.journal;
    if (options.signer.address !== this.journal.identity.payer) throw new Error('Solana fee payer does not match the journal role.');
    for (const signer of [options.signer, ...(options.signers ?? [])]) this.signers.set(signer.address, signer);
  }

  async submit(request: SolanaTxRequest): Promise<TxRecord> {
    const stored = requestBytes(request), requestHash = hashState(stored);
    for (const ix of request.instructions) for (const account of ix.accounts ?? []) {
      if ('signer' in account && account.signer) this.signers.set(account.address, account.signer as TransactionSigner);
    }
    return this.journal.withLease('transactions', async lease => {
      await this.identity(); lease.assert();
      const old = this.journal.operation(request.id);
      if (old) {
        if (old.requestHash !== requestHash) throw new Error('Operation id already binds different instruction bytes.');
        return this.reconcile(old, lease, true);
      }
      const op: StoredOperation = { request: stored, requestHash, status: 'pending', attempts: [] };
      await this.build(op, lease);
      return this.broadcast(op, lease);
    });
  }

  async resume(id: string, { rebuild = true }: { rebuild?: boolean } = {}): Promise<TxRecord> {
    return this.journal.withLease('transactions', async lease => {
      await this.identity(); lease.assert();
      const op = this.journal.operation(id);
      if (!op) throw new Error('Unknown Solana journal operation.');
      return this.reconcile(op, lease, rebuild);
    });
  }

  private async identity(): Promise<void> {
    if (await this.options.rpc.getGenesisHash().send() !== this.journal.identity.genesisHash) {
      throw new Error('Solana RPC genesis does not match the journal.');
    }
  }

  private instructions(stored: StoredRequest): Instruction[] {
    return stored.instructions.map(ix => ({ programAddress: address(ix.programAddress), data: Uint8Array.from(ix.data ?? []),
      accounts: (ix.accounts ?? []).map(a => {
        const meta = { address: address(a.address), role: a.role as 0 | 1 | 2 | 3 };
        if (!isSignerRole(meta.role)) return meta;
        const signer = this.signers.get(a.address);
        if (!signer) throw new Error(`Missing configured Solana transaction signer for ${a.address}.`);
        return { ...meta, signer };
      }) }));
  }

  private async build(op: StoredOperation, lease: JournalLease): Promise<void> {
    const { rpc, chain, signer } = this.options, budget = this.journal.budget;
    const reserved = this.journal.reserved();
    if (reserved.transactions >= budget.maxTransactions) throw new Error('Solana transaction-count budget exhausted.');
    const remaining = budget.totalFeeLamports - reserved.feeLamports;
    const available = remaining < budget.maxFeeLamports ? remaining : budget.maxFeeLamports;
    if (available <= 0n) throw new Error('Solana fee budget exhausted.');
    const instructions = this.instructions(op.request), lookupTables = op.request.lookupTables;
    lease.assert();
    const probe = await chain.buildSimulationTx({ instructions, lookupTables, computeUnitLimit: MAX_TRANSACTION_COMPUTE_UNITS,
      computeUnitPriceMicroLamports: 0n });
    const sim = await rpc.simulateTransaction(getBase64EncodedWireTransaction(probe.transaction), {
      encoding: 'base64', commitment: 'confirmed', sigVerify: false,
    }).send();
    if (sim.value.err) throw new SolanaTransactionError({ error: sim.value.err, logs: sim.value.logs ?? [],
      programAddresses: probe.instructions.map(ix => ix.programAddress) });
    if (sim.value.unitsConsumed === undefined) throw new Error('RPC omitted the simulated compute-unit estimate.');
    const computeUnitLimit = sizeComputeUnits(sim.value.unitsConsumed, budget.computeUnitMarginBps);
    const baseFee = await rpc.getFeeForMessage(getBase64Decoder().decode(probe.transaction.messageBytes) as TransactionMessageBytesBase64,
      { commitment: 'confirmed' }).send();
    if (baseFee.value === null) throw new Error('RPC cannot price the simulated transaction blockhash.');
    const writable = [...new Set(instructions.flatMap(ix => (ix.accounts ?? []).filter(a => (a.role & 1) !== 0).map(a => a.address)))];
    const recent = await rpc.getRecentPrioritizationFees(writable).send();
    const quote = priorityFeeQuote({ recent: recent.map(f => f.prioritizationFee), computeUnitLimit,
      baseFeeLamports: baseFee.value, availableFeeLamports: available, maxPriorityFeeMicroLamports: budget.maxPriorityFeeMicroLamports });
    lease.assert();
    const request = { instructions, lookupTables, computeUnitLimit, computeUnitPriceMicroLamports: quote.microLamports };
    const priced = await chain.buildSimulationTx(request);
    const fee = await rpc.getFeeForMessage(getBase64Decoder().decode(priced.transaction.messageBytes) as TransactionMessageBytesBase64,
      { commitment: 'confirmed' }).send();
    if (fee.value === null || fee.value > available) throw new Error('Final Solana fee quote exceeds the remaining budget.');
    const balance = await rpc.getBalance(signer.address, { commitment: 'finalized' }).send();
    if (balance.value < fee.value + budget.minBalanceLamports + this.journal.pendingFeeLamports()) {
      throw new Error('Solana role balance is below its fee and reserve requirement.');
    }
    // Reserve the full remaining per-message allowance immediately after signing.
    // Broadcast prices the exact signed message before reducing that reservation.
    lease.assert();
    const built = await chain.buildTx(request);
    const signedAtMs = Date.now();
    const attempt: StoredAttempt = { transaction: serializeSolanaTransaction(built), createdSlot: sim.context.slot, signedAtMs,
      computeUnitLimit, computeUnitPriceMicroLamports: quote.microLamports, feeLamports: available, status: 'pending' };
    op.attempts.push(attempt); op.status = 'pending'; delete op.outcome;
    this.journal.save(op, lease, attempt);
  }

  private async reconcile(op: StoredOperation, lease: JournalLease, rebuild: boolean): Promise<TxRecord> {
    // An explicitly retired operation must never be resurrected after another
    // immutable publisher packet has taken its still-unconsumed sequence.
    if (op.status === 'finalized' || op.status === 'expired') return this.journal.get(op.request.id)!;
    const { rpc, chain } = this.options;
    let observed = false, confirmed = false;
    for (let offset = 0; offset < op.attempts.length; offset += 256) {
      const group = op.attempts.slice(offset, offset + 256);
      const statuses = await rpc.getSignatureStatuses(group.map(a => signature(a.transaction.signature)), { searchTransactionHistory: true }).send();
      if (statuses.value.length !== group.length) throw new Error('Incomplete historical signature response.');
      for (let index = 0; index < group.length; index++) {
        const attempt = group[index], status = statuses.value[index];
        const raw = await rpc.getTransaction(signature(attempt.transaction.signature), {
          commitment: 'finalized', encoding: 'json', maxSupportedTransactionVersion: 0,
        }).send();
        lease.assert();
        if (raw?.meta || status?.confirmationStatus === 'finalized') {
          // A successful status alone cannot supply the required event receipt.
          if (!raw?.meta && !status?.err) { observed = true; confirmed = true; continue; }
          attempt.status = 'finalized';
          attempt.outcome = (raw?.meta?.err ?? status?.err) ? 'failed' : 'succeeded';
          attempt.error = raw?.meta?.err ?? status?.err ?? undefined;
          op.status = 'finalized'; op.outcome = attempt.outcome; op.winningAttempt = offset + index;
          if (attempt.outcome === 'succeeded') op.receipt = await chain.decodeReceipt(attempt.transaction.signature, raw!);
          this.journal.save(op, lease);
          return this.journal.get(op.request.id)!;
        }
        if (status) {
          observed = true; attempt.observedSlot = status.slot;
          if (status.confirmationStatus === 'confirmed') { confirmed = true; attempt.status = 'confirmed'; op.status = 'confirmed'; }
        }
      }
    }
    this.journal.save(op, lease);
    const height = await rpc.getBlockHeight({ commitment: 'finalized' }).send();
    const latest = op.attempts[op.attempts.length - 1];
    if (observed) {
      // Processed is not confirmation: retain and rebroadcast the same wire
      // while it is valid. Any observed signature still forbids rebuilding.
      if (!confirmed && height <= BigInt(latest.transaction.lastValidBlockHeight)) return this.broadcast(op, lease);
      return this.journal.get(op.request.id)!;
    }
    if (height <= BigInt(latest.transaction.lastValidBlockHeight)) return this.broadcast(op, lease);

    // A null history result is not evidence of absence if the provider has
    // already pruned the slot at which a signed attempt was created.
    const [firstBlock, ledgerSlot, finalizedSlot] = await Promise.all([
      rpc.getFirstAvailableBlock().send(), rpc.minimumLedgerSlot().send(), rpc.getSlot({ commitment: 'finalized' }).send(),
    ]);
    for (const attempt of op.attempts) {
      if (height <= BigInt(attempt.transaction.lastValidBlockHeight) || firstBlock > attempt.createdSlot || ledgerSlot > attempt.createdSlot ||
          (attempt.observedSlot !== undefined && finalizedSlot <= attempt.observedSlot)) {
        throw new Error('Historical RPC retention or finality cannot prove the previous Solana attempt absent.');
      }
    }
    // Recheck after observing the finalized expiration height, closing the race
    // where the preceding status read preceded a transaction's finalization.
    for (const attempt of op.attempts) {
      const status = await rpc.getSignatureStatuses([signature(attempt.transaction.signature)], { searchTransactionHistory: true }).send();
      if (status.value.length !== 1) throw new Error('Incomplete historical signature response.');
      const receipt = await rpc.getTransaction(signature(attempt.transaction.signature), {
        commitment: 'finalized', encoding: 'json', maxSupportedTransactionVersion: 0,
      }).send();
      if (status.value[0] || receipt) return this.journal.get(op.request.id)!;
    }
    const retained = await Promise.all([rpc.getFirstAvailableBlock().send(), rpc.minimumLedgerSlot().send()]);
    if (op.attempts.some(attempt => retained.some(first => first > attempt.createdSlot))) {
      throw new Error('Historical RPC retention changed during the Solana expiration check.');
    }
    for (const attempt of op.attempts) { attempt.status = 'expired'; attempt.outcome = 'expired'; }
    op.status = rebuild ? 'pending' : 'expired';
    if (!rebuild) op.outcome = 'expired';
    this.journal.save(op, lease);
    if (!rebuild) return this.journal.get(op.request.id)!;
    await this.build(op, lease);
    return this.broadcast(op, lease);
  }

  private async broadcast(op: StoredOperation, lease: JournalLease): Promise<TxRecord> {
    lease.assert();
    const attempt = op.attempts[op.attempts.length - 1];
    try {
      const built = restoreSolanaTransaction(attempt.transaction), { rpc, signer } = this.options;
      const fee = await rpc.getFeeForMessage(getBase64Decoder().decode(built.transaction.messageBytes) as TransactionMessageBytesBase64,
        { commitment: 'confirmed' }).send();
      if (fee.value === null || fee.value > attempt.feeLamports) throw new Error('Final signed Solana fee quote exceeds its reservation.');
      const balance = await rpc.getBalance(signer.address, { commitment: 'finalized' }).send();
      if (balance.value < fee.value + this.journal.budget.minBalanceLamports + this.journal.pendingFeeLamports() - attempt.feeLamports) {
        throw new Error('Solana role balance is below its fee and reserve requirement.');
      }
      attempt.feeLamports = fee.value;
      this.journal.save(op, lease);
      await this.options.chain.send(built);
      delete attempt.error;
    } catch (error) {
      // A timeout or rejected HTTP response says nothing about whether the
      // validator accepted the signed bytes. Keep them pending and immutable.
      attempt.error = { message: error instanceof Error ? error.message : String(error) };
    }
    this.journal.save(op, lease);
    return this.journal.get(op.request.id)!;
  }
}
