import { signature, type Address } from '@solana/kit';
import { DatabaseSync } from 'node:sqlite';
import type { SolanaChain } from '@eros/chain/solana';
import { SolanaTxJournal } from './journal.js';
import type { EventCursor, IdempotentEventProcessor, SolanaRpc } from './types.js';

/** Finalized pages, oldest-first delivery, and an explicit at-least-once contract. */
export class ProgramEventScanner {
  private readonly scope: string;
  private readonly pageSize: number;
  private readonly fetchConcurrency: number;
  constructor(private readonly options: {
    rpc: SolanaRpc; chain: SolanaChain; journal: SolanaTxJournal; programAddress: Address; consumer: string;
    pageSize?: number; initialCursor?: EventCursor; startSlot?: bigint;
    /** Receipts fetched ahead of delivery (default 1). Delivery, cursor saves and failure handling stay in listing
     * order, so this only overlaps RPC latency; it suits a long back-fill (the CP11 indexer). */
    fetchConcurrency?: number;
  }) {
    this.pageSize = options.pageSize ?? 1_000;
    this.fetchConcurrency = options.fetchConcurrency ?? 1;
    if (!Number.isSafeInteger(this.fetchConcurrency) || this.fetchConcurrency < 1 || this.fetchConcurrency > 64) {
      throw new Error('Scanner fetch concurrency must be 1..64.');
    }
    if (!options.consumer.trim() || !Number.isSafeInteger(this.pageSize) || this.pageSize < 1 || this.pageSize > 1_000) {
      throw new Error('Scanner consumer and a valid RPC page size (1..1000) are required.');
    }
    this.scope = JSON.stringify([options.journal.identity.genesisHash, options.programAddress, options.consumer]);
    if (!options.journal.cursor(this.scope) && !options.initialCursor && options.startSlot === undefined) {
      throw new Error('A new event scanner requires a known initial cursor or program deployment slot.');
    }
  }

  cursor(): EventCursor | undefined { return this.options.journal.cursor(this.scope) ?? this.options.initialCursor; }

  /** The finalized slot through which every program transaction has been processed (saved after a complete scan;
   * stored as a cursor row with no signature under its own scope). A quiet program never moves its signature
   * cursor, so pruning would otherwise look like lost history. */
  scannedThrough(): bigint | undefined { return this.options.journal.cursor(`${this.scope}:through`)?.slot; }

