import { createHash, randomUUID } from 'node:crypto';
import { closeSync, existsSync, mkdirSync, openSync } from 'node:fs';
import { dirname } from 'node:path';
import { hostname } from 'node:os';
import { DatabaseSync } from 'node:sqlite';
import { getAddressEncoder, type AddressesByLookupTableAddress, type MessagePartialSigner } from '@solana/kit';
import { getObservationArgsDecoder, getObservationArgsEncoder, getSubmitObservationInstruction } from '@eros/solana-clients/engine';
import { ed25519Instruction, observationDigest, signObservation } from '@eros-oracle/oracle-sdk/solana/signing';
import { assertPrivatePath, type SolanaTxRequest, type TxRecord } from '@eros/solana-tx';
import { json } from './math.js';
import { sourceTime } from './time.js';
import { observationHex, type PreparedSolanaObservation, type SolanaPublicationBinding } from './solana-publication.js';

export type PublicationRelay = {
  get(id: string): TxRecord | null;
  submit(request: SolanaTxRequest): Promise<TxRecord>;
  resume(id: string, options?: { rebuild?: boolean }): Promise<TxRecord>;
};
export type SourceCheckpoint = { sequence: bigint; observedAt: bigint };
type PacketState = 'prepared' | 'signed' | 'finalized' | 'expired' | 'failed';
export type PublicationPacket = {
  id: string; packet: string; digest: string; signature: string | null;
  sourceMs: string; evidence: string; evidenceHash: string; state: PacketState;
};

/** One source writer per private journal. A dead process can be replaced, but an
 * alive or remote writer cannot lose its lock during an outstanding signer/send.
 * The separate tx journal owns chain retry/finality, not source sequencing. */
