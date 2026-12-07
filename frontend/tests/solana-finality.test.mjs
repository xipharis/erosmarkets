// CP12 task 4 (finality): a sent transaction is shown at `confirmed`, and a dependent step continues only after
// the exact owner transaction (same message, signed by the owner, succeeded) is `finalized`. Real private validator.
import assert from 'node:assert/strict';
import { after, before, test } from 'node:test';
import {
  airdropFactory, appendTransactionMessageInstructions, compileTransaction, createSolanaRpc, createSolanaRpcSubscriptions,
  createTransactionMessage, generateKeyPairSigner, getBase64EncodedWireTransaction, getSignatureFromTransaction, lamports, pipe,
  setTransactionMessageFeePayerSigner, setTransactionMessageLifetimeUsingBlockhash, signTransactionMessageWithSigners,
} from '@solana/kit';
import { getTransferSolInstruction } from '@solana-program/system';
import { startValidator } from './support/solana-validator.mjs';
import { finalizedOwnerTransaction, waitForSolanaStatus } from '../src/lib/solana/finality.ts';

let v, rpc, A, B;
before(async () => {
  v = await startValidator();
  if (!v) return;
  rpc = createSolanaRpc(v.url);
  const ws = createSolanaRpcSubscriptions(v.url.replace('http', 'ws').replace(/:(\d+)$/, (_, p) => `:${Number(p) + 1}`));
  [A, B] = [await generateKeyPairSigner(), await generateKeyPairSigner()];
  await airdropFactory({ rpc, rpcSubscriptions: ws })({ recipientAddress: A.address, lamports: lamports(10n ** 9n), commitment: 'confirmed' });
});
after(async () => { await v?.stop(); });

async function signedTransfer(from, amount) {
  const { value: latest } = await rpc.getLatestBlockhash({ commitment: 'confirmed' }).send();
  return signTransactionMessageWithSigners(pipe(createTransactionMessage({ version: 0 }), (m) => setTransactionMessageFeePayerSigner(from, m),
    (m) => setTransactionMessageLifetimeUsingBlockhash(latest, m),
    (m) => appendTransactionMessageInstructions([getTransferSolInstruction({ source: from, destination: B.address, amount })], m)));
}
const sendRaw = (tx) => rpc.sendTransaction(getBase64EncodedWireTransaction(tx), { encoding: 'base64', skipPreflight: true }).send();

test('confirmed first, then finalized; the finalized transaction is exactly the owner\'s message', { timeout: 120_000 }, async (t) => {
  if (!v) return t.skip('solana-test-validator is not installed: unverified');
  const tx = await signedTransfer(A, 10_000_000n);
  const sig = await sendRaw(tx);
  assert.equal(sig, getSignatureFromTransaction(tx));
  const phases = [];
  const confirmed = await waitForSolanaStatus(rpc, sig, 'confirmed', { timeoutMs: 30_000 });
  phases.push('confirmed');
  const final = await finalizedOwnerTransaction(rpc, sig, { owner: A.address, messageBytes: tx.messageBytes }, { timeoutMs: 90_000 });
  phases.push('finalized');
  assert.deepEqual(phases, ['confirmed', 'finalized']);
  assert.ok(final.slot >= confirmed.slot);
});

test('a transaction that fails on chain is final but is reported as failed, never as done', { timeout: 120_000 }, async (t) => {
  if (!v) return t.skip('solana-test-validator is not installed: unverified');
  const tx = await signedTransfer(A, 10n ** 12n); // more than A holds: the transfer instruction fails
  const sig = await sendRaw(tx);
  await assert.rejects(finalizedOwnerTransaction(rpc, sig, { owner: A.address, messageBytes: tx.messageBytes }, { timeoutMs: 90_000 }),
    /failed in slot/i);
});

test('a different owner or message for the same signature is refused (identity check)', { timeout: 120_000 }, async (t) => {
  if (!v) return t.skip('solana-test-validator is not installed: unverified');
  const tx = await signedTransfer(A, 20_000_000n);
  const sig = await sendRaw(tx);
  const other = compileTransaction(pipe(createTransactionMessage({ version: 0 }), (m) => setTransactionMessageFeePayerSigner(B, m),
    (m) => setTransactionMessageLifetimeUsingBlockhash({ blockhash: tx.lifetimeConstraint?.blockhash ?? '11111111111111111111111111111111', lastValidBlockHeight: 0n }, m)));
  await assert.rejects(finalizedOwnerTransaction(rpc, sig, { owner: B.address, messageBytes: tx.messageBytes }, { timeoutMs: 90_000 }), /identity/i);
  await assert.rejects(finalizedOwnerTransaction(rpc, sig, { owner: A.address, messageBytes: other.messageBytes }, { timeoutMs: 90_000 }), /identity/i);
});

test('an unknown signature times out with the existing "still pending" wording', { timeout: 30_000 }, async (t) => {
  if (!v) return t.skip('solana-test-validator is not installed: unverified');
  const tx = await signedTransfer(A, 30_000_000n); // signed, never sent
  await assert.rejects(waitForSolanaStatus(rpc, getSignatureFromTransaction(tx), 'confirmed', { timeoutMs: 3000, pollMs: 200 }),
    /not confirmed yet/i);
});
