// CP12 workflow test: wallet safety on Solana rejects a transaction aimed at another program or cluster, a
// transaction the wallet altered, and a sequence whose wallet/cluster changed midway. Transactions are real
// compiled v0 messages (@solana/kit), signed with real ed25519 keys; nothing is mocked except the wallet session.
import assert from 'node:assert/strict';
import { test } from 'node:test';
import {
  appendTransactionMessageInstructions, compileTransaction, createTransactionMessage, generateKeyPairSigner,
  getTransactionEncoder, pipe, setTransactionMessageFeePayer, setTransactionMessageLifetimeUsingBlockhash,
  signTransaction, partiallySignTransaction, blockhash,
} from '@solana/kit';
import {
  COMPUTE_BUDGET_PROGRAM_ADDRESS as COMPUTE_BUDGET, getSetComputeUnitLimitInstruction, getSetComputeUnitPriceInstruction,
} from '@solana-program/compute-budget';
// The CP09 localnet fixture manifest (the app's committed manifest is now devnet, CP14).
import manifest from './fixtures/public-manifest.solana.localnet.json' with { type: 'json' };
import {
  allowedSolanaPrograms, assertSafeSolanaTransaction, assertSolanaCluster, assertWalletKeptMessage,
  createSolanaWalletGuard,
} from '../src/lib/solana/wallet-safety.ts';

const engine = manifest.programs.engine.address;
const lifetime = { blockhash: blockhash('11111111111111111111111111111111'), lastValidBlockHeight: 10n };

async function wire(payer, programs) {
  return wireOf(payer, programs.map((programAddress) => ({ programAddress, accounts: [], data: new Uint8Array([1]) })));
}
async function wireOf(payer, instructions) {
  const message = pipe(
    createTransactionMessage({ version: 0 }),
    (m) => setTransactionMessageFeePayer(payer.address, m),
    (m) => setTransactionMessageLifetimeUsingBlockhash(lifetime, m),
    (m) => appendTransactionMessageInstructions(instructions, m),
  );
  return compileTransaction(message);
}
const bytes = (tx) => new Uint8Array(getTransactionEncoder().encode(tx));

test('a deposit-shaped transaction to the manifest programs passes; any foreign program is rejected', async () => {
  const payer = await generateKeyPairSigner();
  const allowed = allowedSolanaPrograms(manifest);
  const ok = await wire(payer, [COMPUTE_BUDGET, engine]);
  assertSafeSolanaTransaction(bytes(ok), { feePayer: payer.address, allowed });

  const stranger = (await generateKeyPairSigner()).address; // a program that is not in the manifest
  for (const programs of [[stranger], [COMPUTE_BUDGET, engine, stranger], [stranger, engine]]) {
    const tx = await wire(payer, programs);
    assert.throws(() => assertSafeSolanaTransaction(bytes(tx), { feePayer: payer.address, allowed }),
      /unexpected program/i, programs.join(','));
  }
});

test('the fee payer must be the connected wallet (another payer cannot be slipped in)', async () => {
  const [payer, other] = [await generateKeyPairSigner(), await generateKeyPairSigner()];
  const tx = await wire(other, [engine]);
  assert.throws(() => assertSafeSolanaTransaction(bytes(tx), { feePayer: payer.address, allowed: allowedSolanaPrograms(manifest) }),
    /fee payer/i);
});

test('a wallet may add its signature but must not change the message', async () => {
  const payer = await generateKeyPairSigner();
  const sent = await wire(payer, [engine]);
  const signed = await signTransaction([payer.keyPair], sent);
  assertWalletKeptMessage(sent, bytes(signed));

  // The wallet returns a different transaction (an extra instruction) carrying a valid signature for it.
  const swapped = await signTransaction([payer.keyPair], await wire(payer, [engine, COMPUTE_BUDGET]));
  assert.throws(() => assertWalletKeptMessage(sent, bytes(swapped)),
    /changed the transaction \(it added an instruction for the Compute Budget program\)/i);
  // A wallet may set its own fee (Solflare rewrites the stated compute-unit price and limit; owner, 2026-12-07); the
  // signed version is accepted only when nothing outside the Compute Budget values changed.
  const order = { programAddress: engine, accounts: [], data: new Uint8Array([7, 7]) };
  const budget = (units, microLamports) => [getSetComputeUnitLimitInstruction({ units }), getSetComputeUnitPriceInstruction({ microLamports })];
  const priced = await wireOf(payer, [...budget(200_000, 0n), order]);
  assertWalletKeptMessage(priced, bytes(await signTransaction([payer.keyPair], await wireOf(payer, [...budget(250_000, 5_000n), order]))));
  // Anything else is still refused: another order, a budget instruction turned into a different kind, or one removed.
  const otherOrder = await signTransaction([payer.keyPair], await wireOf(payer, [...budget(200_000, 0n), { ...order, data: new Uint8Array([7, 8]) }]));
  assert.throws(() => assertWalletKeptMessage(priced, bytes(otherOrder)), new RegExp(`changed the instruction for program ${engine}`));
  const swappedKind = await signTransaction([payer.keyPair], await wireOf(payer,
    [getSetComputeUnitLimitInstruction({ units: 200_000 }), getSetComputeUnitLimitInstruction({ units: 1 }), order]));
  assert.throws(() => assertWalletKeptMessage(priced, bytes(swappedKind)), /changed the instruction for the Compute Budget program/i);
  const dropped = await signTransaction([payer.keyPair], await wireOf(payer, [getSetComputeUnitLimitInstruction({ units: 200_000 }), order]));
  assert.throws(() => assertWalletKeptMessage(priced, bytes(dropped)), /removed an instruction for the Compute Budget program/i);
  // Unsigned (the wallet declined silently) is not accepted either.
  const unsigned = await partiallySignTransaction([], sent);
  assert.throws(() => assertWalletKeptMessage(sent, bytes(unsigned)), /not signed/i);
});

