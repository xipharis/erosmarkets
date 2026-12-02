// CP12 task 3: the Solana RPC proxy keeps the provider URL server-side (SOLANA_RPC_URL), serves only the read and
// simulation methods the app uses, relays a signed transaction only if it passes wallet safety for the deployment,
// refuses to serve an upstream on another cluster, and never echoes upstream details. Upstream: a real private
// validator. The deployment is the test validator's (its genesis hash), with the system program as its program.
import assert from 'node:assert/strict';
import { after, before, test } from 'node:test';
import {
  airdropFactory, appendTransactionMessageInstructions, createSolanaRpc, createSolanaRpcSubscriptions, createTransactionMessage,
  generateKeyPairSigner, getBase64EncodedWireTransaction, lamports, pipe, setTransactionMessageFeePayerSigner,
  setTransactionMessageLifetimeUsingBlockhash, signTransactionMessageWithSigners,
} from '@solana/kit';
import { getTransferSolInstruction, SYSTEM_PROGRAM_ADDRESS } from '@solana-program/system';
import { getSetComputeUnitLimitInstruction } from '@solana-program/compute-budget';
import { startValidator } from './support/solana-validator.mjs';
import { createSolanaRpcProxy } from '../src/server/solana-rpc-proxy.ts';

let v, rpc, A, B, proxy, manifest;
before(async () => {
  v = await startValidator();
  if (!v) return;
  rpc = createSolanaRpc(v.url);
  const ws = createSolanaRpcSubscriptions(v.url.replace('http', 'ws').replace(/:(\d+)$/, (_, p) => `:${Number(p) + 1}`));
  [A, B] = [await generateKeyPairSigner(), await generateKeyPairSigner()];
  await airdropFactory({ rpc, rpcSubscriptions: ws })({ recipientAddress: A.address, lamports: lamports(10n ** 9n), commitment: 'confirmed' });
  manifest = { cluster: 'localnet', genesisHash: await rpc.getGenesisHash().send(), programs: { system: { address: SYSTEM_PROGRAM_ADDRESS } } };
  proxy = createSolanaRpcProxy({ upstreamUrl: v.url, manifest });
});
after(async () => { await v?.stop(); });

const call = (body, headers = {}) => proxy(new Request('http://localhost:3000/api/solana-rpc', {
  method: 'POST', headers: { 'content-type': 'application/json', host: 'localhost:3000', ...headers }, body: JSON.stringify(body) }));
const rpcBody = (method, params = [], id = 1) => ({ jsonrpc: '2.0', id, method, params });
async function signed(programs) {
  const { value: latest } = await rpc.getLatestBlockhash({ commitment: 'confirmed' }).send();
  const ixs = programs.map((p) => p === 'transfer' ? getTransferSolInstruction({ source: A, destination: B.address, amount: 10_000_000n })
    : p === 'budget' ? getSetComputeUnitLimitInstruction({ units: 200_000 }) : { programAddress: p, accounts: [], data: new Uint8Array([1]) });
  const tx = await signTransactionMessageWithSigners(pipe(createTransactionMessage({ version: 0 }), (m) => setTransactionMessageFeePayerSigner(A, m),
    (m) => setTransactionMessageLifetimeUsingBlockhash(latest, m), (m) => appendTransactionMessageInstructions(ixs, m)));
  return getBase64EncodedWireTransaction(tx);
}

test('reads, a batch and simulation are served; results come from the upstream', async (t) => {
  if (!v) return t.skip('solana-test-validator is not installed: unverified');
  const r = await call([rpcBody('getGenesisHash', [], 1), rpcBody('getMultipleAccounts', [[A.address, B.address], { encoding: 'base64', commitment: 'confirmed' }], 2)]);
  assert.equal(r.status, 200);
  const [g, accounts] = await r.json();
  assert.equal(g.result, manifest.genesisHash);
  assert.equal(accounts.result.value[0].lamports, 10 ** 9);
  assert.equal(accounts.result.value[1], null);
  const sim = await (await call(rpcBody('simulateTransaction', [await signed(['transfer']), { encoding: 'base64', sigVerify: false, replaceRecentBlockhash: true, commitment: 'confirmed' }]))).json();
  assert.equal(sim.result.value.err, null);
});

test('unlisted methods, airdrops and validator admin calls are refused before reaching the upstream', async (t) => {
  if (!v) return t.skip('solana-test-validator is not installed: unverified');
  for (const method of ['requestAirdrop', 'getProgramAccounts', 'getLargestAccounts', 'getVoteAccounts', 'minimumLedgerSlot', 'eth_call']) {
    const r = await call(rpcBody(method, []));
    assert.equal(r.status, 400, method);
  }
  assert.equal((await call(rpcBody('getSlot'), { origin: 'http://attacker.example' })).status, 403);
});

test('a signed transaction is relayed only if it passes wallet safety for the deployment', async (t) => {
  if (!v) return t.skip('solana-test-validator is not installed: unverified');
  const ok = await (await call(rpcBody('sendTransaction', [await signed(['budget', 'transfer']), { encoding: 'base64', preflightCommitment: 'confirmed' }]))).json();
  assert.match(ok.result, /^[1-9A-HJ-NP-Za-km-z]{64,88}$/, 'a signature');
  const stranger = (await generateKeyPairSigner()).address;
  const refused = await call(rpcBody('sendTransaction', [await signed(['transfer', stranger]), { encoding: 'base64' }]));
  assert.equal(refused.status, 400);
  assert.match((await refused.json()).error, /unexpected program/i);
  const unencoded = await call(rpcBody('sendTransaction', [await signed(['transfer'])]));
  assert.equal(unencoded.status, 400, 'base64 encoding must be explicit (base58 is deprecated and ambiguous)');
});

test('an upstream on another cluster is refused; upstream errors never leak the provider URL', async (t) => {
  if (!v) return t.skip('solana-test-validator is not installed: unverified');
  const wrong = createSolanaRpcProxy({ upstreamUrl: v.url, manifest: { ...manifest, genesisHash: 'EtWTRABZaYq6iMfeYKouRu166VU2xqa1wcaWoxPkrZBG' } });
  const r = await wrong(new Request('http://localhost:3000/api/solana-rpc', { method: 'POST', body: JSON.stringify(rpcBody('getSlot')) }));
  assert.equal(r.status, 503);
  const secret = 'http://127.0.0.1:1/?api-key=private-provider-token';
  const down = createSolanaRpcProxy({ upstreamUrl: secret, manifest });
  const d = await down(new Request('http://localhost:3000/api/solana-rpc', { method: 'POST', body: JSON.stringify(rpcBody('getSlot')) }));
  assert.ok(d.status >= 500);
  assert.doesNotMatch(await d.text(), /private-provider-token|127\.0\.0\.1:1/);
});
