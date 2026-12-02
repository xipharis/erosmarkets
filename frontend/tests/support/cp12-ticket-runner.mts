// CP12 "ticket preview → built instruction → simulated result" on the private Agave validator. Started by
// `solana/scripts/native_validator.ts` (op `cp09`, `EROS_CP10_RUNNER` = this file) after CP09's Rust fixture has
// deployed the programs and listed and activated a market; keys arrive on stdin only. Every step uses the
// frontend's Solana modules (`src/lib/solana/*`); the CP09 chain adapter only sends.
// Prints `CP09_RESULT:{passed, trade}` with public numbers only.
import assert from 'node:assert/strict';
import { address, createKeyPairSignerFromBytes, createSolanaRpc, getU256Decoder, getU256Encoder, type Instruction } from '@solana/kit';
import { createSolanaChain } from '@eros/chain/solana';
import * as engine from '@eros/solana-clients/engine';
import { ed25519Instruction, signObservation } from '@eros-oracle/oracle-sdk/solana';
import { solanaTrader } from '../../src/lib/solana/trader.ts';
import { computeUnitLimitFor, simulateInstructions, simulateView } from '../../src/lib/solana/simulate.ts';
import { allowedSolanaPrograms, assertSafeSolanaTransaction, solanaWireBytes } from '../../src/lib/solana/wallet-safety.ts';

const Q = 10n ** 18n;
const u256 = (b: Uint8Array | ArrayLike<number>) => getU256Decoder().decode(Uint8Array.from(b as ArrayLike<number>));
let input = '';
for await (const chunk of process.stdin) input += chunk.toString();
const f = JSON.parse(input);

const owner = await createKeyPairSignerFromBytes(Uint8Array.from(f.trader));
const rpc = createSolanaRpc(f.rpcUrl);
const ws = new URL(f.rpcUrl); ws.protocol = 'ws:'; ws.port = String(Number(ws.port) + 1);
const chain = createSolanaChain({ rpcUrl: f.rpcUrl, wsUrl: ws.toString(), signer: owner });
const trader = await solanaTrader({ engine: f.market.market, book: f.market.book, traders: f.market.traders,
  observations: f.market.observations, reserve: f.market.reserve }, owner, address(f.mint), address(f.token));
const programs = { engine: { address: engine.EROS_ENGINE_PROGRAM_ADDRESS } };
const allowed = allowedSolanaPrograms({ cluster: 'localnet', genesisHash: f.genesisHash, programs });

const send = async (instructions: readonly Instruction[], computeUnitLimit: number, userTransaction = true) => {
  const built = await chain.buildTx({ instructions, computeUnitLimit });
  // The wallet-safety check every frontend transaction passes before signing (here on the signed bytes).
  if (userTransaction) assertSafeSolanaTransaction(solanaWireBytes(built.transaction), { feePayer: owner.address, allowed });
  const receipt = await chain.confirm(await chain.send(built));
  return (receipt.raw as { meta: { computeUnitsConsumed: bigint } }).meta.computeUnitsConsumed;
};
/** The frontend path: simulate, size the CU limit from the measurement, then sign and send. */
const sendSized = async (instructions: readonly Instruction[]) => {
  const sim = await simulateInstructions(rpc, owner.address, instructions);
  assert.equal(sim.err, null, `simulation failed: ${sim.logs.join('\n')}`);
  const limit = computeUnitLimitFor(sim.unitsConsumed);
  const used = await send(instructions, limit);
  console.error(`CU ${instructions.length} ix: simulated ${sim.unitsConsumed}, limit ${limit}, used ${used}`);
  assert.ok(used <= BigInt(limit), `measured limit ${limit} covers the ${used} CU actually used`);
  return { simulated: sim.unitsConsumed, limit, used };
};

