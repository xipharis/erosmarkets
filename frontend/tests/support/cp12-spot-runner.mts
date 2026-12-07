// CP12 task 7 spot workflow on the private Agave validator. Started by `solana/scripts/native_validator.ts` (op
// `cp09`, `EROS_CP10_RUNNER` = this file) after CP09's Rust fixture has deployed the programs (OpenBook v2 from the
// pinned fixture) and listed and activated a market; keys arrive on stdin only.
// Operator setup (cp12-native-spot.mts): native vault, YES/NO OpenBook books, maker quotes 480 / 520 × 5,000 lots.
// Then a fresh wallet (Privy's role: a real keypair signs) runs the spot terminal's actions through the UI write path
// (`lib/solana/run-calls.ts` with the builders of `lib/solana/spot-ix.ts`, previews from `lib/spot-math.ts`).
// Prints `CP09_RESULT:{...}` with public numbers only.
import assert from 'node:assert/strict';
import {
  address, createKeyPairSignerFromBytes, createSolanaRpc, generateKeyPairSigner, getTransactionDecoder, getTransactionEncoder, lamports,
  signTransaction, type Address, type Instruction,
} from '@solana/kit';
import { findAssociatedTokenPda, getCreateAssociatedTokenIdempotentInstruction, getMintToInstruction, getTokenDecoder, TOKEN_PROGRAM_ADDRESS } from '@solana-program/token';
import { getTransferSolInstruction } from '@solana-program/system';
import { createSolanaChain } from '@eros/chain/solana';
import * as engine from '@eros/solana-clients/engine';
import * as native from '@eros/solana-clients/native';
import * as ob from '@eros/solana-clients/openbook';
import * as obx from '@eros/solana-clients/openbook-ix';
import { bookLevels } from '@eros/solana-clients/openbook-book';
import { runSolanaCalls, type CallContext, type SolanaCall } from '../../src/lib/solana/run-calls.ts';
import * as spot from '../../src/lib/solana/spot-ix.ts';
import { previewBuy, previewSell } from '../../src/lib/spot-math.ts';
import { crankBooks, setupNativeVault, setupSpotBooks } from './cp12-native-spot.mts';

let input = '';
for await (const chunk of process.stdin) input += chunk.toString();
const f = JSON.parse(input);
const rpc = createSolanaRpc(f.rpcUrl);
const ws = new URL(f.rpcUrl); ws.protocol = 'ws:'; ws.port = String(Number(ws.port) + 1);
const payer = await createKeyPairSignerFromBytes(Uint8Array.from(f.payer));
const admin = createSolanaChain({ rpcUrl: f.rpcUrl, wsUrl: ws.toString(), signer: payer, commitment: 'finalized' });
const adminSend = async (instructions: readonly Instruction[]) => admin.confirm(await admin.send(await admin.buildTx({ instructions, computeUnitLimit: 1_260_000 })));
const ops = { rpc: rpc as never, reads: admin.reads as never, send: adminSend, payer };
const governance = await createKeyPairSignerFromBytes(Uint8Array.from(f.governance));
const mintAuthority = await createKeyPairSignerFromBytes(Uint8Array.from(f.mintAuthority));
const marketId = Uint8Array.from(f.market.id), mint = address(f.mint), market = address(f.market.market);
await setupNativeVault(ops, { upgrade: await createKeyPairSignerFromBytes(Uint8Array.from(f.upgrade)), governance, mint, market, marketId });
const books = await setupSpotBooks(ops, { governance, mintAuthority, mint, market, marketId });

// A fresh wallet: 1 SOL and 10 test USDC (fixture funding, not UI).
const user = await generateKeyPairSigner();
const ata = async (owner: Address, m: Address) => (await findAssociatedTokenPda({ owner, mint: m, tokenProgram: TOKEN_PROGRAM_ADDRESS }))[0];
const userUsdc = await ata(user.address, mint);
await adminSend([getTransferSolInstruction({ source: payer, destination: user.address, amount: lamports(1_000_000_000n) }),
  getCreateAssociatedTokenIdempotentInstruction({ payer, ata: userUsdc, owner: user.address, mint }),
  getMintToInstruction({ mint, token: userUsdc, mintAuthority, amount: 10_000_000n })]);

