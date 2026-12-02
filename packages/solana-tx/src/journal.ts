import { createHash, randomUUID } from 'node:crypto';
import { existsSync, mkdirSync, openSync, closeSync } from 'node:fs';
import { dirname } from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import type { SerializedSolanaTransaction } from '@eros/chain/solana';
import type { AddressesByLookupTableAddress } from '@solana/kit';
import type { ConfirmedTransaction } from '@eros/chain';
import { validateBudget } from './budget.js';
import { assertPrivatePath } from './helpers.js';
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
type Control = {
  version: number; identity: JournalIdentity; day: string; legacyDay: string;
  transactions: bigint; feeLamports: bigint; pendingFeeLamports: bigint;
};
const utcDay = (ms = Date.now()) => new Date(ms).toISOString().slice(0, 10);
const pendingFees = (op?: StoredOperation) => op?.attempts.reduce((fee, a) =>
  fee + (a.status !== 'finalized' && a.status !== 'expired' ? a.feeLamports : 0n), 0n) ?? 0n;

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

/** One private database per chain/role; daily reservations and signed history survive restarts. */
export class SolanaTxJournal {
  readonly identity: JournalIdentity;
  readonly budget: SolanaFeeBudget;
  private readonly db: DatabaseSync;
  private readonly leaseMs: number;
  private dataVersion = -1;

  constructor({ path, identity, budget, leaseMs = 30_000 }: {
    path: string; identity: JournalIdentity; budget: SolanaFeeBudget; leaseMs?: number;
  }) {
    validateBudget(budget);
    if (!identity.genesisHash || !identity.role.trim() || !identity.payer || !Number.isSafeInteger(leaseMs) || leaseMs <= 0) {
      throw new Error('A chain, role, fee payer and positive journal lease are required.');
    }
    const directory = dirname(path);
    mkdirSync(directory, { recursive: true, mode: 0o700 });
    assertPrivatePath(directory, { dir: true });
    if (!existsSync(path)) closeSync(openSync(path, 'wx', 0o600));
    assertPrivatePath(path, { dir: false });
    this.identity = { genesisHash: identity.genesisHash, role: identity.role, payer: identity.payer };
    this.budget = { computeUnitMarginBps: budget.computeUnitMarginBps, maxPriorityFeeMicroLamports: budget.maxPriorityFeeMicroLamports,
      maxFeeLamports: budget.maxFeeLamports, totalFeeLamports: budget.totalFeeLamports,
      maxTransactions: budget.maxTransactions, minBalanceLamports: budget.minBalanceLamports };
    this.leaseMs = leaseMs;
    this.db = new DatabaseSync(path, { timeout: 1_000 });
    try {
      this.db.exec(`PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL; BEGIN IMMEDIATE;
        CREATE TABLE IF NOT EXISTS control(id INTEGER PRIMARY KEY CHECK(id=1), body TEXT NOT NULL) STRICT;
        CREATE TABLE IF NOT EXISTS operations(id TEXT PRIMARY KEY, body TEXT NOT NULL, hash TEXT NOT NULL, status TEXT, outcome TEXT) STRICT;
        CREATE TABLE IF NOT EXISTS reservations(signature TEXT PRIMARY KEY, fee TEXT NOT NULL) STRICT;
        CREATE TABLE IF NOT EXISTS leases(scope TEXT PRIMARY KEY, token TEXT NOT NULL, until_ms INTEGER NOT NULL) STRICT;
        CREATE TABLE IF NOT EXISTS cursors(scope TEXT PRIMARY KEY, body TEXT NOT NULL, hash TEXT NOT NULL) STRICT;`);
      const saved = this.db.prepare('SELECT body FROM control WHERE id=1').get();
      const previous = saved && decodeState<Control>(String(saved.body));
      if (previous && (previous.identity.genesisHash !== identity.genesisHash || previous.identity.role !== identity.role ||
          previous.identity.payer !== identity.payer || ![1, 2].includes(previous.version))) {
        throw new Error('Solana journal chain, role, payer or version changed.');
      }
      const migrate = !previous || previous.version === 1, day = utcDay();
      const control: Control = migrate ? { version: 2, identity: this.identity, day, legacyDay: day,
        transactions: 0n, feeLamports: 0n, pendingFeeLamports: 0n } : previous;
      if (migrate) {
        const columns = this.db.prepare('PRAGMA table_info(operations)').all().map(row => row.name);
        for (const column of ['status', 'outcome']) if (!columns.includes(column)) this.db.exec(`ALTER TABLE operations ADD COLUMN ${column} TEXT`);
      }
      this.audit(control, migrate);
      this.db.prepare('INSERT INTO control VALUES(1,?) ON CONFLICT(id) DO UPDATE SET body=excluded.body').run(encodeState(control));
      this.db.exec(`CREATE INDEX IF NOT EXISTS operations_status ON operations(status);
        CREATE INDEX IF NOT EXISTS operations_outcome ON operations(outcome); COMMIT;`);
      this.dataVersion = this.version();
    } catch (error) { try { this.db.exec('ROLLBACK'); } catch {} this.db.close(); throw error; }
  }