// Signed INDEX observations (the price keeper's role; fixture setup, not frontend transactions). The first is
// 65 s old so the 60 s FastTestnet INDEX window is complete (as in CP09); later ones are current.
const source = await createKeyPairSignerFromBytes(Uint8Array.from(f.indexSigner));
let sequence = 0n;
const chainNow = async () => BigInt((await rpc.getBlockTime(await rpc.getSlot({ commitment: 'confirmed' }).send()).send()) ?? 0n);
const observe = async (observedAt: bigint) => {
  const obs = { marketId: Uint8Array.from(f.market.id), sourceId: Uint8Array.from(f.sourceId), sequence: ++sequence,
    observedAt, publishedAt: await chainNow(),
    priceWad: getU256Encoder().encode(500n * 10n ** 15n), impactBidWad: getU256Encoder().encode(490n * 10n ** 15n),
    impactAskWad: getU256Encoder().encode(510n * 10n ** 15n), bidDepthLots: getU256Encoder().encode(500n),
    askDepthLots: getU256Encoder().encode(500n), sourceRulesHash: Uint8Array.from(f.sourceRulesHash) };
  await send([ed25519Instruction([await signObservation(source, { programAddress: engine.EROS_ENGINE_PROGRAM_ADDRESS,
    clusterTag: Uint8Array.from(f.clusterTag) }, obs)]), engine.getSubmitObservationInstruction({ ...trader.core, obs })], 1_260_000,
    false); // fixture setup: the price keeper's ed25519-signed observation, never a frontend transaction
  return obs;
};
const obs = await observe(BigInt(f.clock.unixTimestamp) - 65n);

// Fund the account through the frontend builders: deposit and allocate one USDC.
const deposit = await sendSized([trader.deposit(1_000_000n)]);
const allocate = await sendSized([trader.allocate(1_000_000n)]);
const id = (await chain.reads({ address: trader.accounts.traderIndex, decoder: engine.getTraderIndexDecoder(),
  expectedOwner: engine.EROS_ENGINE_PROGRAM_ADDRESS })).data.id;

// Warm-up (DEC-14): until perpetual mark windows exist, trading is exactly backed (no IM, preview reports no mark).
// Quote both sides at the market's impact depth (500 lots, 0.480 / 0.520, fully backed), then every 10 s a fresh
// INDEX point and a sampler step, until the engine reports a mark (at most 24 rounds).
await sendSized([trader.placeOrder({ kind: 2, isBuy: true, reduceOnly: false, tick: 480, size: 500n, maxFills: 8, expirySlot: 0n })]);
await sendSized([trader.placeOrder({ kind: 2, isBuy: false, reduceOnly: false, tick: 520, size: 500n, maxFills: 8, expirySlot: 0n })]);
const sample = () => send([engine.getSamplePerpInstruction({ ...trader.core, book: trader.accounts.book })], 1_260_000, false);
const markReady = async () => (await simulateView(rpc, owner.address, [trader.previewOrder(id, { isBuy: true, tick: 500, size: 2n, reduceOnly: false })],
  engine.getViewPreviewOrderReturnDecoder())).value.id.markAvailable;
// The CP10 keeper's duties (packages/pricefeed/src/native/dex-keeper.ts): roll an ended funding epoch over
// (begin, pages, finish) and activate pricing once the engine accepts it. Each is simulated first and sent only if
// it would succeed, as the keeper does; they are permissionless keeper calls, not frontend transactions.
const tryKeep = async (ix: Instruction) => {
  const sim = await simulateInstructions(rpc, owner.address, [ix]);
  if (sim.err) return false;
  await send([ix], computeUnitLimitFor(sim.unitsConsumed), false);
  return true;
};
let rollovers = 0, activated = false;
const keep = async () => {
  if (await tryKeep(engine.getBeginRolloverInstruction(trader.core))) {
    rollovers++;
    for (let page = 0; !(await tryKeep(engine.getFinishRolloverInstruction(trader.core))); page++) {
      if (page > 64 || !(await tryKeep(engine.getRollPageInstruction({ ...trader.core, maximum: 32 })))) throw new Error('rollover did not complete');
    }
  }
  if (!activated) activated = await tryKeep(engine.getActivatePricingInstruction(trader.core));
};
let rounds = 0;
await keep();
await sample();
while (!(await markReady()) && rounds < 30) {
  rounds++;
  await new Promise((ok) => setTimeout(ok, 10_000));
  await observe(await chainNow());
  await keep();
  await sample();
}

