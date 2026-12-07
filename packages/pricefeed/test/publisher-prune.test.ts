import assert from 'node:assert/strict';
import { test } from 'node:test';
import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import { generateKeyPairSigner } from '@solana/kit';
import { EROS_ENGINE_PROGRAM_ADDRESS } from '@eros/solana-clients/engine';
import type { SolanaPublicationBinding } from '../src/solana-publication.js';
import { SolanaPublisherJournal } from '../src/solana-pipeline.js';

// Option A (owner, 2026-12-07): the publisher keeps a few hours of settled evidence. A day of history plus the packets a
// restart reads (latest, latest finalized, active); only old settled rows go, and the journal reopens afterwards.
test('pruning keeps what a restart reads and drops only old settled evidence', async () => {
  const k = await Promise.all(Array.from({ length: 6 }, () => generateKeyPairSigner()));
  const b = new Uint8Array(32);
  const binding: SolanaPublicationBinding = { genesisHash: k[1]!.address, programAddress: EROS_ENGINE_PROGRAM_ADDRESS, market: k[2]!.address,
    marketId: b, clusterTag: b, sourceId: b, sourceRulesHash: b, signer: k[0]!.address, traders: k[3]!.address, observations: k[4]!.address,
    reserve: k[5]!.address, eventAuthority: k[1]!.address, scheduledT: 1n, depthNLots: 1n, maxSpreadWad: 1n };
  const dir = mkdtempSync(join(tmpdir(), 'eros-prune-')), path = join(dir, 'observations.sqlite');
  try {
    new SolanaPublisherJournal(path, binding).close();
    const H = 3_600_000, now = 100 * H;
    // rowid order = time order. 1..4 old settled; 5 old finalized but the LAST finalized; 6 old expired but the
    // LATEST row would be 7, so 6 goes; 7 recent active ('signed').
    const rows: [string, number][] = [['finalized', 1], ['expired', 2], ['failed', 3], ['finalized', 4], ['finalized', 5], ['expired', 6], ['signed', 99]];
    const db = new DatabaseSync(path);
    rows.forEach(([state, h], i) => db.prepare('INSERT INTO packets VALUES(?,?,?,?,?,?,?,?)').run(`p${i + 1}`, 'x', 'd', null, String(h * H), 'big evidence', 'h', state));
    db.close();
    const j = new SolanaPublisherJournal(path, binding);
    assert.equal(j.pruneSettled(24n * BigInt(H), BigInt(now), 3), 3, 'bounded: only the oldest `limit` rows are examined');
    assert.equal(j.pruneSettled(24n * BigInt(H), BigInt(now)), 2);
    assert.equal(j.pruneSettled(24n * BigInt(H), BigInt(now)), 0, 'idempotent');
    assert.deepEqual(j.records().map((r) => r.id), ['p5', 'p7'], 'latest finalized and the active (latest) packet stay');
    assert.equal(j.active()?.id, 'p7');
    j.close();
    const reopened = new SolanaPublisherJournal(path, binding);
    assert.equal(reopened.latest()?.id, 'p7'); reopened.close();
  } finally { rmSync(dir, { recursive: true, force: true }); }
});