  close(): void { if (this.db.isOpen) this.db.close(); }
  get(id: string): TxRecord | undefined { const op = this.operation(id); return op && record(op); }
  list({ outcome }: { outcome?: TxRecord['outcome'] } = {}): TxRecord[] {
    return this.records(outcome === undefined ? '' : 'WHERE outcome=?', outcome === undefined ? [] : [outcome]);
  }

  /** Indexed unfinished operations only; finalized failures never appear here. */
  pending(): TxRecord[] { return this.records("WHERE status IN ('pending','confirmed')", []); }

  private records(where: string, args: string[]): TxRecord[] {
    this.checkIntegrity();
    return this.db.prepare(`SELECT id,body,hash FROM operations ${where} ORDER BY rowid`).all(...args)
      .map(row => record(this.decodeOperation(row)));
  }

  private decodeOperation(row: Record<string, unknown>): StoredOperation {
    const op = decodeState<StoredOperation>(String(row.body));
    if (hashState(op) !== row.hash || op.request.id !== row.id || hashState(op.request) !== op.requestHash) throw new Error('Solana transaction journal integrity failure.');
    return op;
  }

  /** @internal Only the shared service writes operations under a fenced lease. */
  operation(id: string): StoredOperation | undefined {
    const row = this.db.prepare('SELECT id,body,hash FROM operations WHERE id=?').get(id);
    return row && this.decodeOperation(row);
  }

  reserved(): { transactions: bigint; feeLamports: bigint } {
    this.checkIntegrity();
    const control = this.control();
    return control.day === utcDay() ? { transactions: control.transactions, feeLamports: control.feeLamports } :
      { transactions: 0n, feeLamports: 0n };
  }

  private control(): Control { return decodeState<Control>(String(this.db.prepare('SELECT body FROM control WHERE id=1').get()!.body)); }
  private version(): number { return Number(this.db.prepare('PRAGMA data_version').get()!.data_version); }

  // Audit once at open, and after writes by another SQLite connection. Normal
  // builds read only the control row; external edits cannot silently reset it.
  private checkIntegrity(): void {
    const version = this.version();
    if (version === this.dataVersion) return;
    this.db.exec('BEGIN IMMEDIATE');
    try { this.audit(this.control()); this.db.exec('COMMIT'); this.dataVersion = version; }
    catch (error) { this.db.exec('ROLLBACK'); throw error; }
  }

