import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { mkdtempSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { setTimeout as sleep } from 'node:timers/promises';
import { address, createKeyPairSignerFromBytes, createSolanaRpc, getProgramDerivedAddress, getU256Encoder } from '@solana/kit';
import { createSolanaChain } from '@eros/chain/solana';
import * as engine from '@eros/solana-clients/engine';
import { decodeEngineListing, decodeEngineServiceState } from '@eros/solana-clients/layouts';
import { openSolanaPublisher } from '../src/solana-service.js';
import type { PreparedSolanaObservation } from '../src/solana-publication.js';

/** Called by W1's one private-validator harness. The source book is a hand
 * fixture; signing, journal recovery, simulation, broadcast and acceptance are
 * real. W1 separately kills a sending process and proves blockhash expiry. */
export async function exerciseSolanaPublisherFixture(fixture: {
  rpcUrl: string; genesisHash: string; payer: number[]; indexSigner: number[];
  clusterTag: number[]; market: { market: string };
}) {
  const directory = mkdtempSync(join(tmpdir(), 'eros-cp10-publisher-'));
  const payer = await createKeyPairSignerFromBytes(Uint8Array.from(fixture.payer));
  const signer = await createKeyPairSignerFromBytes(Uint8Array.from(fixture.indexSigner));
  const chain = createSolanaChain({ rpcUrl: fixture.rpcUrl, signer: payer, commitment: 'finalized' });
  const rpc = createSolanaRpc(fixture.rpcUrl), programAddress = engine.EROS_ENGINE_PROGRAM_ADDRESS;
  const market = address(fixture.market.market);
  const readState = async () => (await chain.reads({ address: market, decoder: engine.getMarketAccountDecoder(), expectedOwner: programAddress })).data;
  const first = await readState(), listing = decodeEngineListing(first.engine);
  const before = decodeEngineServiceState(first.engine).sourceLastSequence;
  const binding = { genesisHash: fixture.genesisHash, programAddress, market, marketId: Uint8Array.from(first.marketId),
    clusterTag: Uint8Array.from(fixture.clusterTag), sourceId: listing.indexSourceId, sourceRulesHash: listing.indexRulesHash,
    signer: signer.address, traders: first.traders, observations: first.observations, reserve: first.reserve,
    eventAuthority: (await getProgramDerivedAddress({ programAddress, seeds: ['__event_authority'] }))[0],
    scheduledT: listing.scheduledT, depthNLots: listing.depthNLots, maxSpreadWad: listing.maxSpreadWad };
  let now = 0n;
  const clock = async () => {
    const time = await rpc.getBlockTime(await rpc.getSlot({ commitment: 'confirmed' }).send()).send();
    assert.notEqual(time, null); now = time! * 1000n;
  };
  const options = { rpcUrl: fixture.rpcUrl, stateDirectory: directory, binding, payer, signer, minimumHeadroomMs: 1000n,
    now: () => now, budget: { computeUnitMarginBps: 1000n, maxPriorityFeeMicroLamports: 0n,
      maxFeeLamports: 50000n, totalFeeLamports: 100000n, maxTransactions: 2n, minBalanceLamports: 0n },
    sourceState: async () => { const state = decodeEngineServiceState((await readState()).engine);
      return { sequence: state.sourceLastSequence, observedAt: state.sourceLastObservedAt }; } };
  const prepare = async (sequence: bigint, last: bigint): Promise<PreparedSolanaObservation> => {
    await clock();
    while (now / 1000n <= last) { await sleep(250); await clock(); }
    const wide = getU256Encoder();
    // Ticks 490/510 at equal depth give the exact midpoint 0.5.
    // Each side supplies the listing's unchanged minimum impact quantity.
    const evidence = JSON.stringify({ bidTick: 490, askTick: 510, lots: listing.depthNLots.toString(), sourceMs: now.toString() });
    return { observation: engine.getObservationArgsDecoder().decode(engine.getObservationArgsEncoder().encode({ marketId: binding.marketId,
      sourceId: binding.sourceId, sourceRulesHash: binding.sourceRulesHash, sequence, observedAt: now / 1000n, publishedAt: now / 1000n,
      priceWad: wide.encode(500000000000000000n), impactBidWad: wide.encode(490000000000000000n), impactAskWad: wide.encode(510000000000000000n),
      bidDepthLots: wide.encode(listing.depthNLots), askDepthLots: wide.encode(listing.depthNLots) })), sourceMs: now, evidence,
      evidenceHash: createHash('sha256').update(evidence).digest('hex') };
  };
  let runtime: Awaited<ReturnType<typeof openSolanaPublisher>> | undefined;
  const signatures: string[] = [];
  try {
    await clock(); runtime = await openSolanaPublisher(options);
    const sent = await runtime.pipeline.tick(prepare);
    assert.equal(sent.state, 'pending'); assert.equal(sent.sequence, before + 1n); assert.ok(sent.signature);
    signatures.push(sent.signature);
    const frozen = runtime.journal.active()!;
    runtime.close(); runtime = undefined;
    runtime = await openSolanaPublisher(options);
    assert.equal(runtime.journal.active()!.signature, frozen.signature);
    const deadline = Date.now() + 60000;
    for (;;) {
      await clock();
      const result = await runtime.pipeline.tick(async () => { throw new Error('Restart must recover before collecting a new observation'); });
      assert.equal(result.signature, sent.signature);
      if (result.state === 'finalized') break;
      assert.ok(Date.now() < deadline, 'publisher recovery finalized'); await sleep(250);
    }
    assert.equal(runtime.journal.checkpoint()!.sequence, before + 1n);
    runtime.close(); runtime = undefined;
    runtime = await openSolanaPublisher(options);
    await clock();
    const next = await runtime.pipeline.tick(prepare);
    assert.equal(next.sequence, before + 2n); assert.ok(next.signature); signatures.push(next.signature);
    for (;;) {
      await clock();
      const result = await runtime.pipeline.tick(async () => { throw new Error('Pending sequence must be reused'); });
      if (result.state === 'finalized') break;
      assert.ok(Date.now() < deadline, 'second observation finalized'); await sleep(250);
    }
    assert.equal(runtime.transactions.list().length, 2);
    assert.equal(runtime.journal.records().filter(p => p.state === 'finalized').length, 2);
    const accepted = [];
    for (const signature of signatures) {
      const receipt = await chain.receiptAt(signature, 'finalized');
      assert.ok(receipt);
      accepted.push(...receipt.events.filter(event => event.name === 'ObservationAccepted' && event.data.market === market));
    }
    assert.deepEqual(accepted.map(event => event.data.sequence), [before + 1n, before + 2n]);
    assert.ok(accepted.every(event => event.data.depthValid === true));
    assert.equal(decodeEngineServiceState((await readState()).engine).sourceLastSequence, before + 2n);
    return { sequences: [String(before + 1n), String(before + 2n)], signatures, accepted: accepted.length };
  } finally { runtime?.close(); rmSync(directory, { recursive: true, force: true }); }
}
