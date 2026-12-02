import { createHash, randomUUID } from 'node:crypto';
import { existsSync, lstatSync, mkdirSync, openSync, closeSync } from 'node:fs';
import { dirname } from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import type { SerializedSolanaTransaction } from '@eros/chain/solana';
import type { AddressesByLookupTableAddress } from '@solana/kit';
import type { ConfirmedTransaction } from '@eros/chain';
import { validateBudget } from './budget.js';
import type { EventCursor, JournalIdentity, SolanaFeeBudget, TxAttempt, TxRecord, TxStatus } from './types.js';

export type StoredRequest = {
  id: string;
  instructions: SerializedSolanaTransaction['instructions'];
  lookupTables?: AddressesByLookupTableAddress;
};
export type StoredAttempt = Omit<TxAttempt, 'wire' | 'signature' | 'lastValidBlockHeight'> & {
  transaction: SerializedSolanaTransaction;
  observedSlot?: bigint;
};
export type StoredOperation = {
  request: StoredRequest;
  requestHash: string;
  status: TxStatus;
  outcome?: TxRecord['outcome'];
  attempts: StoredAttempt[];
  receipt?: ConfirmedTransaction;
  winningAttempt?: number;
};
export type JournalLease = { assert(): void };

export function encodeState(value: unknown): string {
  return JSON.stringify(value, (_key, v) => typeof v === 'bigint' ? { $bigint: v.toString() } :
    v instanceof Uint8Array ? { $bytes: Buffer.from(v).toString('base64') } : v);
}
function decodeState<T>(value: string): T {
  return JSON.parse(value, (_key, v) => v && typeof v === 'object' && Object.keys(v).length === 1 ?
    typeof v.$bigint === 'string' ? BigInt(v.$bigint) : typeof v.$bytes === 'string' ? Uint8Array.from(Buffer.from(v.$bytes, 'base64')) : v : v);
}
export const hashState = (value: unknown) => createHash('sha256').update(encodeState(value)).digest('hex');

function record(op: StoredOperation): TxRecord {
  const a = op.attempts[op.winningAttempt ?? op.attempts.length - 1];
  if (!a) throw new Error('Transaction journal has an operation without an attempt.');
  return { id: op.request.id, requestHash: op.requestHash, status: op.status, outcome: op.outcome,
    signature: a.transaction.signature, wire: a.transaction.wire, lastValidBlockHeight: BigInt(a.transaction.lastValidBlockHeight),
    attempts: op.attempts.map(({ transaction, observedSlot: _observedSlot, ...attempt }) => ({ ...attempt,
      signature: transaction.signature, wire: transaction.wire, lastValidBlockHeight: BigInt(transaction.lastValidBlockHeight) })),
    ...(op.receipt && { receipt: op.receipt }) };
}

/** One private database per chain/role; budgets and all signed attempts survive restarts. */
export class SolanaTxJournal {
  readonly identity: JournalIdentity;
  readonly budget: SolanaFeeBudget;
  private readonly db: DatabaseSync;
  private readonly leaseMs: number;

