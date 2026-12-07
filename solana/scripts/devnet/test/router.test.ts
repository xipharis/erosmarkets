// CP14 devnet RPC router: the app's "Deployment verification failed (HTTP error)" was its RPC proxy timing out (15 s)
// while a getBlock waited in the router's two-slot history queue behind the indexer's backfill, and behind 429
// backoffs that slept holding a slot. These journeys pin the queue, retry and cache policy.
import assert from 'node:assert/strict';
import test from 'node:test';
import { BlockCache, HistoryGate, forward, priorityOf } from '../src/router-queue.ts';

const tick = () => new Promise((r) => setImmediate(r));

test('interactive calls (getBlock, statuses) are served before queued indexer backfill', async () => {
  const gate = new HistoryGate(2), order: string[] = [];
  const holders = [await gate.acquire('bulk'), await gate.acquire('bulk')]; // both slots busy
  const waiters = [
    gate.acquire('bulk').then((done) => { order.push('backfill-1'); return done; }),
    gate.acquire('bulk').then((done) => { order.push('backfill-2'); return done; }),
    gate.acquire('interactive').then((done) => { order.push('app-getBlock'); return done; }),
  ];
  holders[0]!(); await tick();
  holders[1]!(); await tick();
  assert.deepEqual(order, ['app-getBlock', 'backfill-1']);
  (await waiters[2])(); await tick();
  assert.deepEqual(order, ['app-getBlock', 'backfill-1', 'backfill-2']);
  (await waiters[0])(); (await waiters[1])();
  assert.equal(gate.inFlight, 0);
});

test('a batch is interactive only when every call in it is', () => {
  assert.equal(priorityOf([{ method: 'getBlock' }]), 'interactive');
  assert.equal(priorityOf([{ method: 'getSignatureStatuses', params: [[], { searchTransactionHistory: true }] }]), 'interactive');
  assert.equal(priorityOf([{ method: 'getBlock' }, { method: 'getTransaction' }]), 'bulk');
  assert.equal(priorityOf([{ method: 'getSignaturesForAddress' }]), 'bulk');
});

test('a 429 backoff releases its slot, so another request goes through meanwhile', async () => {
  const gate = new HistoryGate(1), log: string[] = [];
  let calls = 0, releaseSleep!: () => void;
  const fetchA = async () => { calls++; return calls === 1 ? { status: 429, text: '' } : { status: 200, text: 'A' }; };
  const sleep = () => new Promise<void>((r) => { log.push('A sleeping'); releaseSleep = r; });
  const a = forward({ fetch: fetchA, sleep, gate }, 'u', '{}', 'bulk');
  await tick(); await tick();
  assert.deepEqual(log, ['A sleeping']);
  assert.equal(gate.inFlight, 0, 'the sleeping request holds no slot');
  const b = await forward({ fetch: async () => ({ status: 200, text: 'B' }), sleep, gate }, 'u', '{}', 'interactive');
  assert.equal(b.text, 'B');
  releaseSleep();
  assert.equal((await a).text, 'A');
  assert.equal(gate.inFlight, 0);
});

test('network errors retry with backoff, then surface; the slot is never leaked', async () => {
  const gate = new HistoryGate(2); let calls = 0;
  const failing = async () => { calls++; throw new Error('fetch failed'); };
  await assert.rejects(forward({ fetch: failing, sleep: async () => {}, gate }, 'u', '{}', 'bulk'), /fetch failed/);
  assert.equal(calls, 5); // first try + 4 retries
  assert.equal(gate.inFlight, 0);
});

test('private (non-history) requests bypass the gate entirely', async () => {
  const gate = new HistoryGate(1);
  const held = await gate.acquire('bulk');
  const r = await forward({ fetch: async () => ({ status: 200, text: 'ok' }), sleep: async () => {}, gate: undefined }, 'u', '{}', 'bulk');
  assert.equal(r.text, 'ok');
  held();
});

