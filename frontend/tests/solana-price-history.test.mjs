// CP12: the price chart's history on Solana. The CP11 indexer (real projector, store, GraphQL API and HTTP server)
// indexes Solana-shaped engine events; the frontend reads them through the new same-origin proxy with its
// unchanged `readHistory`, exactly as the chart does. Expected values by hand: an INDEX observation at 0.500, a
// perp sample at 0.510 and a 3-lot fill at tick 505, all for one market, plus another market's row that must not
// appear. The chart converts a WAD price p to p / 1e18 (0.5 and 0.51).
process.env.NEXT_PUBLIC_CHAIN = 'solana'; // history's transaction-id rule is chosen at module load
import assert from 'node:assert/strict';
import { test } from 'node:test';
import { generateKeyPairSigner, getBase58Decoder, getU256Encoder } from '@solana/kit';
import { loadEntities } from '../../solana/indexer/src/schema.ts';
import { openStore } from '../../solana/indexer/src/store.ts';
import { Projector } from '../../solana/indexer/src/projector.ts';
import { createApi } from '../../solana/indexer/src/api.ts';
import { serve } from '../../solana/indexer/src/server.ts';
import { createSolanaIndexerProxy } from '../src/server/solana-indexer-proxy.ts';

const { readHistory } = await import('../src/lib/history.ts');
const CHAIN = 7565165; // the CP11 tests' local chain label
const u256 = (v) => new Uint8Array(getU256Encoder().encode(v));
const signature = () => getBase58Decoder().decode(crypto.getRandomValues(new Uint8Array(64)));
const T0 = 1_800_000_000n;

function tx(sig, slot, events) {
  const timestamp = T0 + BigInt(slot);
  return { signature: sig, slot, timestamp, feePayer: 'Payer', transfers: [], reports: [],
    events: events.map((e, k) => ({ ...e, program: 'engine', id: `${sig}:0:0:${k}`, slot, logIndex: k, timestamp, signature: sig, feePayer: 'Payer' })) };
}

test('the chart reads Solana price history from the CP11 indexer through the proxy', async () => {
  const market = (await generateKeyPairSigner()).address, other = (await generateKeyPairSigner()).address;
  const entities = loadEntities();
  const store = await openStore({ kind: 'sqlite', path: ':memory:' }, entities);
  const env = { chainId: CHAIN, programs: { engine: 'E', oracle: 'O', venue: 'V' }, collateralVault: 'Vault', bondMint: 'Mint', collateralMint: 'Mint' };
  const projector = await Projector.open(store, env, 1);
  const [s1, s2, s3] = [signature(), signature(), signature()];
  await projector.round({ ready: true, finalizedSlot: 30, headSlot: 30, tentative: [], finalized: [
    tx(s1, 10, [{ name: 'ObservationAccepted', market, data: { sourceId: new Uint8Array(32).fill(2), sequence: 7n, observedAt: T0 + 5n,
      publishedAt: T0 + 6n, acceptedAt: T0 + 10n, priceWad: u256(500n * 10n ** 15n), depthValid: true, payloadDigest: new Uint8Array(32) } }]),
    tx(s2, 20, [{ name: 'PerpObservationRecorded', market, data: { t: T0 + 20n, midWad: u256(510n * 10n ** 15n), valid: true,
      basisWad: u256(10n * 10n ** 15n), basisValid: true } }]),
    tx(s3, 25, [{ name: 'Fill', market, data: { makerOrder: 3, maker: 1, taker: 2, tick: 505, size: 3n, makerFeeQ: u256(0n), takerFeeQ: u256(0n) } },
      { name: 'Fill', market: other, data: { makerOrder: 9, maker: 1, taker: 2, tick: 900, size: 1n, makerFeeQ: u256(0n), takerFeeQ: u256(0n) } }]),
  ] });
  const server = await serve(createApi(store, entities), 0);
  try {
    const proxy = createSolanaIndexerProxy({ upstreamUrl: `http://127.0.0.1:${server.address().port}/v1/graphql` });
    const query = async (q, variables) => {
      const r = await proxy(new Request('http://localhost:3000/api/solana-indexer', { method: 'POST',
        headers: { 'content-type': 'application/json', host: 'localhost:3000' }, body: JSON.stringify({ query: q, variables }) }));
      assert.equal(r.status, 200);
      const body = await r.json();
      assert.equal(body.errors, undefined, JSON.stringify(body.errors));
      return body.data;
    };
    const h = await readHistory(CHAIN, market, undefined, undefined, 1_000n, undefined, undefined, query);
    assert.equal(h.progress, 30);
    const byKind = Object.fromEntries(h.prices.map((e) => [e.kind, e]));
    assert.deepEqual(h.prices.map((e) => e.kind).sort(), ['Fill', 'ObservationAccepted', 'PerpObservationRecorded'], 'the other market is excluded');
    for (const e of h.prices) assert.equal(e.engine, market.toLowerCase());
    assert.equal(byKind.ObservationAccepted.txHash, s1, 'the exact Solana signature');
    // The chart's conversions (lib/price-history.ts).
    const idx = JSON.parse(byKind.ObservationAccepted.payload), perp = JSON.parse(byKind.PerpObservationRecorded.payload), fill = JSON.parse(byKind.Fill.payload);
    assert.equal(Number(BigInt(idx.priceWad) / 10n ** 12n) / 1e6, 0.5);
    assert.equal(idx.depthValid, true);
    assert.equal(Number(idx.observedAt), Number(T0) + 5);
    assert.equal(Number(BigInt(perp.midWad) / 10n ** 12n) / 1e6, 0.51);
    assert.equal(Number(perp.t), Number(T0) + 20);
    assert.equal(Number(fill.tick), 505);
    assert.equal(BigInt(fill.size), 3n);
    // A row that is not a Solana signature is still rejected on the Solana build.
    const { validatedEvents } = await import('../src/lib/history.ts');
    assert.throws(() => validatedEvents([{ ...byKind.Fill, txHash: '0xnot-a-signature' }], 30), /invalid event/);
    // Mutations never reach the indexer.
    const m = await proxy(new Request('http://localhost:3000/api/solana-indexer', { method: 'POST', headers: { host: 'localhost:3000' },
      body: JSON.stringify({ query: 'mutation { delete_TradingEvent { affected_rows } }' }) }));
    assert.equal(m.status, 400);
  } finally { server.close(); await store.close(); }
});
