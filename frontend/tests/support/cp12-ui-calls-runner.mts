// CP12 task 4 on the private Agave validator: the UI write path (`lib/solana/run-calls.ts`, what the Solana `useTx`
// runs) driven with call descriptions in exactly the shape `lib/solana/trader-sdk.ts` gives the components, signed by
// a real keypair standing in for Privy's `signTransaction`. Started by `solana/scripts/native_validator.ts` (op
// `cp09`, `EROS_CP10_RUNNER` = this file) after CP09's Rust fixture listed and activated a market; keys on stdin.
// The fixture's trader quotes both sides (maker); a fresh wallet is the taker using the UI path.
// Prints `CP09_RESULT:{...}` with public numbers only.
import assert from 'node:assert/strict';
import {
  address, createKeyPairSignerFromBytes, createSolanaRpc, generateKeyPairSigner, getTransactionDecoder, getTransactionEncoder,
  getU256Decoder, getU256Encoder, lamports, signTransaction, type Instruction,
} from '@solana/kit';
import { getTransferSolInstruction } from '@solana-program/system';
import { findAssociatedTokenPda, getCreateAssociatedTokenIdempotentInstruction, getMintToInstruction, TOKEN_PROGRAM_ADDRESS } from '@solana-program/token';
import { createSolanaChain } from '@eros/chain/solana';
import * as engine from '@eros/solana-clients/engine';
import { decodeBookOrders } from '@eros/solana-clients/layouts';
import { ADDRESS_LOOKUP_TABLE_PROGRAM_ADDRESS, getAddressLookupTableDecoder, getCreateLookupTableInstructionAsync, getExtendLookupTableInstruction } from '@solana-program/address-lookup-table';
import { ed25519Instruction, signObservation } from '@eros-oracle/oracle-sdk/solana';
import { solanaTrader } from '../../src/lib/solana/trader.ts';
import { computeUnitLimitFor, simulateInstructions, simulateView } from '../../src/lib/solana/simulate.ts';
import { runSolanaCalls, type CallContext, type SolanaCall } from '../../src/lib/solana/run-calls.ts';
import { summarizeOrder } from '../../src/lib/solana/order-summary.ts';

const u256 = (b: ArrayLike<number>) => getU256Decoder().decode(Uint8Array.from(b));
let input = '';
for await (const chunk of process.stdin) input += chunk.toString();
const f = JSON.parse(input);

// ---- Fixture: the maker quotes, the market is warmed to normal pricing (as in cp12-ticket-runner.mts). ----
const maker = await createKeyPairSignerFromBytes(Uint8Array.from(f.trader));
const rpc = createSolanaRpc(f.rpcUrl);
const ws = new URL(f.rpcUrl); ws.protocol = 'ws:'; ws.port = String(Number(ws.port) + 1);
const chain = createSolanaChain({ rpcUrl: f.rpcUrl, wsUrl: ws.toString(), signer: maker });
const refs = { engine: f.market.market, book: f.market.book, traders: f.market.traders, observations: f.market.observations, reserve: f.market.reserve };
const m = await solanaTrader(refs, maker, address(f.mint), address(f.token));
const send = async (instructions: readonly Instruction[], computeUnitLimit: number) =>
  chain.confirm(await chain.send(await chain.buildTx({ instructions, computeUnitLimit })));