  private audit(control: Control, migrate = false): void {
    const rows = this.db.prepare('SELECT signature,fee FROM reservations').all();
    const reservations = new Map(rows.map(row => [String(row.signature), String(row.fee)]));
    let transactions = 0n, feeLamports = 0n, pendingFeeLamports = 0n;
    for (const row of this.db.prepare('SELECT * FROM operations').iterate()) {
      const op = this.decodeOperation(row);
      if (migrate) this.db.prepare('UPDATE operations SET status=?,outcome=? WHERE id=?').run(op.status, op.outcome ?? null, op.request.id);
      else if (row.status !== op.status || row.outcome !== (op.outcome ?? null)) throw new Error('Solana transaction journal integrity failure.');
      pendingFeeLamports += pendingFees(op);
      for (const attempt of op.attempts) {
        const signature = attempt.transaction.signature;
        if (reservations.get(signature) !== attempt.feeLamports.toString()) throw new Error('Solana fee reservation journal integrity failure.');
        reservations.delete(signature);
        if ((attempt.signedAtMs === undefined ? control.legacyDay : utcDay(attempt.signedAtMs)) === control.day) {
          transactions++; feeLamports += attempt.feeLamports;
        }
      }
    }
    if (reservations.size || !migrate && (transactions !== control.transactions || feeLamports !== control.feeLamports ||
        pendingFeeLamports !== control.pendingFeeLamports)) throw new Error('Solana fee reservation journal integrity failure.');
    if (migrate) Object.assign(control, { transactions, feeLamports, pendingFeeLamports });
  }

  /** Fees that may still be charged, for the balance check before another signature. */
  pendingFeeLamports(): bigint {
    this.checkIntegrity();
    return this.control().pendingFeeLamports;
  }

  /** @internal Reservation and signed wire are one durable commit, before broadcast. */
  save(op: StoredOperation, lease: JournalLease, newAttempt?: StoredAttempt): void {
    this.checkIntegrity();
    this.db.exec('BEGIN IMMEDIATE');
    try {
      lease.assert();
      const old = this.operation(op.request.id);
      const control = this.control();
      if (old && old.requestHash !== op.requestHash) throw new Error('Operation id already binds different instruction bytes.');
      if (newAttempt) {
        newAttempt.signedAtMs ??= Date.now();
        const day = utcDay(newAttempt.signedAtMs);
        if (control.day !== day) Object.assign(control, { day, transactions: 0n, feeLamports: 0n });
        if (control.transactions + 1n > this.budget.maxTransactions ||
            control.feeLamports + newAttempt.feeLamports > this.budget.totalFeeLamports ||
            newAttempt.feeLamports > this.budget.maxFeeLamports) throw new Error('Solana fee budget exhausted.');
        this.db.prepare('INSERT INTO reservations VALUES(?,?)').run(newAttempt.transaction.signature, newAttempt.feeLamports.toString());
        control.transactions++; control.feeLamports += newAttempt.feeLamports;
      }
      for (let i = 0; i < (old?.attempts.length ?? 0); i++) {
        const previous = old!.attempts[i], attempt = op.attempts[i];
        if (attempt.feeLamports === previous.feeLamports) continue;
        if (attempt.feeLamports < 0n || attempt.feeLamports > previous.feeLamports) throw new Error('Solana fee reservation cannot increase after signing.');
        this.db.prepare('UPDATE reservations SET fee=? WHERE signature=?').run(attempt.feeLamports.toString(), previous.transaction.signature);
        if ((attempt.signedAtMs === undefined ? control.legacyDay : utcDay(attempt.signedAtMs)) === control.day) {
          control.feeLamports += attempt.feeLamports - previous.feeLamports;
        }
      }
      control.pendingFeeLamports += pendingFees(op) - pendingFees(old);
      const body = encodeState(op);
      this.db.prepare(`INSERT INTO operations(id,body,hash,status,outcome) VALUES(?,?,?,?,?) ON CONFLICT(id)
        DO UPDATE SET body=excluded.body,hash=excluded.hash,status=excluded.status,outcome=excluded.outcome`)
        .run(op.request.id, body, hashState(op), op.status, op.outcome ?? null);
      this.db.prepare('UPDATE control SET body=? WHERE id=1').run(encodeState(control));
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
