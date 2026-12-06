// CP12 task 4: the Solana send flow on a real private validator. simulate → CU limit from simulation → priority
// fee (CP10's quote rule) → build → wallet-safety → wallet signs → the wallet kept the message → send → confirmed →
// finalized; one transaction at a time per wallet. The wallet is a real ed25519 keypair standing in for Privy's
// `signTransaction` (bytes in, signed bytes out); everything else is the shipped frontend code.
import assert from 'node:assert/strict';
import { after, before, test } from 'node:test';
import {
  airdropFactory, createSolanaRpc, createSolanaRpcSubscriptions, generateKeyPairSigner, getCompiledTransactionMessageDecoder,
  getTransactionDecoder, getTransactionEncoder, lamports, partiallySignTransaction, signTransaction,
} from '@solana/kit';
import { COMPUTE_BUDGET_PROGRAM_ADDRESS as COMPUTE_BUDGET } from '@solana-program/compute-budget';
import { getTransferSolInstruction, SYSTEM_PROGRAM_ADDRESS } from '@solana-program/system';
import { startValidator } from './support/solana-validator.mjs';
import { sendSolanaTransaction } from '../src/lib/solana/send.ts';
import { createSolanaWalletGuard } from '../src/lib/solana/wallet-safety.ts';

let v, rpc, manifest;
const SOL = 1_000_000_000n;
before(async () => {
  v = await startValidator();
  if (!v) return;
  rpc = createSolanaRpc(v.url);
  manifest = { cluster: 'localnet', genesisHash: await rpc.getGenesisHash().send(), programs: { system: { address: SYSTEM_PROGRAM_ADDRESS } } };
});
after(async () => { await v?.stop(); });

async function funded() {
  const k = await generateKeyPairSigner();
  const ws = createSolanaRpcSubscriptions(v.url.replace('http', 'ws').replace(/:(\d+)$/, (_, p) => `:${Number(p) + 1}`));
  await airdropFactory({ rpc, rpcSubscriptions: ws })({ recipientAddress: k.address, lamports: lamports(2n * SOL), commitment: 'confirmed' });
  return k;
}
/** A wallet that signs the bytes it is given (what Privy's `signTransaction` does), optionally misbehaving. */
const wallet = (k, misbehave) => async (wire) => {
  const tx = getTransactionDecoder().decode(wire);
  const out = misbehave ? await misbehave(tx) : await signTransaction([k.keyPair], tx);
  return new Uint8Array(getTransactionEncoder().encode(out));
};
const session = (k) => { let s = { ready: true, address: k.address, chain: 'solana:localnet', walletId: 'privy:embedded', version: 0 };
  return { guard: () => createSolanaWalletGuard(() => s, k.address, 'solana:localnet'), change: () => { s = { ...s, version: s.version + 1 }; } }; };
const balance = async (a) => (await rpc.getBalance(a, { commitment: 'confirmed' }).send()).value;

test('a transfer goes through every phase in order and is final; the fee is the 5,000-lamport base fee', { timeout: 120_000 }, async (t) => {
  if (!v) return t.skip('solana-test-validator is not installed: unverified');
  const [A, B] = [await funded(), await generateKeyPairSigner()];
  const phases = [], seen = [];
  const r = await sendSolanaTransaction({ rpc, manifest, owner: A.address, guard: session(A).guard(),
    signTransaction: (wire) => { seen.push(wire); return wallet(A)(wire); },
    instructions: [getTransferSolInstruction({ source: A, destination: B.address, amount: 100_000_000n })],
    onPhase: (p) => phases.push(p), waitFor: 'finalized' });
  assert.deepEqual(phases, ['simulating', 'signing', 'sending', 'confirmed', 'finalized']);
  // The message states its own compute-unit price (0 here), so a wallet (Solflare) has no reason to insert its own
  // priority fee and change the message the user is shown.
  const m = getCompiledTransactionMessageDecoder().decode(getTransactionDecoder().decode(seen[0]).messageBytes);
  const ixs = m.instructions.map((ix) => ({ program: m.staticAccounts[ix.programAddressIndex], data: ix.data }));
  assert.deepEqual(ixs.slice(0, 2).map((ix) => [ix.program, ix.data[0]]), [[COMPUTE_BUDGET, 2], [COMPUTE_BUDGET, 3]]);
  assert.deepEqual([...ixs[1].data.slice(1)], [0, 0, 0, 0, 0, 0, 0, 0]);
  assert.equal(await balance(B.address), 100_000_000n);
  // No priority fee on an idle local validator (recent fees are zero), so the cost is one signature.
  assert.equal(await balance(A.address), 2n * SOL - 100_000_000n - 5_000n);
  assert.ok(r.computeUnitLimit >= Number(r.simulatedUnits), 'limit from simulation');
});