const sendSized = async (instructions: readonly Instruction[], rolled = false): Promise<void> => {
  const sim = await simulateInstructions(rpc, maker.address, instructions);
  assert.equal(sim.err, null, `fixture simulation failed: ${sim.logs.join('\n')}`);
  try { await send(instructions, computeUnitLimitFor(sim.unitsConsumed)); }
  catch (error) {
    // Accounting epochs are hour-aligned: a transaction simulated before the hour and executed after it meets an expired
    // epoch (BadState, CI run 47582927410 at 00:00:03 UTC). Only then roll over and send once more; any other failure stands.
    if (rolled || (error as { identity?: { name?: string } }).identity?.name !== 'BadState' || !(await rollover())) throw error;
    await sendSized(instructions, true);
  }
};
const source = await createKeyPairSignerFromBytes(Uint8Array.from(f.indexSigner));
let sequence = 0n;
const chainNow = async () => BigInt((await rpc.getBlockTime(await rpc.getSlot({ commitment: 'confirmed' }).send()).send()) ?? 0n);
const observe = async (observedAt: bigint) => {
  const obs = { marketId: Uint8Array.from(f.market.id), sourceId: Uint8Array.from(f.sourceId), sequence: ++sequence, observedAt,
    publishedAt: await chainNow(), priceWad: getU256Encoder().encode(500n * 10n ** 15n), impactBidWad: getU256Encoder().encode(490n * 10n ** 15n),
    impactAskWad: getU256Encoder().encode(510n * 10n ** 15n), bidDepthLots: getU256Encoder().encode(500n), askDepthLots: getU256Encoder().encode(500n),
    sourceRulesHash: Uint8Array.from(f.sourceRulesHash) };
  await send([ed25519Instruction([await signObservation(source, { programAddress: engine.EROS_ENGINE_PROGRAM_ADDRESS,
    clusterTag: Uint8Array.from(f.clusterTag) }, obs)]), engine.getSubmitObservationInstruction({ ...m.core, obs })], 1_260_000);
};
const tryKeep = async (ix: Instruction) => {
  const sim = await simulateInstructions(rpc, maker.address, [ix]);
  if (sim.err) return false;
  await send([ix], computeUnitLimitFor(sim.unitsConsumed));
  return true;
};
let activated = false;
/** Roll an expired accounting epoch over; true when one was rolled. */
const rollover = async () => {
  if (!(await tryKeep(engine.getBeginRolloverInstruction(m.core)))) return false;
  for (let page = 0; !(await tryKeep(engine.getFinishRolloverInstruction(m.core))); page++) {
    if (page > 64 || !(await tryKeep(engine.getRollPageInstruction({ ...m.core, maximum: 32 })))) throw new Error('rollover did not complete');
  }
  return true;
};
const keep = async () => {
  await rollover();
  if (!activated) activated = await tryKeep(engine.getActivatePricingInstruction(m.core));
};
const sample = () => tryKeep(engine.getSamplePerpInstruction({ ...m.core, book: m.accounts.book }));
await observe(BigInt(f.clock.unixTimestamp) - 65n);
await sendSized([m.deposit(1_000_000n)]);
await sendSized([m.allocate(1_000_000n)]);
await sendSized([m.placeOrder({ kind: 2, isBuy: true, reduceOnly: false, tick: 480, size: 500n, maxFills: 8, expirySlot: 0n })]);
await sendSized([m.placeOrder({ kind: 2, isBuy: false, reduceOnly: false, tick: 520, size: 500n, maxFills: 8, expirySlot: 0n })]);
const makerId = (await chain.reads({ address: m.accounts.traderIndex, decoder: engine.getTraderIndexDecoder(), expectedOwner: engine.EROS_ENGINE_PROGRAM_ADDRESS })).data.id;
const markReady = async () => (await simulateView(rpc, maker.address, [m.previewOrder(makerId, { isBuy: true, tick: 500, size: 2n, reduceOnly: false })],
  engine.getViewPreviewOrderReturnDecoder())).value.id.markAvailable;
let rounds = 0;
await keep(); await sample();
while (!(await markReady()) && rounds < 30) {
  rounds++;
  await new Promise((ok) => setTimeout(ok, 10_000));
  await observe(await chainNow()); await keep(); await sample();
}
assert.ok(await markReady(), 'market reached normal pricing');

// The deployment's lookup table of the market's trading accounts (as the dev stack publishes in its manifest): every
// UI transaction below is compressed through it (send.ts), and wallet-safety accepts only this table.
const altAddresses = [...new Set([m.core.market, m.core.traders, m.core.observations, m.core.reserve, m.core.program, m.core.eventAuthority, m.accounts.book])];
let alt: string | undefined;
for (let attempt = 0; !alt; attempt++) {
  const finalized = await rpc.getSlot({ commitment: 'finalized' }).send();
  const create = await getCreateLookupTableInstructionAsync({ authority: maker.address, payer: maker, recentSlot: finalized - 1n - BigInt(attempt) });
  try {
    await send([create, getExtendLookupTableInstruction({ address: create.accounts[0].address, authority: maker, payer: maker, addresses: altAddresses })], 200_000);
    alt = create.accounts[0].address;
  } catch (e) { if (attempt >= 5) throw e; await new Promise((ok) => setTimeout(ok, 1000)); }
}
const altTable = await chain.reads({ address: address(alt), decoder: getAddressLookupTableDecoder(), expectedOwner: ADDRESS_LOOKUP_TABLE_PROGRAM_ADDRESS });
while (await rpc.getSlot({ commitment: 'finalized' }).send() <= altTable.data.lastExtendedSlot) await new Promise((ok) => setTimeout(ok, 250));