test('the RPC and wallet must be on the manifest cluster (genesis hash and wallet-standard chain)', () => {
  assertSolanaCluster(manifest, { rpcGenesisHash: manifest.genesisHash, walletChain: 'solana:localnet' });
  assertSolanaCluster(manifest, { rpcGenesisHash: manifest.genesisHash, walletChain: undefined }); // embedded wallet: app-chosen RPC
  const devnet = 'EtWTRABZaYq6iMfeYKouRu166VU2xqa1wcaWoxPkrZBG';
  assert.throws(() => assertSolanaCluster(manifest, { rpcGenesisHash: devnet, walletChain: 'solana:localnet' }), /cluster/i);
  assert.throws(() => assertSolanaCluster(manifest, { rpcGenesisHash: manifest.genesisHash, walletChain: 'solana:mainnet' }), /cluster/i);
});

test('a multi-step sequence stops when the wallet, its cluster or the login changes (base58 is case-sensitive)', async () => {
  const payer = await generateKeyPairSigner();
  let s = { ready: true, address: payer.address, chain: 'solana:localnet', walletId: 'privy:embedded', version: 0 };
  const guard = createSolanaWalletGuard(() => s, payer.address, 'solana:localnet');
  guard.assertCurrent();
  s = { ...s, version: 1 };
  assert.throws(() => guard.assertCurrent(), /changed/i);

  const flipped = payer.address.replace(/[a-z]/, (c) => c.toUpperCase());
  assert.throws(() => createSolanaWalletGuard(() => ({ ...s, version: 0, address: flipped }), payer.address, 'solana:localnet'),
    /connected wallet/i);
  assert.throws(() => createSolanaWalletGuard(() => ({ ...s, chain: 'solana:devnet' }), payer.address, 'solana:localnet'),
    /switch your wallet/i);
});

test('lookup tables: only the deployment\'s verified tables may supply accounts; programs never come from a table', async () => {
  const { compressTransactionMessageUsingAddressLookupTables } = await import('@solana/kit');
  const payer = await generateKeyPairSigner();
  const allowed = allowedSolanaPrograms(manifest);
  const market = (await generateKeyPairSigner()).address, book = (await generateKeyPairSigner()).address;
  const verified = (await generateKeyPairSigner()).address, foreign = (await generateKeyPairSigner()).address;
  // An engine instruction over two writable market accounts, compressed with a table holding them (and the engine id).
  const build = (table) => compileTransaction(compressTransactionMessageUsingAddressLookupTables(pipe(
    createTransactionMessage({ version: 0 }),
    (m) => setTransactionMessageFeePayer(payer.address, m),
    (m) => setTransactionMessageLifetimeUsingBlockhash(lifetime, m),
    (m) => appendTransactionMessageInstructions([{ programAddress: engine, data: new Uint8Array([1]),
      accounts: [{ address: market, role: 1 }, { address: book, role: 1 }] }], m),
  ), { [table]: [market, book, engine] }));
  const viaVerified = bytes(build(verified));
  // The table really supplied the accounts (both market keys left the static list), yet the program id stayed static.
  const { getCompiledTransactionMessageDecoder, getTransactionDecoder } = await import('@solana/kit');
  const msg = getCompiledTransactionMessageDecoder().decode(getTransactionDecoder().decode(viaVerified).messageBytes);
  assert.equal(msg.addressTableLookups.length, 1);
  assert.ok(!msg.staticAccounts.includes(market) && !msg.staticAccounts.includes(book));
  assert.ok(msg.staticAccounts.includes(engine));
  assertSafeSolanaTransaction(viaVerified, { feePayer: payer.address, allowed, lookupTables: new Set([verified]) });
  // Any other table, or a lookup when no tables were verified, is refused before signing.
  assert.throws(() => assertSafeSolanaTransaction(bytes(build(foreign)), { feePayer: payer.address, allowed, lookupTables: new Set([verified]) }),
    /unknown address lookup table/);
  assert.throws(() => assertSafeSolanaTransaction(viaVerified, { feePayer: payer.address, allowed }), /unknown address lookup table/);
});