test('a failing simulation stops before the wallet is asked, with the user-facing message', { timeout: 60_000 }, async (t) => {
  if (!v) return t.skip('solana-test-validator is not installed: unverified');
  const [A, B] = [await funded(), await generateKeyPairSigner()];
  let asked = false;
  await assert.rejects(sendSolanaTransaction({ rpc, manifest, owner: A.address, guard: session(A).guard(),
    signTransaction: async (w) => { asked = true; return w; },
    instructions: [getTransferSolInstruction({ source: A, destination: B.address, amount: 100n * SOL })] }), (e) => e.phase === 'simulating');
  assert.equal(asked, false);
  assert.equal(await balance(A.address), 2n * SOL);
});

test('a wallet that changes the transaction, or returns it unsigned, sends nothing', { timeout: 60_000 }, async (t) => {
  if (!v) return t.skip('solana-test-validator is not installed: unverified');
  const [A, B, C] = [await funded(), await generateKeyPairSigner(), await generateKeyPairSigner()];
  const ix = [getTransferSolInstruction({ source: A, destination: B.address, amount: 100_000_000n })];
  // Swaps in its own transfer to C (validly signed) instead of the one it was shown.
  const swap = async () => {
    const { compileTransaction, createTransactionMessage, pipe, setTransactionMessageFeePayer, setTransactionMessageLifetimeUsingBlockhash,
      appendTransactionMessageInstructions } = await import('@solana/kit');
    const { value } = await rpc.getLatestBlockhash({ commitment: 'confirmed' }).send();
    return signTransaction([A.keyPair], compileTransaction(pipe(createTransactionMessage({ version: 0 }), (m) => setTransactionMessageFeePayer(A.address, m),
      (m) => setTransactionMessageLifetimeUsingBlockhash(value, m),
      (m) => appendTransactionMessageInstructions([getTransferSolInstruction({ source: A, destination: C.address, amount: SOL })], m))));
  };
  await assert.rejects(sendSolanaTransaction({ rpc, manifest, owner: A.address, guard: session(A).guard(), signTransaction: wallet(A, swap), instructions: ix }),
    /changed the transaction/i);
  await assert.rejects(sendSolanaTransaction({ rpc, manifest, owner: A.address, guard: session(A).guard(),
    signTransaction: wallet(A, (tx) => partiallySignTransaction([], tx)), instructions: ix }), /not signed/i);
  assert.equal(await balance(A.address), 2n * SOL);
  assert.equal(await balance(C.address), 0n);
});

test('wallet_set_priority_fee_is_sent_and_recognised_at_finality', { timeout: 120_000 }, async (t) => {
  if (!v) return t.skip('solana-test-validator is not installed: unverified');
  const [A, B] = [await funded(), await generateKeyPairSigner()];
  // Rewrites the stated SetComputeUnitPrice (discriminator 3, u64 0) to 1,000,000 micro-lamports per unit and signs that.
  const reprice = async (tx) => {
    const m = Uint8Array.from(tx.messageBytes), zero = [3, 0, 0, 0, 0, 0, 0, 0, 0];
    const at = m.findIndex((_, i) => zero.every((b, j) => m[i + j] === b));
    assert.ok(at >= 0, 'the app states a zero price');
    m.set([3, 64, 66, 15, 0, 0, 0, 0, 0], at); // 1,000,000 little-endian
    return signTransaction([A.keyPair], { messageBytes: m, signatures: { [A.address]: null } });
  };
  const r = await sendSolanaTransaction({ rpc, manifest, owner: A.address, guard: session(A).guard(), signTransaction: wallet(A, reprice),
    instructions: [getTransferSolInstruction({ source: A, destination: B.address, amount: 100_000_000n })], waitFor: 'finalized' });
  assert.equal(await balance(B.address), 100_000_000n);
  // Fee = 5,000 base + ceil(1,000,000 × limit / 1,000,000) = 5,000 + limit lamports, paid by the wallet's choice.
  assert.equal(await balance(A.address), 2n * SOL - 100_000_000n - 5_000n - BigInt(r.computeUnitLimit));
});