// ---- The taker: a fresh wallet with 1 SOL and 10 test USDC (fixture setup, not UI). ----
const taker = await generateKeyPairSigner();
const mintAuthority = await createKeyPairSignerFromBytes(Uint8Array.from(f.mintAuthority));
const [takerToken] = await findAssociatedTokenPda({ owner: taker.address, mint: address(f.mint), tokenProgram: TOKEN_PROGRAM_ADDRESS });
await send([getTransferSolInstruction({ source: maker, destination: taker.address, amount: lamports(1_000_000_000n) }),
  getCreateAssociatedTokenIdempotentInstruction({ payer: maker, ata: takerToken, owner: taker.address, mint: address(f.mint) }),
  getMintToInstruction({ mint: address(f.mint), token: takerToken, mintAuthority, amount: 10_000_000n })], 200_000);

// The UI context: the Solana `useTx` passes the same, with Privy's signer.
let signs = 0;
const vault = (await engine.findCollateralVaultPda())[0];
const ctx: CallContext = {
  rpc: rpc as never, manifest: { cluster: 'localnet', genesisHash: f.genesisHash, programs: { engine: { address: engine.EROS_ENGINE_PROGRAM_ADDRESS } } },
  markets: new Map([[refs.engine, refs]]), mint: f.mint, vault, owner: taker.address,
  guard: { assertCurrent() {} },
  lookupTables: { [alt]: altAddresses } as never,
  signTransaction: async (wire) => { signs++; return new Uint8Array(getTransactionEncoder().encode(await signTransaction([taker.keyPair], getTransactionDecoder().decode(wire)))); },
};
// Call descriptions exactly as `trader-sdk.ts` builds them.
const sdk = {
  approve: (atoms: bigint): SolanaCall => ({ address: f.mint, functionName: 'approve', args: [vault, atoms], label: 'approve collateral' }),
  deposit: (atoms: bigint): SolanaCall => ({ address: vault, functionName: 'deposit', args: [atoms], label: 'deposit collateral' }),
  allocate: (atoms: bigint): SolanaCall => ({ address: vault, functionName: 'allocate', args: [refs.engine, atoms, false], label: 'fund market' }),
  withdraw: (atoms: bigint): SolanaCall => ({ address: vault, functionName: 'withdraw', args: [atoms], label: 'withdraw' }),
  placeOrder: (p: object): SolanaCall => ({ address: refs.engine, functionName: 'placeOrder', args: [p], label: 'order' }),
  cancel: (id: number): SolanaCall => ({ address: refs.engine, functionName: 'cancel', args: [id], label: 'cancel order' }),
};
const tk = await solanaTrader(refs, taker, address(f.mint));
const freeAtoms = async () => {
  const a = await rpc.getAccountInfo(tk.accounts.vaultAccount, { encoding: 'base64', commitment: 'confirmed' }).send();
  return a.value ? engine.getVaultAccountDecoder().decode(Buffer.from(a.value.data[0], 'base64')).freeAtoms.reduce((s, x, i) => s | (BigInt(x) << BigInt(64 * i)), 0n) : 0n;
};
const takerId = async () => (await chain.reads({ address: tk.accounts.traderIndex, decoder: engine.getTraderIndexDecoder(), expectedOwner: engine.EROS_ENGINE_PROGRAM_ADDRESS })).data.id;
const cashQ = async (id: number) => u256((await simulateView(rpc, maker.address, [tk.accountRisk(id)], engine.getViewAccountRiskReturnDecoder())).value.cashQ);
const book = async () => decodeBookOrders(Buffer.from((await rpc.getAccountInfo(address(refs.book), { encoding: 'base64', commitment: 'confirmed' }).send()).value!.data[0], 'base64'));
const failure = async (run: Promise<unknown>) => {
  try { await run; return undefined; } catch (e) {
    const err = e as Error & { completed?: { label: string; signature?: string }[]; step?: string; phase?: string };
    return { message: err.message, step: err.step, phase: err.phase, completed: (err.completed ?? []).map((c) => ({ label: c.label, landed: !!c.signature })) };
  }
};