// The ticket: a two-lot passive bid at 0.500 (post-only: it rests on the empty book and never fills).
const order = { kind: 2, isBuy: true, reduceOnly: false, tick: 500, size: 2n, maxFills: 8, expirySlot: 0n };
const riskDecoder = engine.getViewAccountRiskReturnDecoder();
const before = (await simulateView(rpc, owner.address, [trader.accountRisk(id)], riskDecoder)).value;
const preview = await simulateView(rpc, owner.address, [trader.previewOrder(id, order)], engine.getViewPreviewOrderReturnDecoder());
const p = preview.value;
// The built instruction, simulated together with a risk view: the view returns the account after the order.
const placeIx = trader.placeOrder(order);
const simulated = await simulateView(rpc, owner.address, [placeIx, trader.accountRisk(id)], riskDecoder,
  { minContextSlot: preview.slot });
const after = simulated.value;
// Then the real transaction, sized from simulation, and the real account afterwards.
const place = await sendSized([placeIx]);
const real = (await simulateView(rpc, owner.address, [trader.accountRisk(id)], riskDecoder)).value;
// The margin boundary: a 1,600-lot bid at 0.500 would need more than the account's cash. Preview it, then simulate
// the built instruction with the account view after it.
const big = { ...order, size: 1600n };
const bigPreview = (await simulateView(rpc, owner.address, [trader.previewOrder(id, big)], engine.getViewPreviewOrderReturnDecoder())).value;
const bigSim = await simulateInstructions(rpc, owner.address, [trader.placeOrder(big), trader.accountRisk(id)]);
const bigAfter = !bigSim.err && bigSim.returnData ? riskDecoder.decode(bigSim.returnData.data) : undefined;

const sums = (v: typeof before) => ({ bidLots: v.orders.bidLots, bidValueQ: u256(v.orders.bidValueQ), feeCapQ: u256(v.orders.feeCapQ),
  askLots: v.orders.askLots, maxBidTick: v.orders.maxBidTick });
const trade = {
  preview: { rejection: p.rejection, acceptedCapLots: p.acceptedCapLots, feeCapQ: u256(p.feeCapQ), requiredImQ: u256(p.requiredImQ),
    fullBackingRequired: p.fullBackingRequired, markAvailable: before.markAvailable,
    id: { asOfTime: p.id.asOfTime, stage: p.id.stage, pricingMode: p.id.pricingMode, accountingState: p.id.accountingState,
      indexAvailable: p.id.indexAvailable, indexWad: u256(p.id.indexWad), markAvailable: p.id.markAvailable, markWad: u256(p.id.markWad) },
    observedAt: obs.observedAt, handoffClock: f.clock.unixTimestamp, warmupRounds: rounds, rollovers, activated },
  before: { ...sums(before), imQ: u256(before.imQ), cashQ: u256(before.cashQ) },
  simulated: { ...sums(after), imQ: u256(after.imQ), cashQ: u256(after.cashQ) },
  real: { ...sums(real), imQ: u256(real.imQ), cashQ: u256(real.cashQ) },
  boundary: { rejection: bigPreview.rejection, acceptedCapLots: bigPreview.acceptedCapLots, requiredImQ: u256(bigPreview.requiredImQ),
    simulatedErr: bigSim.err === null ? null : JSON.stringify(bigSim.err, (_, v) => (typeof v === 'bigint' ? v.toString() : v)),
    bidLotsAfter: bigAfter?.orders.bidLots ?? null, logs: bigSim.logs.filter((l) => /Rejected|Error|failed/i.test(l)).slice(0, 4) },
  computeUnits: { deposit, allocate, place },
  Q,
};
console.log(`CP09_RESULT:${JSON.stringify({ passed: true, trade }, (_, v) => (typeof v === 'bigint' ? v.toString() : v))}`);