test('a wallet switch while the wallet is open stops the send; a second send for the same wallet waits its turn', { timeout: 60_000 }, async (t) => {
  if (!v) return t.skip('solana-test-validator is not installed: unverified');
  const [A, B] = [await funded(), await generateKeyPairSigner()];
  const s = session(A);
  const ix = [getTransferSolInstruction({ source: A, destination: B.address, amount: 100_000_000n })];
  await assert.rejects(sendSolanaTransaction({ rpc, manifest, owner: A.address, guard: s.guard(), instructions: ix,
    signTransaction: async (w) => { s.change(); return wallet(A)(w); } }), /Wallet or network changed/);
  assert.equal(await balance(A.address), 2n * SOL, 'nothing was sent');

  let release, entered;
  const signing = new Promise((ok) => { entered = ok; });
  const slow = sendSolanaTransaction({ rpc, manifest, owner: A.address, guard: session(A).guard(), instructions: ix,
    signTransaction: async (w) => { await new Promise((ok) => { release = ok; entered(); }); return wallet(A)(w); } });
  await Promise.race([signing, slow]);
  try {
    await assert.rejects(sendSolanaTransaction({ rpc, manifest, owner: A.address, guard: session(A).guard(), instructions: ix, signTransaction: wallet(A) }),
      /already in progress/i);
  } finally { release?.(); await slow; }
  assert.equal(await balance(B.address), 100_000_000n);
});

test('a transaction to a program outside the deployment is refused before the wallet is asked', { timeout: 60_000 }, async (t) => {
  if (!v) return t.skip('solana-test-validator is not installed: unverified');
  const A = await funded();
  const stranger = (await generateKeyPairSigner()).address;
  let asked = false;
  await assert.rejects(sendSolanaTransaction({ rpc, manifest: { ...manifest }, owner: A.address, guard: session(A).guard(),
    signTransaction: async (w) => { asked = true; return w; },
    instructions: [{ programAddress: stranger, accounts: [], data: new Uint8Array([1]) }] }), /unexpected program/i);
  assert.equal(asked, false);
});

test('a dropped transaction is re-broadcast and lands once; if it never lands it expires and nothing is charged', { timeout: 240_000 }, async (t) => {
  if (!v) return t.skip('solana-test-validator is not installed: unverified');
  // The network drops broadcasts (the RPC accepts them but they never reach a leader). Everything else is real.
  const dropping = (drops) => new Proxy(rpc, { get: (target, key) => key !== 'sendTransaction' ? target[key].bind(target)
    : (wire, config) => ({ send: async () => {
      const r = await target.simulateTransaction(wire, { encoding: 'base64', sigVerify: true, commitment: 'confirmed' }).send(); // still validated
      if (r.value.err) throw new Error('preflight failed');
      if (drops.n-- > 0) return (await import('@solana/kit')).getSignatureFromTransaction(getTransactionDecoder().decode(new Uint8Array(Buffer.from(wire, 'base64'))));
      return target.sendTransaction(wire, config).send();
    } }) });
  const [A, B] = [await funded(), await generateKeyPairSigner()];
  const ix = [getTransferSolInstruction({ source: A, destination: B.address, amount: 100_000_000n })];
  await sendSolanaTransaction({ rpc: dropping({ n: 2 }), manifest, owner: A.address, guard: session(A).guard(), signTransaction: wallet(A), instructions: ix });
  assert.equal(await balance(B.address), 100_000_000n, 'landed exactly once');
  assert.equal(await balance(A.address), 2n * SOL - 100_000_000n - 5_000n);
  await assert.rejects(sendSolanaTransaction({ rpc: dropping({ n: Infinity }), manifest, owner: A.address, guard: session(A).guard(),
    signTransaction: wallet(A), instructions: ix }), /expired before it landed\. Nothing was charged/);
  assert.equal(await balance(A.address), 2n * SOL - 100_000_000n - 5_000n, 'nothing charged');
});