  constructor({ path, identity, budget, leaseMs = 30_000 }: {
    path: string; identity: JournalIdentity; budget: SolanaFeeBudget; leaseMs?: number;
  }) {
    validateBudget(budget);
    if (!identity.genesisHash || !identity.role.trim() || !identity.payer || !Number.isSafeInteger(leaseMs) || leaseMs <= 0) {
      throw new Error('A chain, role, fee payer and positive journal lease are required.');
    }
    const directory = dirname(path);
    mkdirSync(directory, { recursive: true, mode: 0o700 });
    const dir = lstatSync(directory);
    if (!dir.isDirectory() || dir.isSymbolicLink() || (dir.mode & 0o077) !== 0 || dir.uid !== process.getuid?.()) {
      throw new Error('The Solana journal directory must be private and owner-controlled.');
    }
    if (!existsSync(path)) closeSync(openSync(path, 'wx', 0o600));
    const file = lstatSync(path);
    if (!file.isFile() || file.isSymbolicLink() || (file.mode & 0o077) !== 0 || file.uid !== process.getuid?.()) {
      throw new Error('The Solana journal must be a private, owner-controlled regular file.');
    }
    this.identity = { genesisHash: identity.genesisHash, role: identity.role, payer: identity.payer };
    this.budget = { computeUnitMarginBps: budget.computeUnitMarginBps, maxPriorityFeeMicroLamports: budget.maxPriorityFeeMicroLamports,
      maxFeeLamports: budget.maxFeeLamports, totalFeeLamports: budget.totalFeeLamports,
      maxTransactions: budget.maxTransactions, minBalanceLamports: budget.minBalanceLamports };
    this.leaseMs = leaseMs;
    this.db = new DatabaseSync(path, { timeout: 1_000 });
    try {
      this.db.exec(`PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL;
        CREATE TABLE IF NOT EXISTS control(id INTEGER PRIMARY KEY CHECK(id=1), body TEXT NOT NULL) STRICT;
        CREATE TABLE IF NOT EXISTS operations(id TEXT PRIMARY KEY, body TEXT NOT NULL, hash TEXT NOT NULL) STRICT;
        CREATE TABLE IF NOT EXISTS reservations(signature TEXT PRIMARY KEY, fee TEXT NOT NULL) STRICT;
        CREATE TABLE IF NOT EXISTS leases(scope TEXT PRIMARY KEY, token TEXT NOT NULL, until_ms INTEGER NOT NULL) STRICT;
        CREATE TABLE IF NOT EXISTS cursors(scope TEXT PRIMARY KEY, body TEXT NOT NULL, hash TEXT NOT NULL) STRICT;`);
      const binding = encodeState({ version: 1, identity: this.identity, budget: this.budget });
      this.db.prepare('INSERT OR IGNORE INTO control VALUES(1,?)').run(binding);
      if (this.db.prepare('SELECT body FROM control WHERE id=1').get()?.body !== binding) {
        throw new Error('Solana journal chain, role, payer or fee budget changed.');
      }
    } catch (error) { this.db.close(); throw error; }
  }

  close(): void { if (this.db.isOpen) this.db.close(); }
  get(id: string): TxRecord | undefined { const op = this.operation(id); return op && record(op); }
  list(): TxRecord[] { return this.db.prepare('SELECT id FROM operations ORDER BY rowid').all().map(row => this.get(String(row.id))!); }

  /** @internal Only the shared service writes operations under a fenced lease. */
  operation(id: string): StoredOperation | undefined {
    const row = this.db.prepare('SELECT body,hash FROM operations WHERE id=?').get(id);
    if (!row) return undefined;
    const op = decodeState<StoredOperation>(String(row.body));
    if (hashState(op) !== row.hash || op.request.id !== id || hashState(op.request) !== op.requestHash) throw new Error('Solana transaction journal integrity failure.');
    return op;
  }

  reserved(): { transactions: bigint; feeLamports: bigint } {
    const rows = this.db.prepare('SELECT signature,fee FROM reservations').all();
    const reservations = new Map(rows.map(row => [String(row.signature), String(row.fee)]));
    let transactions = 0n, feeLamports = 0n;
    for (const row of this.db.prepare('SELECT id FROM operations').all()) {
      for (const attempt of this.operation(String(row.id))!.attempts) {
        const signature = attempt.transaction.signature;
        if (reservations.get(signature) !== attempt.feeLamports.toString()) throw new Error('Solana fee reservation journal integrity failure.');
        reservations.delete(signature);
        transactions++; feeLamports += attempt.feeLamports;
      }
    }
    if (reservations.size || transactions !== BigInt(rows.length)) throw new Error('Solana fee reservation journal integrity failure.');
    return { transactions, feeLamports };
  }

  /** Fees that may still be charged, for the balance check before another signature. */
  pendingFeeLamports(): bigint {
    let fee = 0n;
    for (const row of this.db.prepare('SELECT id FROM operations').all()) {
      for (const a of this.operation(String(row.id))!.attempts) if (a.status !== 'finalized' && a.status !== 'expired') fee += a.feeLamports;
    }
    return fee;
  }