const balance = async (m: Address) => {
  const a = await rpc.getAccountInfo(await ata(user.address, m), { encoding: 'base64', commitment: 'confirmed' }).send();
  return a.value ? getTokenDecoder().decode(Buffer.from(a.value.data[0], 'base64')).amount : 0n;
};
const balances = async () => ({ usdc: String(await balance(mint)), yes: String(await balance(books.yesMint)), no: String(await balance(books.noMint)) });
const read = async (a: Address) => Buffer.from((await rpc.getAccountInfo(a, { encoding: 'base64', commitment: 'confirmed' }).send()).value!.data[0], 'base64');
const now = async () => BigInt((await rpc.getBlockTime(await rpc.getSlot({ commitment: 'confirmed' }).send()).send()) ?? 0n);
const levels = async (o: 'yes' | 'no', ask: boolean) => bookLevels(await read(ask ? books[o].data.asks : books[o].data.bids), ask, await now())
  .map((l) => ({ tick: Number(l.priceLots), lots: l.lots }));
const show = (ls: { tick: number; lots: bigint }[]) => ls.map((l) => `${l.tick}:${l.lots}`);

// The UI context the Solana `useTx` passes; the manifest names the native program, so OpenBook is an allowed program.
let signs = 0;
const ctx: CallContext = {
  rpc: rpc as never, manifest: { cluster: 'localnet', genesisHash: f.genesisHash,
    programs: { engine: { address: engine.EROS_ENGINE_PROGRAM_ADDRESS }, native: { address: native.EROS_NATIVE_PROGRAM_ADDRESS } } },
  markets: new Map(), mint: f.mint, vault: (await engine.findCollateralVaultPda())[0], owner: user.address, guard: { assertCurrent() {} },
  signTransaction: async (wire) => { signs++; return new Uint8Array(getTransactionEncoder().encode(await signTransaction([user.keyPair], getTransactionDecoder().decode(wire)))); },
};
const binding = { engine: market, vault: books.vault, escrow: (await native.findEscrowPda({ marketId }))[0], collateral: mint, yesToken: books.yesMint, noToken: books.noMint };
const dex: spot.SolanaDex = { registration: books.registration, yes: { market: books.yes.address, data: books.yes.data }, no: { market: books.no.address, data: books.no.data } };
const refreshOrders = async () => {
  const indexer = await obx.openOrdersIndexerAddress(user.address);
  const idx = await rpc.getAccountInfo(indexer, { encoding: 'base64', commitment: 'confirmed' }).send();
  if (!idx.value) return;
  const data = ob.getOpenOrdersIndexerDecoder().decode(Buffer.from(idx.value.data[0], 'base64'));
  dex.indexer = { address: indexer, createdCounter: data.createdCounter };
  for (const a of data.addresses) {
    const oo = ob.getOpenOrdersAccountDecoder().decode(await read(a));
    for (const o of ['yes', 'no'] as const) if (oo.market === dex[o].market) dex[o].openOrders = { address: a, data: oo };
  }
};
const run = async (label: string, build: () => Promise<Instruction[]>) => {
  const before = signs;
  const r = await runSolanaCalls(ctx, [{ address: market, functionName: 'spot', label, build } as SolanaCall]);
  await refreshOrders();
  return { signed: signs - before, landed: r.map((x) => !!x.signature) };
};
const result: Record<string, unknown> = { start: await balances() };

// A. Mint 3 pairs.
result.A = { ...(await run('mint YES + NO', () => spot.split(binding, user.address, 3_000_000n))), balances: await balances() };
// B. Market buy YES with 1.04 USDC (preview from the shared spot math, 1% slippage → limit price).
const askBefore = await levels('yes', true);
const buy = previewBuy(askBefore, 1_040_000n);
const buyLimit = Math.min(999, Math.ceil(buy.worstTick! * 10100 / 10000));
result.B = { preview: { lots: String(buy.lots), inAtoms: String(buy.inAtoms), outAtoms: String(buy.outAtoms), worstTick: buy.worstTick, limit: buyLimit },
  ...(await run('buy YES', () => spot.marketBuy(binding, user.address, dex, 'yes', 1_040_000n, buyLimit))),
  asksBefore: show(askBefore), asksAfter: show(await levels('yes', true)), balances: await balances() };