// A. Funding as the ticket builds it: approve (nothing to sign on Solana), deposit, allocate with a validate hook.
const validated: bigint[] = [];
const a = await runSolanaCalls(ctx, [sdk.approve(3_000_000n), sdk.deposit(3_000_000n),
  { ...sdk.allocate(3_000_000n), validate: async (slot) => { validated.push(slot); } }]);
const idT = await takerId();
const A = { signs, landed: a.map((r) => ({ label: r.label, landed: !!r.signature })), validatedSlots: validated.length,
  validatedSlotPositive: validated.every((s) => s > 0n), cashQ: await cashQ(idT), free: await freeAtoms() };

// B. A market buy of 4 lots against the maker's ask (IOC at 0.520), summarized from the landed events.
const askBefore = (await book()).filter((o) => !o.isBuy && o.tick === 520).reduce((s, o) => s + o.size, 0n);
const b = await runSolanaCalls(ctx, [sdk.placeOrder({ kind: 1, isBuy: true, reduceOnly: false, tick: 520, size: 4n, maxFills: 8, expiryBlock: 0 })]);
const landedB = await rpc.getTransaction(b[0].signature!, { encoding: 'json', commitment: 'confirmed', maxSupportedTransactionVersion: 0 }).send();
const B = { signs, summary: summarizeOrder(b[0].events), fills: b[0].events.filter((e) => e.eventName === 'Fill').length,
  loadedFromTable: (landedB?.meta?.loadedAddresses?.writable.length ?? 0) + (landedB?.meta?.loadedAddresses?.readonly.length ?? 0),
  askBefore, askAfter: (await book()).filter((o) => !o.isBuy && o.tick === 520).reduce((s, o) => s + o.size, 0n) };

// C. A validate hook that refuses: nothing is signed or sent.
const signsC = signs;
const C = { failure: await failure(runSolanaCalls(ctx, [{ ...sdk.placeOrder({ kind: 0, isBuy: true, reduceOnly: false, tick: 500, size: 2n, maxFills: 8, expiryBlock: 0 }),
  validate: async () => { throw new Error('The latest preview does not admit this exact size. Refresh and review the order.'); } }])), signed: signs - signsC };

// D. Two steps where the second cannot succeed (withdraw far more than is free): the first lands, the second fails
// in simulation before the wallet is asked, and the error names it and lists the completed step.
const signsD = signs;
const D = { failure: await failure(runSolanaCalls(ctx, [sdk.deposit(1_000_000n), sdk.withdraw(1_000_000_000_000n)])), signed: signs - signsD, free: await freeAtoms() };

// E. A resting post-only bid, then cancel it by the id from the summary.
const e1 = await runSolanaCalls(ctx, [sdk.placeOrder({ kind: 2, isBuy: true, reduceOnly: false, tick: 490, size: 2n, maxFills: 8, expiryBlock: 0 })]);
const placed = e1[0].events.find((e) => e.eventName === 'OrderPlaced');
const orderId = Number(placed?.args.id);
const mineBefore = (await book()).filter((o) => o.owner === idT);
const restingBefore = mineBefore.some((o) => o.orderId === orderId);
const cancelFailure = await failure(runSolanaCalls(ctx, [sdk.cancel(orderId)]));
const E = { summary: summarizeOrder(e1[0].events), orderId, placedArgs: placed?.args, traderId: idT, restingBefore, cancelFailure,
  mineBefore: mineBefore.map((o) => ({ orderId: o.orderId, tick: o.tick, size: o.size, isBuy: o.isBuy })),
  restingAfter: (await book()).some((o) => o.orderId === orderId) };

console.log(`CP09_RESULT:${JSON.stringify({ passed: true, trade: { rounds, A, B, C, D, E } }, (_, v) => (typeof v === 'bigint' ? v.toString() : v))}`);