  /** @internal Reservation and signed wire are one durable commit, before broadcast. */
  save(op: StoredOperation, lease: JournalLease, newAttempt?: StoredAttempt): void {
    this.db.exec('BEGIN IMMEDIATE');
    try {
      lease.assert();
      const old = this.operation(op.request.id);
      if (old && old.requestHash !== op.requestHash) throw new Error('Operation id already binds different instruction bytes.');
      if (newAttempt) {
        const total = this.reserved();
        if (total.transactions + 1n > this.budget.maxTransactions ||
            total.feeLamports + newAttempt.feeLamports > this.budget.totalFeeLamports ||
            newAttempt.feeLamports > this.budget.maxFeeLamports) throw new Error('Solana fee budget exhausted.');
        this.db.prepare('INSERT INTO reservations VALUES(?,?)').run(newAttempt.transaction.signature, newAttempt.feeLamports.toString());
      }
      const body = encodeState(op);
      this.db.prepare('INSERT INTO operations VALUES(?,?,?) ON CONFLICT(id) DO UPDATE SET body=excluded.body,hash=excluded.hash')
        .run(op.request.id, body, hashState(op));
      this.db.exec('COMMIT');
    } catch (error) { this.db.exec('ROLLBACK'); throw error; }
  }

  cursor(scope: string): EventCursor | undefined {
    const row = this.db.prepare('SELECT body,hash FROM cursors WHERE scope=?').get(scope);
    if (!row) return undefined;
    const cursor = decodeState<EventCursor>(String(row.body));
    if (hashState(cursor) !== row.hash) throw new Error('Solana scanner cursor integrity failure.');
    return cursor;
  }

  saveCursor(scope: string, cursor: EventCursor, lease: JournalLease): void {
    this.db.exec('BEGIN IMMEDIATE');
    try {
      lease.assert();
      this.db.prepare('INSERT INTO cursors VALUES(?,?,?) ON CONFLICT(scope) DO UPDATE SET body=excluded.body,hash=excluded.hash')
        .run(scope, encodeState(cursor), hashState(cursor));
      this.db.exec('COMMIT');
    } catch (error) { this.db.exec('ROLLBACK'); throw error; }
  }

  async withLease<T>(scope: string, action: (lease: JournalLease) => Promise<T>): Promise<T> {
    const token = randomUUID(), now = Date.now();
    const claimed = this.db.prepare(`INSERT INTO leases VALUES(?,?,?) ON CONFLICT(scope) DO UPDATE SET token=excluded.token,until_ms=excluded.until_ms
      WHERE leases.until_ms<=?`).run(scope, token, now + this.leaseMs, now);
    if (claimed.changes !== 1) throw new Error('Solana journal already has an active worker for this operation.');
    const lease = { assert: () => {
      const row = this.db.prepare('SELECT token,until_ms FROM leases WHERE scope=?').get(scope);
      if (row?.token !== token || Number(row.until_ms) <= Date.now()) throw new Error('Solana journal lease lost; this worker is fenced.');
    } };
    let renewalFailure: unknown;
    const timer = setInterval(() => {
      try {
        lease.assert();
        if (this.db.prepare('UPDATE leases SET until_ms=? WHERE scope=? AND token=?').run(Date.now() + this.leaseMs, scope, token).changes !== 1) {
          throw new Error('Solana journal lease lost.');
        }
      } catch (error) { renewalFailure = error; clearInterval(timer); }
    }, Math.max(1, Math.floor(this.leaseMs / 3)));
    timer.unref();
    try {
      const result = await action({ assert: () => { if (renewalFailure) throw renewalFailure; lease.assert(); } });
      lease.assert();
      return result;
    } finally {
      clearInterval(timer);
      this.db.prepare('DELETE FROM leases WHERE scope=? AND token=?').run(scope, token);
    }
  }
}