export class SolanaPublisherJournal {
  private readonly db: DatabaseSync;
  private readonly owner = randomUUID();
  constructor(path: string, readonly binding: SolanaPublicationBinding) {
    if (path !== ':memory:') {
      mkdirSync(dirname(path), { recursive: true, mode: 0o700 });
      assertPrivatePath(dirname(path), { dir: true });
      if (!existsSync(path)) closeSync(openSync(path, 'wx', 0o600));
      assertPrivatePath(path, { dir: false });
    }
    this.db = new DatabaseSync(path);
    this.db.exec(`PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL; PRAGMA busy_timeout=5000;
      CREATE TABLE IF NOT EXISTS publisher (id INTEGER PRIMARY KEY CHECK(id=1), binding TEXT NOT NULL,
        sequence TEXT, observed_at TEXT, owner TEXT, pid INTEGER, host TEXT);
      CREATE TABLE IF NOT EXISTS packets (id TEXT PRIMARY KEY, packet TEXT NOT NULL, digest TEXT NOT NULL,
        signature TEXT, source_ms TEXT NOT NULL, evidence TEXT NOT NULL, evidence_hash TEXT NOT NULL, state TEXT NOT NULL);
      CREATE UNIQUE INDEX IF NOT EXISTS one_active_packet ON packets ((1)) WHERE state IN ('prepared','signed');`);
    this.db.exec('BEGIN IMMEDIATE');
    try {
      const identity = json({ ...binding, marketId: observationHex(binding.marketId), clusterTag: observationHex(binding.clusterTag),
        sourceId: observationHex(binding.sourceId), sourceRulesHash: observationHex(binding.sourceRulesHash) });
      const row = this.db.prepare('SELECT * FROM publisher WHERE id=1').get() as
        { binding: string; owner: string | null; pid: number; host: string } | undefined;
      if (row && row.binding !== identity) throw new Error('SOLANA_PUBLISHER_JOURNAL_IDENTITY_MISMATCH');
      if (row?.owner) {
        if (row.host !== hostname()) throw new Error('SOLANA_PUBLISHER_REMOTE_WRITER_REQUIRES_RECOVERY');
        try { process.kill(row.pid, 0); throw new Error('SOLANA_PUBLISHER_WRITER_BUSY'); }
        catch (error) { if (!(error && typeof error === 'object' && 'code' in error && error.code === 'ESRCH')) throw error; }
      }
      this.db.prepare('INSERT OR IGNORE INTO publisher(id,binding) VALUES(1,?)').run(identity);
      this.db.prepare('UPDATE publisher SET owner=?,pid=?,host=? WHERE id=1').run(this.owner, process.pid, hostname());
      this.db.exec('COMMIT');
    } catch (error) { this.db.exec('ROLLBACK'); this.db.close(); throw error; }
  }
  private assertWriter() {
    if ((this.db.prepare('SELECT owner FROM publisher WHERE id=1').get() as { owner: string }).owner !== this.owner)
      throw new Error('SOLANA_PUBLISHER_WRITER_FENCED');
  }
  checkpoint(): SourceCheckpoint | null {
    const row = this.db.prepare('SELECT sequence,observed_at FROM publisher WHERE id=1').get() as { sequence: string | null; observed_at: string | null };
    return row.sequence === null ? null : { sequence: BigInt(row.sequence), observedAt: BigInt(row.observed_at!) };
  }
  reconcile(state: SourceCheckpoint) {
    this.assertWriter();
    const saved = this.checkpoint();
    if (!saved) {
      // An explicit chain checkpoint records migration from an existing source;
      // subsequent restarts cannot silently adopt an unknown chain advance.
      this.db.prepare('UPDATE publisher SET sequence=?,observed_at=? WHERE id=1').run(String(state.sequence), String(state.observedAt));
    } else if (saved.sequence !== state.sequence || saved.observedAt !== state.observedAt) throw new Error('SOLANA_SOURCE_HISTORY_MISMATCH');
  }
  records(): PublicationPacket[] {
    return this.db.prepare('SELECT id,packet,digest,signature,source_ms AS sourceMs,evidence,evidence_hash AS evidenceHash,state FROM packets ORDER BY rowid').all() as PublicationPacket[];
  }
  /** CP14 (owner, 2026-12-07, option A): bounded disk. Deletes settled packets (finalized, expired, failed) whose source
   *  time is older than `keepMs`, examining at most the oldest `limit` rows per call. Never the active packet, the latest packet or the latest
   *  finalized packet, which are all a restart reads (with the publisher row, kept). Freed pages are reused, so the file
   *  stops growing rather than shrinking. Returns the number deleted. */
  pruneSettled(keepMs: bigint, nowMs: bigint, limit = 200): number {
    const cutoff = nowMs - keepMs;
    if (keepMs <= 0n || cutoff <= 0n) return 0;
    // Rows are appended in time order, so only the oldest `limit` rows are examined (no full scan of multi-MB rows).
    return Number(this.db.prepare(`DELETE FROM packets WHERE rowid IN (SELECT rowid FROM
      (SELECT rowid, state, source_ms FROM packets ORDER BY rowid LIMIT ?)
      WHERE state IN ('finalized','expired','failed') AND CAST(source_ms AS INTEGER) < ?
        AND rowid <> (SELECT MAX(rowid) FROM packets)
        AND rowid <> COALESCE((SELECT MAX(rowid) FROM packets WHERE state='finalized'), -1))`).run(limit, cutoff).changes);
  }
  active(): PublicationPacket | null {
    return this.db.prepare("SELECT id,packet,digest,signature,source_ms AS sourceMs,evidence,evidence_hash AS evidenceHash,state FROM packets WHERE state IN ('prepared','signed')").get() as PublicationPacket | undefined ?? null;
  }
  latest(): PublicationPacket | null {
    return this.db.prepare('SELECT id,packet,digest,signature,source_ms AS sourceMs,evidence,evidence_hash AS evidenceHash,state FROM packets ORDER BY rowid DESC LIMIT 1').get() as PublicationPacket | undefined ?? null;
  }
  prepare(candidate: PreparedSolanaObservation, digest: Uint8Array): PublicationPacket {
    this.assertWriter();
    const active = this.active();
    if (active) return active;
    const last = this.checkpoint();
    if (!last || candidate.observation.sequence !== last.sequence + 1n || candidate.observation.observedAt < last.observedAt)
      throw new Error('SOLANA_SOURCE_SEQUENCE_OR_TIME_MISMATCH');
    const prior = this.db.prepare("SELECT source_ms FROM packets WHERE state='finalized' ORDER BY rowid DESC LIMIT 1").get();
    if (prior && candidate.sourceMs <= BigInt(String(prior.source_ms))) throw new Error('SOURCE_TIME_NOT_ADVANCED');
    const packet = Buffer.from(getObservationArgsEncoder().encode(candidate.observation)).toString('base64');
    const id = `observation:${createHash('sha256').update(json(this.binding)).digest('hex')}:${observationHex(digest)}`;
    this.db.prepare('INSERT INTO packets VALUES(?,?,?,?,?,?,?,?)').run(id, packet, observationHex(digest), null,
      String(candidate.sourceMs), candidate.evidence, candidate.evidenceHash, 'prepared');
    return this.active()!;
  }
  signed(id: string, signature: Uint8Array) {
    this.assertWriter();
    const encoded = Buffer.from(signature).toString('base64');
    const row = this.active();
    if (row?.id !== id || (row.signature !== null && row.signature !== encoded)) throw new Error('SOLANA_OBSERVATION_SIGNATURE_MISMATCH');
    this.db.prepare("UPDATE packets SET signature=?,state='signed' WHERE id=?").run(encoded, id);
  }
  finish(id: string, state: 'finalized' | 'expired' | 'failed') {
    this.assertWriter();
    const active = this.active();
    if (active?.id !== id) throw new Error('SOLANA_OBSERVATION_ACTIVE_MISMATCH');
    this.db.exec('BEGIN IMMEDIATE');
    try {
      if (state === 'finalized') {
        const obs = getObservationArgsDecoder().decode(Buffer.from(active.packet, 'base64'));
        this.db.prepare('UPDATE publisher SET sequence=?,observed_at=? WHERE id=1').run(String(obs.sequence), String(obs.observedAt));
      }
      this.db.prepare('UPDATE packets SET state=? WHERE id=?').run(state, id);
      this.db.exec('COMMIT');
    } catch (error) { this.db.exec('ROLLBACK'); throw error; }
  }
  close() {
    this.db.prepare('UPDATE publisher SET owner=NULL,pid=NULL,host=NULL WHERE owner=?').run(this.owner);
    this.db.close();
  }
}

