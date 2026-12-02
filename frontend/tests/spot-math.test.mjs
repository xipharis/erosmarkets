import test from 'node:test';
import assert from 'node:assert/strict';
import { decodeL2, previewBuy, previewSell, minOut, bidLockAtoms, askLockAtoms } from '../src/lib/spot-math.ts';
const word = (n) => BigInt(n).toString(16).padStart(64, '0');
test('decodes the live YES book layout: block, bids until zero, asks', () => {
  const l2 = decodeL2(`0x${[70624318, 661, 124000, 0, 681, 131000].map(word).join('')}`);
  assert.equal(l2.block, 70624318n);
  assert.deepEqual(l2.bids, [{ tick: 661, lots: 124000n }]);
  assert.deepEqual(l2.asks, [{ tick: 681, lots: 131000n }]);
  assert.throws(() => decodeL2(`0x${[1, 1000, 5, 0].map(word).join('')}`)); // price >= 1 is out of domain
});
test('matches fork fills: 6.81 tUSDC buys exactly 10 YES at 0.681; 10 YES sells for 6.61 at 0.661', () => {
  // Fork receipts: placeAndExecuteMarketBuy(6810, ...) returned 10_000_000; MarketSell(10_000 lots) returned 6_610_000.
  const buy = previewBuy([{ tick: 681, lots: 131000n }], 6_810_000n);
  assert.equal(buy.outAtoms, 10_000_000n); assert.equal(buy.inAtoms, 6_810_000n); assert.equal(buy.complete, true);
  // Fork: a non-FOK MarketBuy(50000 units = 50 tUSDC) at ask 0.681 returned 73_421_000 atoms.
  assert.equal(previewBuy([{ tick: 681, lots: 131000n }], 50_000_000n).outAtoms, 73_421_000n);
  const sell = previewSell([{ tick: 661, lots: 124000n }], 10_000n);
  assert.equal(sell.outAtoms, 6_610_000n); assert.equal(sell.complete, true);
});
test('walks levels, reports partial fills and rounds the quote down to whole units', () => {
  const asks = [{ tick: 500, lots: 2000n }, { tick: 600, lots: 1000n }];
  const all = previewBuy(asks, 1_600_999n);               // 999 atoms below a quote unit are not spent
  assert.equal(all.lots, 3000n); assert.equal(all.inAtoms, 1_600_000n); assert.equal(all.worstTick, 600); assert.equal(all.complete, false); // book exhausted exactly
  const thin = previewSell([{ tick: 400, lots: 1000n }], 5000n);
  assert.equal(thin.complete, false); assert.equal(thin.lots, 1000n); assert.equal(thin.outAtoms, 400_000n);
  assert.equal(previewBuy([], 1_000_000n).lots, 0n);
  assert.equal(previewBuy(asks, 5_000_000n).complete, false); // more budget than the book holds
  assert.equal(previewBuy(asks, 1_000_000n).complete, true);
});
test('slippage floor, fees and lock amounts', () => {
  assert.equal(minOut(10_000_000n, 100), 9_900_000n);
  assert.equal(previewSell([{ tick: 500, lots: 1000n }], 1000n, 30n).outAtoms, 498_500n); // 0.3% taker fee, as on the fork
  assert.equal(bidLockAtoms(480, 10_000n), 4_800_000n); assert.equal(askLockAtoms(10_000n), 10_000_000n);
});