// C. Market sell 1 NO claim (1,000 lots).
const bidBefore = await levels('no', false);
const sell = previewSell(bidBefore, 1000n);
const sellLimit = Math.max(1, Math.floor(sell.worstTick! * 9900 / 10000));
result.C = { preview: { lots: String(sell.lots), outAtoms: String(sell.outAtoms), worstTick: sell.worstTick, limit: sellLimit },
  ...(await run('sell NO', () => spot.marketSell(binding, user.address, dex, 'no', 1000n, sellLimit))),
  bidsBefore: show(bidBefore), bidsAfter: show(await levels('no', false)), balances: await balances() };
// D. Limit buy 2 YES claims at 0.450 (opens the order account in the same transaction).
const d = await run('place limit buy', () => spot.limitOrder(binding, user.address, dex, 'yes', true, 450, 2000n));
const resting = dex.yes.openOrders!.data.openOrders.filter((x) => !x.isFree);
result.D = { ...d, openOrders: resting.map((x) => ({ side: x.sideAndTree, lockedPrice: String(x.lockedPrice) })), indexerCount: dex.indexer?.createdCounter,
  bids: show(await levels('yes', false)), balances: await balances() };
// E. Cancel it.
result.E = { ...(await run('cancel YES orders', async () => spot.cancelOrders(user.address, dex, 'yes', resting.map((x) => x.id)))),
  bids: show(await levels('yes', false)), free: { base: String(dex.yes.openOrders!.data.position.baseFreeNative), quote: String(dex.yes.openOrders!.data.position.quoteFreeNative) },
  open: dex.yes.openOrders!.data.openOrders.filter((x) => !x.isFree).length, balances: await balances() };
// F. Settle the YES book to the wallet.
result.F = { ...(await run('settle YES book to wallet', () => spot.settle(binding, user.address, dex, 'yes'))),
  free: String(dex.yes.openOrders!.data.position.quoteFreeNative), balances: await balances() };
// G. Redeem 1 pair.
result.G = { ...(await run('redeem pairs', () => spot.merge(binding, user.address, 1_000_000n))), balances: await balances() };
// H. A resting ask filled by someone else: the user asks 1 YES claim at 0.510 (ahead of the maker's 0.520, so only
//    the user's order is in the operator's 0.510 limit); the operator takes it; the crank
//    credits the user's order account; settle moves the proceeds to the wallet.
const h = await run('place limit sell', () => spot.limitOrder(binding, user.address, dex, 'yes', false, 510, 1000n));
const [payerYes, payerUsdc] = await Promise.all([ata(payer.address, books.yesMint), ata(payer.address, mint)]);
await adminSend([obx.placeTakeOrder(books.yes, payer, payerYes, payerUsdc, { side: ob.Side.Bid, priceLots: 510n, maxBaseLots: 1000n,
  maxQuoteLotsIncludingFees: 510_000n, orderType: ob.PlaceOrderType.ImmediateOrCancel, limit: 16 })]);
await refreshOrders();
const freeBeforeCrank = String(dex.yes.openOrders!.data.position.quoteFreeNative);
const named = await crankBooks(ops, books, (ix) => adminSend([ix]));
await refreshOrders();
const freeAfterCrank = String(dex.yes.openOrders!.data.position.quoteFreeNative);
// Who the crank named, by role (no crank ran between steps, so B's and C's fills are still queued), and what is left.
const role = (a: Address) => a === books.makerOrders.yes ? 'maker YES' : a === books.makerOrders.no ? 'maker NO' : a === dex.yes.openOrders!.address ? 'wallet YES' : a === dex.no.openOrders?.address ? 'wallet NO' : 'unknown';
const crankNamed = { yes: named.yes.map(role).sort(), no: named.no.map(role).sort() };
const queued = async (o: 'yes' | 'no') => ob.getEventHeapDecoder().decode(await read(books[o].data.eventHeap)).header.count;
const heapsAfterCrank = { yes: await queued('yes'), no: await queued('no') };
const hs = await run('settle YES book to wallet', () => spot.settle(binding, user.address, dex, 'yes'));
result.H = { placed: h, freeBeforeCrank, crankNamed, heapsAfterCrank, freeAfterCrank, settled: hs, balances: await balances() };
result.signs = signs;
assert.ok(signs > 0);
// The CP09 fixture checks `passed` and prints `trade` as its own CP09_RESULT line.
console.log('CP09_RESULT:' + JSON.stringify({ passed: true, trade: result }, (_, v) => (typeof v === 'bigint' ? v.toString() : v)));