test('a finalized getBlock is answered from cache with the caller id; confirmed reads are never cached', () => {
  const cache = new BlockCache(2);
  const call = (id: number, commitment: string, slot = 7) =>
    ({ jsonrpc: '2.0', id, method: 'getBlock', params: [slot, { commitment, transactionDetails: 'none', rewards: false }] });
  const upstream = JSON.stringify({ jsonrpc: '2.0', id: 1, result: { blockhash: 'H', blockTime: 5 } });
  assert.equal(cache.get(call(1, 'finalized')), undefined);
  cache.put(call(1, 'finalized'), upstream);
  assert.deepEqual(JSON.parse(cache.get(call(42, 'finalized'))!), { jsonrpc: '2.0', id: 42, result: { blockhash: 'H', blockTime: 5 } });
  // confirmed blocks can still be forked away: the app reads them twice to detect exactly that
  cache.put(call(1, 'confirmed'), upstream);
  assert.equal(cache.get(call(2, 'confirmed')), undefined);
  // errors and missing blocks are not cached
  cache.put(call(1, 'finalized', 8), JSON.stringify({ jsonrpc: '2.0', id: 1, error: { code: -32004, message: 'Block not available' } }));
  cache.put(call(1, 'finalized', 9), JSON.stringify({ jsonrpc: '2.0', id: 1, result: null }));
  assert.equal(cache.get(call(3, 'finalized', 8)), undefined);
  assert.equal(cache.get(call(3, 'finalized', 9)), undefined);
  // bounded: the oldest entry goes first
  cache.put(call(1, 'finalized', 10), upstream); cache.put(call(1, 'finalized', 11), upstream);
  assert.equal(cache.get(call(4, 'finalized', 7)), undefined);
  assert.ok(cache.get(call(4, 'finalized', 11)));
});

// The private RPC streams large accounts at ~4 KB/s: a 2.3 MB program-data read never finished inside the router's or the
// app's timeouts, so manifest verification (indexer start, app deployment check) failed with 502. Program data is
// fetched once and then served after a cheap 45-byte probe proves it unchanged.
import { ProgramDataCache } from '../src/router-queue.ts';

const PD = 'ProgramData1111111111111111111111111111111';
const header = (deploySlot: number) => { const b = Buffer.alloc(45); b.writeUInt32LE(3, 0); b.writeBigUInt64LE(BigInt(deploySlot), 4); b[12] = 1; b.fill(7, 13); return b; };
const full = (deploySlot: number, fill = 9) => Buffer.concat([header(deploySlot), Buffer.alloc(1000, fill)]);
const accountValue = (data: Buffer, lamports = 5_000) =>
  ({ data: [data.toString('base64'), 'base64'], executable: false, lamports, owner: 'BPFLoaderUpgradeab1e11111111111111111111111', rentEpoch: 0, space: data.length });
const reply = (slot: number, value: unknown) => JSON.stringify({ jsonrpc: '2.0', id: 1, result: { context: { slot, apiVersion: '4.1.2' }, value } });
const read = (id: number, extra: Record<string, unknown> = {}) =>
  ({ jsonrpc: '2.0', id, method: 'getAccountInfo', params: [PD, { encoding: 'base64', commitment: 'finalized', minContextSlot: 100, ...extra }] });

function chain(state: { data: Buffer; lamports: number; slot: number }) {
  const calls: { kind: 'probe' | 'full'; params: unknown[] }[] = [];
  const probe = async (body: string) => {
    const c = JSON.parse(body); calls.push({ kind: 'probe', params: c.params });
    const { offset, length } = c.params[1].dataSlice;
    return reply(state.slot, { ...accountValue(state.data.subarray(offset, offset + length), state.lamports), space: state.data.length });
  };
  const fetchFull = async (body: string) => { calls.push({ kind: 'full', params: JSON.parse(body).params }); return reply(state.slot, accountValue(state.data, state.lamports)); };
  return { calls, probe, fetchFull };
}

