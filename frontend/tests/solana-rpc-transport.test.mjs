// CP12: the Solana browser transport stays under the proxy's in-flight cap (6) and retries only its 429 answer.
import assert from 'node:assert/strict';
import { test } from 'node:test';
import { SolanaError, SOLANA_ERROR__RPC__TRANSPORT_HTTP_ERROR } from '@solana/kit';
import { limitedTransport } from '../src/lib/solana/rpc.ts';

const busy = () => new SolanaError(SOLANA_ERROR__RPC__TRANSPORT_HTTP_ERROR, { headers: new Headers({ 'retry-after': '1' }), message: 'Too Many Requests', statusCode: 429 });

test('a page burst of 12 reads never has more than 4 open, and a busy proxy is retried after Retry-After', async () => {
  let open = 0, peak = 0, calls = 0;
  const slept = [];
  const inner = async (c) => {
    calls++; open++; peak = Math.max(peak, open);
    await new Promise((ok) => setTimeout(ok, 5));
    open--;
    if (c.payload.busyOnce && !c.payload.seen) { c.payload.seen = true; throw busy(); }
    return { id: c.payload.id };
  };
  const t = limitedTransport(inner, { sleep: async (ms) => { slept.push(ms); } });
  const results = await Promise.all(Array.from({ length: 12 }, (_, id) => t({ payload: { id, busyOnce: id % 3 === 0 }, signal: undefined })));
  assert.deepEqual(results.map((r) => r.id), [...Array(12).keys()]);
  assert.equal(peak, 4);
  assert.equal(calls, 12 + 4, 'four requests were busy once and retried once');
  assert.deepEqual(slept, [1000, 1000, 1000, 1000]);
});

test('a proxy that stays busy fails after 3 retries; other errors are not retried', async () => {
  let calls = 0;
  const always = limitedTransport(async () => { calls++; throw busy(); }, { sleep: async () => {} });
  await assert.rejects(always({ payload: {} }), (e) => e.context.statusCode === 429);
  assert.equal(calls, 4);
  calls = 0;
  const broken = limitedTransport(async () => { calls++; throw new Error('upstream timeout'); }, { sleep: async () => {} });
  await assert.rejects(broken({ payload: {} }), /upstream timeout/);
  assert.equal(calls, 1);
});