export type SolanaPublisherResult = { state: 'pending' | 'confirmed' | 'finalized' | 'expired' | 'failed'; sequence: bigint; signature: string | null };
export class SolanaPublisherPipeline {
  private busy = false;
  constructor(private readonly options: { binding: SolanaPublicationBinding; journal: SolanaPublisherJournal;
    relay: PublicationRelay; signer: MessagePartialSigner; sourceState: () => Promise<SourceCheckpoint>;
    minimumHeadroomMs: bigint; now: () => bigint; lookupTables?: AddressesByLookupTableAddress }) {
    if (options.signer.address !== options.binding.signer) throw new Error('SOLANA_PUBLISHER_SIGNER_IDENTITY_MISMATCH');
    if (options.minimumHeadroomMs <= 0n || options.minimumHeadroomMs > 30000n) throw new Error('BAD_PUBLICATION_HEADROOM');
  }
  async tick(prepare: (sequence: bigint, lastObservedAt: bigint) => Promise<PreparedSolanaObservation>): Promise<SolanaPublisherResult> {
    if (this.busy) throw new Error('SOLANA_PUBLISHER_BUSY');
    this.busy = true;
    try { return await this.step(prepare); } finally { this.busy = false; }
  }
  private async step(prepare: (sequence: bigint, lastObservedAt: bigint) => Promise<PreparedSolanaObservation>): Promise<SolanaPublisherResult> {
    const { binding, journal, relay, signer } = this.options;
    const domain = { programAddress: binding.programAddress, clusterTag: binding.clusterTag };
    let packet = journal.active();
    if (!packet) {
      const state = await this.options.sourceState();
      journal.reconcile(state);
      const prepared = await prepare(state.sequence + 1n, state.observedAt);
      if (observationHex(prepared.observation.marketId) !== observationHex(binding.marketId) ||
        observationHex(prepared.observation.sourceId) !== observationHex(binding.sourceId) ||
        observationHex(prepared.observation.sourceRulesHash) !== observationHex(binding.sourceRulesHash)) throw new Error('SOLANA_OBSERVATION_BINDING_MISMATCH');
      packet = journal.prepare(prepared, await observationDigest(domain, prepared.observation));
    }
    const obs = getObservationArgsDecoder().decode(Buffer.from(packet.packet, 'base64'));
    const digest = await observationDigest(domain, obs);
    if (observationHex(digest) !== packet.digest || createHash('sha256').update(packet.evidence).digest('hex') !== packet.evidenceHash)
      throw new Error('SOLANA_OBSERVATION_JOURNAL_CORRUPT');
    let tx = relay.get(packet.id);
    if (tx) tx = await relay.resume(packet.id, { rebuild: false });
    if (!tx) {
      if (!sourceTime(packet.sourceMs, this.options.now(), null, this.options.minimumHeadroomMs).hasHeadroom) {
        journal.finish(packet.id, 'expired');
        return { state: 'expired', sequence: obs.sequence, signature: null };
      }
      if (!packet.signature) {
        const signed = await signObservation(signer, domain, obs);
        journal.signed(packet.id, signed.signature);
        packet = journal.active()!;
      }
      const signature = Uint8Array.from(Buffer.from(packet.signature!, 'base64'));
      const key = await crypto.subtle.importKey('raw', Uint8Array.from(getAddressEncoder().encode(signer.address)), 'Ed25519', false, ['verify']);
      if (!await crypto.subtle.verify('Ed25519', key, signature, Uint8Array.from(digest))) throw new Error('SOLANA_OBSERVATION_SIGNATURE_MISMATCH');
      // Signer latency cannot turn a pre-sign source checkpoint into permission
      // to submit against another publisher's intervening finalized advance.
      journal.reconcile(await this.options.sourceState());
      if (!sourceTime(packet.sourceMs, this.options.now(), null, this.options.minimumHeadroomMs).hasHeadroom) {
        journal.finish(packet.id, 'expired');
        return { state: 'expired', sequence: obs.sequence, signature: null };
      }
      tx = await relay.submit({ id: packet.id, instructions: [ed25519Instruction([{ signer: signer.address, message: digest, signature }]),
        getSubmitObservationInstruction({ market: binding.market, traders: binding.traders, observations: binding.observations,
          reserve: binding.reserve, eventAuthority: binding.eventAuthority, program: binding.programAddress, obs }, { programAddress: binding.programAddress })],
        ...(this.options.lookupTables && { lookupTables: this.options.lookupTables }) });
    }
    if (tx.status === 'finalized' && tx.outcome === 'succeeded') {
      const matches = tx.receipt?.events.filter(event => event.programAddress === binding.programAddress && event.name === 'ObservationAccepted' &&
        event.data.market === binding.market && event.data.sequence === obs.sequence && event.data.observedAt === obs.observedAt &&
        observationHex(event.data.sourceId as Uint8Array) === observationHex(obs.sourceId) &&
        observationHex(event.data.payloadDigest as Uint8Array) === packet.digest);
      if (matches?.length !== 1) throw new Error('SOLANA_OBSERVATION_ACCEPTANCE_MISMATCH');
      journal.finish(packet.id, 'finalized');
      return { state: 'finalized', sequence: obs.sequence, signature: tx.signature };
    }
    if (tx.status === 'expired' || tx.status === 'finalized' && tx.outcome === 'failed') {
      const state = tx.status === 'expired' ? 'expired' : 'failed';
      journal.finish(packet.id, state);
      return { state, sequence: obs.sequence, signature: tx.signature };
    }
    if (tx.status !== 'pending' && tx.status !== 'confirmed') throw new Error('SOLANA_OBSERVATION_DELIVERY_STATE_MISMATCH');
    return { state: tx.status, sequence: obs.sequence, signature: tx.signature };
  }
}