test('program data: fetched once, then served after a probe, with the probe slot and the caller id', async () => {
  const state = { data: full(50), lamports: 5_000, slot: 200 }, c = chain(state);
  const cache = new ProgramDataCache([PD], c.probe, c.fetchFull);
  await cache.warm();
  state.slot = 260;
  const out = JSON.parse((await cache.serve(read(77)))!);
  assert.equal(out.id, 77);
  assert.equal(out.result.context.slot, 260, 'the answer is as fresh as the probe that proved it unchanged');
  assert.equal(Buffer.from(out.result.value.data[0], 'base64').compare(state.data), 0);
  assert.deepEqual(c.calls.map((x) => x.kind), ['full', 'probe']);
  // the probe keeps the caller's commitment and minimum slot, and asks only for the header
  assert.deepEqual(c.calls[1]!.params[1], { encoding: 'base64', commitment: 'finalized', minContextSlot: 100, dataSlice: { offset: 0, length: 45 } });
});

test('program data: an upgrade (new deploy slot), an extend (new length) or new lamports all force a fresh read', async () => {
  const state = { data: full(50), lamports: 5_000, slot: 200 }, c = chain(state);
  const cache = new ProgramDataCache([PD], c.probe, c.fetchFull);
  await cache.warm();
  for (const change of [() => { state.data = full(51, 3); }, () => { state.data = Buffer.concat([state.data, Buffer.alloc(10)]); }, () => { state.lamports += 1; }]) {
    change();
    const out = JSON.parse((await cache.serve(read(1)))!);
    assert.equal(Buffer.from(out.result.value.data[0], 'base64').compare(state.data), 0);
    assert.equal(out.result.value.lamports, state.lamports);
  }
  assert.deepEqual(c.calls.map((x) => x.kind), ['full', 'probe', 'full', 'probe', 'full', 'probe', 'full']);
});

test('program data: other accounts, sliced reads and non-base64 reads pass through untouched', async () => {
  const state = { data: full(50), lamports: 5_000, slot: 200 }, c = chain(state);
  const cache = new ProgramDataCache([PD], c.probe, c.fetchFull);
  await cache.warm();
  assert.equal(await cache.serve({ ...read(1), params: ['Other111111111111111111111111111111111111', { encoding: 'base64' }] }), undefined);
  assert.equal(await cache.serve(read(1, { dataSlice: { offset: 0, length: 8 } })), undefined);
  assert.equal(await cache.serve(read(1, { encoding: 'jsonParsed' })), undefined);
  assert.equal(await cache.serve({ ...read(1), method: 'getBalance' }), undefined);
  assert.deepEqual(c.calls.map((x) => x.kind), ['full']);
});

test('program data: a closed account or a failed probe is never answered from cache', async () => {
  const state = { data: full(50), lamports: 5_000, slot: 200 }, c = chain(state);
  const closed = new ProgramDataCache([PD], async () => reply(300, null), c.fetchFull);
  await closed.warm();
  assert.equal(await closed.serve(read(1)), undefined);
  const failing = new ProgramDataCache([PD], async () => { throw new Error('fetch failed'); }, c.fetchFull);
  await failing.warm();
  assert.equal(await failing.serve(read(1)), undefined);
  const notWarm = new ProgramDataCache([PD], c.probe, async () => { throw new Error('public down'); });
  await notWarm.warm(); // a failed warm-up leaves the cache empty; requests take the normal path
  assert.equal(await notWarm.serve(read(1)), undefined);
});

// The app's RPC proxy always sends JSON-RPC batches (even of one call), so caches must work per call inside a batch.
import { answer } from '../src/router-queue.ts';

test('a batch of one cached call is answered locally, as a batch, without going upstream', async () => {
  let upstreamCalls = 0;
  const r = await answer([{ jsonrpc: '2.0', id: 5, method: 'getAccountInfo', params: ['PD'] }],
    async (c) => JSON.stringify({ jsonrpc: '2.0', id: c.id, result: 'cached' }),
    async () => { upstreamCalls++; return { status: 200, text: '[]' }; });
  assert.equal(r.status, 200);
  assert.deepEqual(JSON.parse(r.text), [{ jsonrpc: '2.0', id: 5, result: 'cached' }]);
  assert.equal(upstreamCalls, 0);
});