test('Solana history resumes its bounded refresh after an RPC failure without losing or repeating fills', async (t) => {
  const { createHash } = await import('node:crypto');
  const { mkdtempSync, writeFileSync, rmSync, readFileSync } = await import('node:fs');
  const { tmpdir } = await import('node:os');
  const { join } = await import('node:path');
  const { base58 } = await import('../../packages/pricefeed/src/native/dex-history.ts');
  const { dexTrades } = await import('../src/server/dex-trades.ts');
  const idl = name => JSON.parse(readFileSync(new URL(`../../solana/idl/${name}.json`, import.meta.url), 'utf8'));
  const engineId = idl('eros_engine').address, nativeId = idl('eros_native').address;
  const dex = JSON.parse(readFileSync(new URL('../../solana/tests/fixtures/openbook-pin.json', import.meta.url), 'utf8')).program_id;
  const bytes = n => Buffer.alloc(32, n), key = n => base58(bytes(n));
  const decode = s => {
    let n = 0n;
    for (const c of s) n = n * 58n + BigInt('123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz'.indexOf(c));
    return Buffer.from(n.toString(16).padStart(64, '0'), 'hex');
  };
  const disc = name => createHash('sha256').update(name).digest().subarray(0, 8);
  const bound = { marketId: bytes(14).toString('hex'), engine: key(2), vault: key(3), registration: key(4) };
  const accounts = new Map();
  const account = (address, owner, name, size, populate) => {
    const data = Buffer.alloc(size); disc('account:' + name).copy(data); populate(data);
    accounts.set(address, { owner, executable: false, data: [data.toString('base64'), 'base64'] });
  };
  account(key(3), nativeId, 'OutcomeVault', 403, d => {
    bytes(14).copy(d, 8); bytes(7).copy(d, 72); bytes(8).copy(d, 176); bytes(9).copy(d, 208);
    bytes(2).copy(d, 240); decode(engineId).copy(d, 272);
  });
  account(key(4), nativeId, 'NativeDexMarkets', 105, d => { bytes(14).copy(d, 8); bytes(5).copy(d, 40); bytes(6).copy(d, 72); });
  account(key(2), engineId, 'MarketAccount', 40, d => bytes(14).copy(d, 8));
  for (const [market, mint, heap] of [[5, 8, 10], [6, 9, 11]]) {
    account(key(market), dex, 'Market', 848, d => {
      d[9] = d[10] = 6; d.writeBigInt64LE(1n, 448); d.writeBigInt64LE(1000n, 456);
      bytes(mint).copy(d, 576); bytes(7).copy(d, 608); bytes(heap).copy(d, 264);
    });
    account(key(heap), dex, 'EventHeap', 91288, d => d.writeUInt16LE(65535, 10));
  }
  const dir = mkdtempSync(join(tmpdir(), 'eros-history-')), file = join(dir, 'manifest.json');
  writeFileSync(file, JSON.stringify({ genesisHash: key(1), markets: [bound] }));
  const oldManifest = process.env.SOLANA_NATIVE_MANIFEST, oldRpc = process.env.SOLANA_NATIVE_RPC;
  process.env.SOLANA_NATIVE_MANIFEST = file; process.env.SOLANA_NATIVE_RPC = 'http://history.test';
  const originalFetch = globalThis.fetch, originalNow = Date.now;
  let clock = 0, head = 1000, fail = true, calls = 0;
  const attempts = new Map();
  Date.now = () => clock;
  t.after(() => {
    globalThis.fetch = originalFetch; Date.now = originalNow;
    for (const [name, value] of [['SOLANA_NATIVE_MANIFEST', oldManifest], ['SOLANA_NATIVE_RPC', oldRpc]]) {
      if (value === undefined) delete process.env[name]; else process.env[name] = value;
    }
    rmSync(dir, { recursive: true });
  });
  const rows = Array.from({ length: 121 }, (_, i) => ({ signature: `history-${i}`, slot: 999 - i, blockTime: 10000, err: null }));
  globalThis.fetch = async (_url, init) => {
    const { method, params } = JSON.parse(init.body);
    let result;
    if (method === 'getGenesisHash') result = key(1);
    else if (method === 'getBlockTime') result = 10000;
    else if (method === 'getMultipleAccounts') result = { context: { slot: head }, value: params[0].map(k => accounts.get(k)) };
    else if (method === 'getSignaturesForAddress') {
      const start = params[1].before ? rows.findIndex(r => r.signature === params[1].before) + 1 : 0;
      result = rows.slice(start, start + params[1].limit);
    } else if (method === 'getTransaction') {
      calls++; attempts.set(params[0], (attempts.get(params[0]) ?? 0) + 1);
      if (params[0] === 'history-50' && fail) { fail = false; return Response.json({ error: 'temporary RPC failure' }); }
      const row = rows.find(r => r.signature === params[0]), i = Number(params[0].split('-')[1]), data = Buffer.alloc(179);
      disc('event:FillLog').copy(data); bytes(i % 2 ? 6 : 5).copy(data, 8);
      data.writeBigUInt64LE(10000n, 43); data.writeBigUInt64LE(BigInt(i), 51);
      bytes(12).copy(data, 59); bytes(13).copy(data, 115); data.writeBigInt64LE(610n, 163); data.writeBigInt64LE(1000n, 171);
      result = { slot: row.slot, meta: { err: null, logMessages: [`Program ${dex} invoke [1]`, `Program data: ${data.toString('base64')}`, `Program ${dex} success`] } };
    } else throw new Error(method);
    return Response.json({ result });
  };
  let history = await dexTrades(bound.engine);
  assert.equal(history.complete, false); assert.equal(history.trades.length, 50); assert.equal(calls, 51);
  head++;
  rows.unshift({ signature: 'history-121', slot: head, blockTime: 10000, err: null });
  for (let refresh = 0; !history.complete && refresh < 4; refresh++) {
    clock += 6000; calls = 0;
    history = await dexTrades(bound.engine);
    assert.ok(calls <= 100);
    if (history.trades.length === 121) assert.equal(history.complete, false, 'new head is not yet scanned');
  }
  assert.equal(history.complete, true); assert.equal(history.trades.length, 122);
  assert.equal(new Set(history.trades.map(t => t.outcome + '/' + t.sequence)).size, 122);
  assert.equal(attempts.get('history-50'), 2);
  assert.ok([...attempts].every(([s, n]) => n === (s === 'history-50' ? 2 : 1)));
});
