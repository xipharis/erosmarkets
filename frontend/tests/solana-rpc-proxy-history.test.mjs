import assert from 'node:assert/strict';
import { createServer } from 'node:http';
import { after, before, test } from 'node:test';
import { createSolanaRpcProxy } from '../src/server/solana-rpc-proxy.ts';

// CP14: on devnet the state provider serves no history (getBlock fails with -32011), so the app's block-pinned reads
// need a second, history-capable RPC (SOLANA_HISTORY_RPC_URL). Two fake upstreams record what each receives.
const GENESIS = 'G3n3sis';
const manifest = { cluster: 'devnet', genesisHash: GENESIS, programs: {} };
function upstream(name, seen) {
  const server = createServer((req, res) => { let b = ''; req.on('data', (c) => { b += c; }); req.on('end', () => {
    const body = JSON.parse(b), list = Array.isArray(body) ? body : [body];
    seen.push(...list.map((c) => c.method));
    const reply = list.map((c) => ({ jsonrpc: '2.0', id: c.id, result: c.method === 'getGenesisHash' ? GENESIS : `${name}:${c.method}` }));
    res.writeHead(200, { 'content-type': 'application/json' }).end(JSON.stringify(Array.isArray(body) ? reply : reply[0]));
  }); });
  return new Promise((ok) => server.listen(0, '127.0.0.1', () => ok({ server, url: `http://127.0.0.1:${server.address().port}` })));
}
let main, history; const seenMain = [], seenHistory = [];
before(async () => { main = await upstream('state', seenMain); history = await upstream('history', seenHistory); });
after(() => { main.server.close(); history.server.close(); });
const call = (proxy, body) => proxy(new Request('http://localhost:3000/api/solana-rpc', {
  method: 'POST', headers: { 'content-type': 'application/json', host: 'localhost:3000' }, body: JSON.stringify(body) }));
const rpc = (method, id, params = []) => ({ jsonrpc: '2.0', id, method, params });

test('a page batch is split: block and transaction reads to the history RPC, state reads to the main one, replies in order', async () => {
  const proxy = createSolanaRpcProxy({ upstreamUrl: main.url, historyUrl: history.url, manifest });
  const r = await call(proxy, [rpc('getSlot', 1), rpc('getBlock', 2, [100, { commitment: 'confirmed', transactionDetails: 'none', rewards: false }]),
    rpc('getAccountInfo', 3, ['11111111111111111111111111111111', { encoding: 'base64' }]), rpc('getTransaction', 4, ['sig', { commitment: 'confirmed' }])]);
  assert.equal(r.status, 200);
  assert.deepEqual((await r.json()).map((x) => [x.id, x.result]),
    [[1, 'state:getSlot'], [2, 'history:getBlock'], [3, 'state:getAccountInfo'], [4, 'history:getTransaction']]);
  assert.ok(seenHistory.includes('getGenesisHash'), 'the history RPC must also be on the deployment cluster');
  assert.deepEqual(seenHistory.filter((m) => m !== 'getGenesisHash'), ['getBlock', 'getTransaction']);
});

test('without a history RPC everything goes to the main RPC, as before', async () => {
  seenMain.length = 0;
  const proxy = createSolanaRpcProxy({ upstreamUrl: main.url, manifest });
  const r = await call(proxy, [rpc('getBlock', 7, [100, { commitment: 'confirmed', transactionDetails: 'none', rewards: false }])]);
  assert.equal((await r.json())[0].result, 'state:getBlock');
  assert.ok(seenMain.includes('getBlock'));
});
