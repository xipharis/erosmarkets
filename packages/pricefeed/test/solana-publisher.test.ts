import assert from 'node:assert/strict';
import { test } from 'node:test';
import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { generateKeyPairSigner, getU256Decoder } from '@solana/kit';
import { EROS_ENGINE_PROGRAM_ADDRESS, getObservationArgsDecoder } from '@eros/solana-clients/engine';
import type { TxRecord } from '@eros/solana-tx';
import { prepareSolanaPolymarketObservation, type SolanaPublicationBinding } from '../src/solana-publication.js';
import { SolanaPublisherJournal, SolanaPublisherPipeline, type PublicationRelay } from '../src/solana-pipeline.js';
import { base, body, event, metadata, reviewed } from './publication-fixture.js';
import { rulesHash } from '../src/rules.js';

// Policy arithmetic is already exercised by publication.test.ts. This composed
// workflow checks durable Solana publication across restarts. Only RPC delivery
// is a double here; W1's validator journey supplies the real transport coverage.
test('solana_publisher_restarts_without_duplicate_observation_or_skipped_sequence', async () => {
  const keys = await Promise.all(Array.from({ length: 6 }, () => generateKeyPairSigner()));
  const signer = keys[0]!;
  const bytes = (hex: string) => Uint8Array.from(Buffer.from(hex.slice(2), 'hex'));
  const binding: SolanaPublicationBinding = {
    genesisHash: keys[1]!.address, programAddress: EROS_ENGINE_PROGRAM_ADDRESS,
    market: keys[2]!.address, marketId: bytes(reviewed.marketId), clusterTag: bytes(reviewed.erosRulesHash),
    sourceId: bytes(reviewed.sourceId), sourceRulesHash: bytes(rulesHash(reviewed)), signer: signer.address,
    traders: keys[3]!.address, observations: keys[4]!.address, reserve: keys[5]!.address,
    eventAuthority: keys[1]!.address, scheduledT: BigInt(reviewed.scheduledT),
    depthNLots: BigInt(reviewed.depthNLots), maxSpreadWad: BigInt(reviewed.maxSpreadWad),
  };
  const config = { ...base, destination: null, pricing: { ...base.pricing,
    depthNLots: reviewed.depthNLots, maxSpreadWad: reviewed.maxSpreadWad, impactMethod: 'vwap' as const } };
  let now = 1000100n, sequence = 0n, observedAt = 0n, signed = 0;
  const directory = mkdtempSync(join(tmpdir(), 'eros-solana-publisher-'));
  const path = join(directory, 'publisher.sqlite');
  const transactions = new Map<string, TxRecord>();
  const submitted: bigint[] = [];
  let stage: 'pending' | 'confirmed' | 'finalized' | 'expired' = 'pending';
  let wrongReceipt = false;
  let journal = new SolanaPublisherJournal(path, binding);
  const relay: PublicationRelay = {
    get: id => transactions.get(id) ?? null,
    submit: async request => {
      const obs = getObservationArgsDecoder().decode(request.instructions[1]!.data!.slice(8));
      submitted.push(obs.sequence);
      // 0.59 and 0.61 quotes, six claims per side; the unchanged VWAP is 0.60.
      assert.equal(getU256Decoder().decode(obs.priceWad), 600000000000000000n);
      assert.equal(getU256Decoder().decode(obs.bidDepthLots), 6000n);
      const record: TxRecord = { id: request.id, requestHash: request.id, status: 'pending',
        signature: request.id, wire: '', lastValidBlockHeight: 5n, attempts: [] };
      transactions.set(request.id, record);
      return record;
    },
    resume: async id => {
      const tx = transactions.get(id)!;
      const packet = journal.active()!;
      const obs = getObservationArgsDecoder().decode(Buffer.from(packet.packet, 'base64'));
      tx.status = stage;
      if (stage === 'expired') tx.outcome = 'expired';
      if (stage === 'finalized') {
        tx.outcome = 'succeeded'; sequence = obs.sequence; observedAt = obs.observedAt;
        tx.receipt = { id, block: 7n, raw: null, events: [{ programAddress: binding.programAddress,
          name: 'ObservationAccepted', data: { market: wrongReceipt ? binding.traders : binding.market, sourceId: obs.sourceId,
            sequence, observedAt, payloadDigest: Buffer.from(packet.digest, 'hex') } }] };
      }
      return tx;
    },
  };
  const signing = { ...signer, signMessages: async (...args: Parameters<typeof signer.signMessages>) => {
    signed++; return signer.signMessages(...args);
  } };
  const pipeline = () => new SolanaPublisherPipeline({ binding, journal, relay, signer: signing,
    minimumHeadroomMs: 1000n, now: () => now, sourceState: async () => ({ sequence, observedAt }) });
  const prepare = (seq: bigint, last: bigint) => Promise.resolve(prepareSolanaPolymarketObservation(config, reviewed, binding,
    { bookBody: JSON.stringify({ ...JSON.parse(body), timestamp: (now - 100n).toString() }), metadata, event,
      bookReceivedAtMs: now, metadataReceivedAtMs: now, eventReceivedAtMs: now }, seq, now, 1000n, last));
  const restart = () => { journal.close(); journal = new SolanaPublisherJournal(path, binding); return pipeline(); };
  try {
    assert.throws(() => new SolanaPublisherJournal(path, binding), /WRITER_BUSY/);
    assert.equal((await pipeline().tick(prepare)).state, 'pending');
    const first = journal.active()!;
    stage = 'confirmed';
    assert.equal((await restart().tick(prepare)).state, 'confirmed');
    assert.equal(journal.checkpoint()?.sequence, 0n, 'confirmed does not advance durable source checkpoint');
    assert.equal(journal.active()!.packet, first.packet);
    stage = 'finalized';
    wrongReceipt = true;
    await assert.rejects(restart().tick(prepare), /ACCEPTANCE_MISMATCH/);
    assert.equal(journal.checkpoint()?.sequence, 0n, 'a different market event cannot complete this source');
    wrongReceipt = false;
    assert.equal((await restart().tick(prepare)).state, 'finalized');
    assert.equal(journal.checkpoint()?.sequence, 1n);
    assert.equal(signed, 1, 'restarts reuse the signed observation');
    now += 1000n; stage = 'pending';
    assert.equal((await restart().tick(prepare)).sequence, 2n);
    now += 40000n; stage = 'expired';
    assert.equal((await restart().tick(prepare)).state, 'expired');
    assert.equal(journal.checkpoint()?.sequence, 1n);
    stage = 'pending';
    assert.equal((await restart().tick(prepare)).sequence, 2n, 'a proven absent packet does not burn its source sequence');
    stage = 'finalized';
    assert.equal((await restart().tick(prepare)).state, 'finalized');
    assert.deepEqual(submitted, [1n, 2n, 2n]);
    assert.equal(journal.checkpoint()?.sequence, 2n);
    assert.equal(journal.records().filter(row => row.state === 'finalized').length, 2);
    sequence = 3n;
    await assert.rejects(restart().tick(prepare), /SOURCE_HISTORY_MISMATCH/, 'unknown chain advances fail closed');
  } finally { journal.close(); rmSync(directory, { recursive: true, force: true }); }
});