  async scan(process: IdempotentEventProcessor): Promise<{ transactions: number; events: number; cursor?: EventCursor }> {
    const { rpc, chain, journal, programAddress } = this.options;
    return journal.withLease(`scanner:${this.scope}`, async lease => {
      if (await rpc.getGenesisHash().send() !== journal.identity.genesisHash) throw new Error('Scanner RPC genesis changed.');
      const cursor = this.cursor();
      const startSlot = cursor?.slot ?? this.options.startSlot!;
      // Everything at or before `through` was processed by an earlier complete scan, so only later history is needed.
      const through = this.scannedThrough();
      const covered = through !== undefined && through >= startSlot;
      const needed = covered ? through + 1n : startSlot;
      // Read before listing: every finalized program transaction at or before this slot is in the listing below.
      const finalized = await rpc.getSlot({ commitment: 'finalized' }).send();
      const [firstBlock, ledgerSlot] = await Promise.all([rpc.getFirstAvailableBlock().send(), rpc.minimumLedgerSlot().send()]);
      if (firstBlock > needed || ledgerSlot > needed) throw new Error('Scanner history has been pruned before its durable cursor.');
      // Empty-filename SQLite databases spill to a temporary file. Only one RPC
      // page plus SQLite's page cache stays in memory, however old the cursor is.
      const rows = new DatabaseSync('');
      try {
        rows.exec('PRAGMA temp_store=FILE; CREATE TABLE scan(signature TEXT UNIQUE, slot TEXT NOT NULL, failed INTEGER NOT NULL) STRICT');
        const append = rows.prepare('INSERT OR IGNORE INTO scan VALUES(?,?,?)');
        let before: string | undefined, reached = false, boundary = false;
        let previousSlot: bigint | undefined;
        for (;;) {
          const page = await rpc.getSignaturesForAddress(programAddress, {
            commitment: 'finalized', limit: this.pageSize, ...(before && { before: signature(before) }),
          }).send();
          lease.assert();
          rows.exec('BEGIN');
          for (const row of page) {
            if (previousSlot !== undefined && row.slot > previousSlot) throw new Error('Scanner RPC page is not newest-first.');
            previousSlot = row.slot;
            if (row.signature === cursor?.signature) {
              if (row.slot !== cursor.slot) throw new Error('Scanner cursor signature changed slots.');
              reached = true; break;
            }
            if (row.slot < startSlot) { reached = !cursor; boundary = true; break; }
            if (covered && row.slot <= through) { reached = true; break; }
            append.run(row.signature, row.slot.toString(), row.err ? 1 : 0);
          }
          rows.exec('COMMIT');
          if (reached || boundary || page.length < this.pageSize) break;
          const next = page[page.length - 1].signature;
          if (next === before) throw new Error('Scanner RPC pagination did not advance.');
          before = next;
        }
        // With the mark covering the cursor, an exhausted listing is complete: the pruning check above proved that
        // all history after the mark is still available.
        if (cursor && !reached && !covered) throw new Error('Scanner cannot find its durable cursor in finalized history.');
        let transactions = 0, events = 0;
        // Finish discovering the boundary before running a side effect: a pruned
        // cursor never silently converts a partial page into complete history.
        // Receipts are requested up to `fetchConcurrency` ahead and consumed strictly in listing order. A request
        // whose turn never comes (an earlier failure ends the scan) is abandoned with its error swallowed.
        type Listed = { signature: string; slot: bigint; failed: boolean };
        const listed = rows.prepare('SELECT signature,slot,failed FROM scan ORDER BY rowid DESC').iterate();
        const ahead: { row: Listed; receipt?: Promise<Awaited<ReturnType<typeof chain.receiptAt>>> }[] = [];
        // Never called again once done: node:sqlite on Node 25 restarts a finished iterator (Node 24 stays done).
        let exhausted = false;
        const fill = () => {
          while (!exhausted && ahead.length < this.fetchConcurrency) {
            const next = listed.next();
            if (next.done) { exhausted = true; return; }
            const row = { signature: String(next.value.signature), slot: BigInt(String(next.value.slot)), failed: !!next.value.failed };
            const receipt = row.failed ? undefined : chain.receiptAt(row.signature, 'finalized');
            receipt?.catch(() => undefined);
            ahead.push({ row, receipt });
          }
        };
        for (fill(); ahead.length; fill()) {
          const { row, receipt: pending } = ahead.shift()!;
          lease.assert();
          if (!row.failed) {
            const receipt = await pending;
            if (!receipt || receipt.block !== row.slot) throw new Error('Finalized event transaction is missing or changed slots.');
            const delivery = receipt.events.flatMap((event, index) => event.programAddress === programAddress ?
              [{ id: `${row.signature}:${index}`, index, event }] : []);
            // The processor must durably deduplicate these ids before returning.
            // A crash here deliberately leaves the cursor unchanged for replay.
            if (delivery.length) {
              lease.assert();
              await process({ signature: row.signature, slot: row.slot, receipt, events: delivery });
              events += delivery.length;
            }
          }
          journal.saveCursor(this.scope, { signature: row.signature, slot: row.slot }, lease);
          transactions++;
        }
        // Saved only after every listed transaction was processed: a crash above leaves the old mark for replay.
        if (finalized > (through ?? -1n)) journal.saveCursor(`${this.scope}:through`, { signature: '', slot: finalized }, lease);
        return { transactions, events, cursor: this.cursor() };
      } finally { rows.close(); }
    });
  }
}