test('a mixed batch forwards only the uncached calls and merges replies in request order', async () => {
  const sent: unknown[] = [];
  const r = await answer([
    { jsonrpc: '2.0', id: 1, method: 'getSlot' },
    { jsonrpc: '2.0', id: 2, method: 'getAccountInfo', params: ['PD'] },
    { jsonrpc: '2.0', id: 3, method: 'getBalance', params: ['X'] },
  ], async (c) => (c.id === 2 ? JSON.stringify({ jsonrpc: '2.0', id: 2, result: 'cached' }) : undefined),
  async (body) => { sent.push(JSON.parse(body)); return { status: 200, text: JSON.stringify([{ jsonrpc: '2.0', id: 3, result: 'bal' }, { jsonrpc: '2.0', id: 1, result: 'slot' }]) }; });
  assert.deepEqual(sent, [[{ jsonrpc: '2.0', id: 1, method: 'getSlot' }, { jsonrpc: '2.0', id: 3, method: 'getBalance', params: ['X'] }]]);
  assert.deepEqual(JSON.parse(r.text).map((x: { id: number; result: string }) => [x.id, x.result]), [[1, 'slot'], [2, 'cached'], [3, 'bal']]);
});

test('a single (non-batch) call keeps the single shape, cached or forwarded', async () => {
  const cached = await answer({ jsonrpc: '2.0', id: 9, method: 'getBlock' }, async (c) => JSON.stringify({ jsonrpc: '2.0', id: c.id, result: 'hit' }), async () => { throw new Error('no'); });
  assert.deepEqual(JSON.parse(cached.text), { jsonrpc: '2.0', id: 9, result: 'hit' });
  const forwarded = await answer({ jsonrpc: '2.0', id: 9, method: 'getSlot' }, async () => undefined,
    async (body) => ({ status: 200, text: JSON.stringify({ ...JSON.parse(body), result: 7 }) }));
  assert.equal(JSON.parse(forwarded.text).result, 7);
});

test('an upstream failure for the uncached part is passed through unchanged', async () => {
  const r = await answer([{ jsonrpc: '2.0', id: 1, method: 'getSlot' }, { jsonrpc: '2.0', id: 2, method: 'getAccountInfo' }],
    async (c) => (c.id === 2 ? '{"jsonrpc":"2.0","id":2,"result":1}' : undefined), async () => ({ status: 429, text: 'busy' }));
  assert.deepEqual(r, { status: 429, text: 'busy' });
});

test('a confirmed getBlock is cached once its slot is finalized, and a newer one is not', () => {
  let final: number | undefined = 100;
  const cache = new BlockCache(8, () => final);
  const header = (slot: number, id: number) => ({ jsonrpc: '2.0', id, method: 'getBlock', params: [slot, { commitment: 'confirmed', transactionDetails: 'none' }] });
  cache.put(header(100, 1), JSON.stringify({ jsonrpc: '2.0', id: 1, result: { blockhash: 'h100' } }));
  cache.put(header(101, 2), JSON.stringify({ jsonrpc: '2.0', id: 2, result: { blockhash: 'h101' } }));
  assert.equal(JSON.parse(cache.get(header(100, 7))!).result.blockhash, 'h100'); // the app's second (fork-check) read
  assert.equal(cache.get(header(101, 8)), undefined);                              // not final yet: always asked again
  final = undefined;
  assert.equal(cache.get(header(100, 9)), undefined, 'no finalized slot known: nothing confirmed is served');
});

test('after a 429, bulk history waits 10 s while interactive calls go straight through', async () => {
  let clock = 0; const slept: number[] = [];
  const gate = new HistoryGate(2), sleep = async (ms: number) => { slept.push(ms); clock += ms; };
  let n = 0;
  const fetch = async () => (++n === 1 ? { status: 429, text: '' } : { status: 200, text: '{}' });
  await forward({ fetch, sleep, gate, now: () => clock }, 'u', '{}', 'interactive'); // 429, retried after 500 ms
  assert.equal(gate.bulkCoolUntil, 10_000);
  slept.length = 0;
  await forward({ fetch, sleep, gate, now: () => clock }, 'u', '{}', 'bulk');
  assert.deepEqual(slept, [9_500], 'bulk waited out the rest of the cool-down');
  slept.length = 0;
  await forward({ fetch, sleep, gate, now: () => clock }, 'u', '{}', 'interactive');
  assert.deepEqual(slept, []);
});
