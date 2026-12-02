// CP12 workflow test: Solana pinned reads stay consistent across a slot change in the middle of a render.
// Real private validator: two wallets A and B, a real transfer A → B lands between the two halves of one read.
// A consistent read sees both balances from one slot, so A + B is the same before and after except for the fee.
// Expected values are hand arithmetic from the airdrop, transfer amount and the 5,000-lamport signature fee.
import assert from 'node:assert/strict';
import { after, before, test } from 'node:test';
import {
  airdropFactory, appendTransactionMessageInstructions, createSolanaRpc, createSolanaRpcSubscriptions,
  createTransactionMessage, generateKeyPairSigner, lamports, pipe, sendAndConfirmTransactionFactory,
  setTransactionMessageFeePayerSigner, setTransactionMessageLifetimeUsingBlockhash, signTransactionMessageWithSigners,
} from '@solana/kit';
import { getTransferSolInstruction } from '@solana-program/system';
import { startValidator } from './support/solana-validator.mjs';
import { createSolanaPinnedReader, solanaPinnedReadCurrent } from '../src/lib/solana/pinned-read.ts';

const SOL = 1_000_000_000n, AMOUNT = 250_000_000n, FEE = 5_000n;
let v, rpc, send, A, B;

before(async () => {
  v = await startValidator();
  if (!v) return;
  rpc = createSolanaRpc(v.url);
  const ws = createSolanaRpcSubscriptions(v.url.replace('http', 'ws').replace(/:(\d+)$/, (_, p) => `:${Number(p) + 1}`));
  send = sendAndConfirmTransactionFactory({ rpc, rpcSubscriptions: ws });
  [A, B] = [await generateKeyPairSigner(), await generateKeyPairSigner()];
  const airdrop = airdropFactory({ rpc, rpcSubscriptions: ws });
  for (const k of [A, B]) await airdrop({ recipientAddress: k.address, lamports: lamports(2n * SOL), commitment: 'confirmed' });
});
after(async () => { await v?.stop(); });

async function transfer() {
  const { value: latest } = await rpc.getLatestBlockhash({ commitment: 'confirmed' }).send();
  const msg = pipe(createTransactionMessage({ version: 0 }), (m) => setTransactionMessageFeePayerSigner(A, m),
    (m) => setTransactionMessageLifetimeUsingBlockhash(latest, m),
    (m) => appendTransactionMessageInstructions([getTransferSolInstruction({ source: A, destination: B.address, amount: AMOUNT })], m));
  await send(await signTransactionMessageWithSigners(msg), { commitment: 'confirmed' });
}

test('a slot change between the halves of one read is detected and the whole read is repeated at one slot', async (t) => {
  if (!v) return t.skip('solana-test-validator is not installed: unverified');
  // One account per RPC call, so the read of [A, B] needs two calls; the transfer lands between them.
  let calls = 0, moved = false;
  const spy = {
    getMultipleAccounts: (keys, opts) => ({ send: async () => {
      calls++;
      const out = await rpc.getMultipleAccounts(keys, opts).send();
      if (!moved) { moved = true; await transfer(); }
      return out;
    } }),
    getBlockTime: (slot) => rpc.getBlockTime(slot),
  };
  const reader = createSolanaPinnedReader(spy, { maxPerCall: 1 });
  const read = await reader.readAccounts([A.address, B.address]);
  const [a, b] = read.value.map((x) => x?.lamports);
  // Both after the transfer: A paid amount + fee, B received the amount.
  assert.deepEqual([a, b], [2n * SOL - AMOUNT - FEE, 2n * SOL + AMOUNT]);
  assert.equal(a + b, 4n * SOL - FEE);
  assert.ok(calls >= 3, `the first slot's half-read was discarded and both halves repeated (${calls} calls)`);
  assert.ok(solanaPinnedReadCurrent(read, read.slot), 'fresh and not ahead of the current slot');
});

test('reads requested in the same render share one RPC call and one slot; later renders never go backwards', async (t) => {
  if (!v) return t.skip('solana-test-validator is not installed: unverified');
  let calls = 0;
  const spy = { getMultipleAccounts: (k, o) => { calls++; return rpc.getMultipleAccounts(k, o); }, getBlockTime: (s) => rpc.getBlockTime(s) };
  const reader = createSolanaPinnedReader(spy, {});
  const [ra, rb] = await Promise.all([reader.readAccount(A.address), reader.readAccount(B.address)]);
  assert.equal(calls, 1);
  assert.equal(ra.slot, rb.slot);
  assert.equal(ra.value.lamports + rb.value.lamports, 4n * SOL - FEE);
  const later = await reader.readAccount(A.address);
  assert.ok(later.slot >= ra.slot, 'minContextSlot keeps the next render at or after the last slot shown');
});

test('a pinned read is stale when it is ahead of the shown slot or older than 30 s', () => {
  const now = 1_800_000_000_000;
  const r = { value: null, slot: 100n, timestamp: BigInt(now / 1000) };
  assert.equal(solanaPinnedReadCurrent(r, 100n, now), true);
  assert.equal(solanaPinnedReadCurrent(r, 99n, now), false);
  assert.equal(solanaPinnedReadCurrent(r, 100n, now + 31_000), false);
  assert.equal(solanaPinnedReadCurrent(undefined, 100n, now), false);
});
