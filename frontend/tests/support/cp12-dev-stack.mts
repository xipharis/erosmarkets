// CP12 local Solana stack for the browser (R12 Journeys A and B). Started like the CP12 ticket runner, by
// `solana/scripts/native_validator.ts` (op `cp09`, `EROS_CP10_RUNNER` = this file), after CP09's Rust fixture has
// deployed the programs and listed and activated a market. Keys arrive on stdin and never leave this process.
//
// 1. Warms the market to normal pricing (two-sided quotes, signed INDEX points, sampler, keeper duties) and keeps it
//    priced every 10 s: the price keeper's and keeper's roles, never frontend transactions.
// 2. Performs the CP09 runner's deployment steps only (native outcome vault, a lookup table of the market's
//    accounts, the verified manifest via the CP09 manifest CLI). The full CP09 runner is not used: its monitor and
//    early-resolution journeys leave the market reduce-only.
// 3. Copies the verified public manifest to `tmp/solana-dev/` (ignored) for `EROS_E2E_SOLANA_MANIFEST`.
// 4. Serves a loopback-only control endpoint: POST /fund {address} airdrops 2 SOL and mints 1,000 test USDC.
// 5. CP12 task 7: creates the native market's YES/NO OpenBook books (pricefeed `SpotDesk.createMarkets` steps),
//    registers them with the native program, quotes both books from the stack's own account (480 / 520, 5 claims a
//    side, from split pairs), writes `native-dex.json` for the CP08 trade route, and cranks fills every round.
// It never exits by itself; stop it with Ctrl-C (the validator and its ledger are then removed).
import { spawn } from 'node:child_process';
import { mkdirSync, writeFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import {
  address, createKeyPairSignerFromBytes, createSolanaRpc, getU256Encoder, type Instruction,
} from '@solana/kit';
import { createSolanaChain } from '@eros/chain/solana';
import * as engine from '@eros/solana-clients/engine';
import { controlServer, crankBooks, fundWallet, setupNativeVault, setupSpotBooks, writeLocalManifest } from './cp12-native-spot.mts';
import { decodeBookOrders, decodeEngineServiceState } from '@eros/solana-clients/layouts';
import { ed25519Instruction, signObservation } from '@eros-oracle/oracle-sdk/solana';
import { solanaTrader } from '../../src/lib/solana/trader.ts';
import { computeUnitLimitFor, simulateInstructions, simulateView } from '../../src/lib/solana/simulate.ts';

const root = resolve(import.meta.dirname, '../../..');
const out = join(root, 'tmp/solana-dev');
const log = (...a: unknown[]) => console.error('[dev-stack]', ...a);
let input = '';
for await (const chunk of process.stdin) input += chunk.toString();
const f = JSON.parse(input);

// 2. Market keeping, as in the CP12 ticket runner.
const owner = await createKeyPairSignerFromBytes(Uint8Array.from(f.trader));
const rpc = createSolanaRpc(f.rpcUrl);
const ws = new URL(f.rpcUrl); ws.protocol = 'ws:'; ws.port = String(Number(ws.port) + 1);
const chain = createSolanaChain({ rpcUrl: f.rpcUrl, wsUrl: ws.toString(), signer: owner });
const trader = await solanaTrader({ engine: f.market.market, book: f.market.book, traders: f.market.traders,
  observations: f.market.observations, reserve: f.market.reserve }, owner, address(f.mint), address(f.token));
const send = async (instructions: readonly Instruction[], computeUnitLimit: number) =>
  chain.confirm(await chain.send(await chain.buildTx({ instructions, computeUnitLimit })));
const sendSized = async (instructions: readonly Instruction[]) => {
  const sim = await simulateInstructions(rpc, owner.address, instructions);
  if (sim.err) throw new Error(`simulation failed: ${sim.logs.join('\n')}`);
  return send(instructions, computeUnitLimitFor(sim.unitsConsumed));
};
const source = await createKeyPairSignerFromBytes(Uint8Array.from(f.indexSigner));
let sequence = 0n;
const chainNow = async () => BigInt((await rpc.getBlockTime(await rpc.getSlot({ commitment: 'confirmed' }).send()).send()) ?? 0n);
const u = (v: bigint) => getU256Encoder().encode(v);
const observe = async (observedAt: bigint) => {
  const obs = { marketId: Uint8Array.from(f.market.id), sourceId: Uint8Array.from(f.sourceId), sequence: ++sequence, observedAt,
    publishedAt: await chainNow(), priceWad: u(500n * 10n ** 15n), impactBidWad: u(490n * 10n ** 15n), impactAskWad: u(510n * 10n ** 15n),
    bidDepthLots: u(500n), askDepthLots: u(500n), sourceRulesHash: Uint8Array.from(f.sourceRulesHash) };
  await send([ed25519Instruction([await signObservation(source, { programAddress: engine.EROS_ENGINE_PROGRAM_ADDRESS,
    clusterTag: Uint8Array.from(f.clusterTag) }, obs)]), engine.getSubmitObservationInstruction({ ...trader.core, obs })], 1_260_000);
};
const tryKeep = async (ix: Instruction) => {
  const sim = await simulateInstructions(rpc, owner.address, [ix]);
  if (sim.err) return false;
  await send([ix], computeUnitLimitFor(sim.unitsConsumed));
  return true;
};
let activated = false;
const keep = async () => {
  if (await tryKeep(engine.getBeginRolloverInstruction(trader.core))) {
    for (let page = 0; !(await tryKeep(engine.getFinishRolloverInstruction(trader.core))); page++) {
      if (page > 64 || !(await tryKeep(engine.getRollPageInstruction({ ...trader.core, maximum: 32 })))) throw new Error('rollover did not complete');
    }
  }
  if (!activated) activated = await tryKeep(engine.getActivatePricingInstruction(trader.core));
};
// Resting orders belong to one market order epoch; after a rollover the old quotes no longer count, so re-post any
// side that has no live order on the current epoch (same 500-lot quotes at 480 / 520).
const requote = async () => {
  const [m, b] = await Promise.all([address(f.market.market), trader.accounts.book].map((a) =>
    rpc.getAccountInfo(a, { encoding: 'base64', commitment: 'confirmed' }).send()));
  if (!m.value || !b.value) return;
  const epoch = decodeEngineServiceState(engine.getMarketAccountDecoder().decode(Buffer.from(m.value.data[0], 'base64')).engine).marketOrderEpoch;
  const live = decodeBookOrders(Buffer.from(b.value.data[0], 'base64')).filter((o) => o.marketEpoch === epoch);
  if (!live.some((o) => o.isBuy)) await sendSized([trader.placeOrder({ kind: 2, isBuy: true, reduceOnly: false, tick: 480, size: 500n, maxFills: 8, expirySlot: 0n })]);
  if (!live.some((o) => !o.isBuy)) await sendSized([trader.placeOrder({ kind: 2, isBuy: false, reduceOnly: false, tick: 520, size: 500n, maxFills: 8, expirySlot: 0n })]);
};
const sample = () => tryKeep(engine.getSamplePerpInstruction({ ...trader.core, book: trader.accounts.book }));

// The CP09 runner already published observations: continue after the engine's recorded sequence and time.
const recorded = decodeEngineServiceState((await chain.reads({ address: address(f.market.market), decoder: engine.getMarketAccountDecoder(),
  expectedOwner: engine.EROS_ENGINE_PROGRAM_ADDRESS })).data.engine);
sequence = recorded.sourceLastSequence;
const now0 = await chainNow();
await observe(now0 - 65n > recorded.sourceLastObservedAt ? now0 - 65n : recorded.sourceLastObservedAt + 1n);
await sendSized([trader.deposit(1_000_000n)]);
await sendSized([trader.allocate(1_000_000n)]);
await sendSized([trader.placeOrder({ kind: 2, isBuy: true, reduceOnly: false, tick: 480, size: 500n, maxFills: 8, expirySlot: 0n })]);
await sendSized([trader.placeOrder({ kind: 2, isBuy: false, reduceOnly: false, tick: 520, size: 500n, maxFills: 8, expirySlot: 0n })]);
const id = (await chain.reads({ address: trader.accounts.traderIndex, decoder: engine.getTraderIndexDecoder(),
  expectedOwner: engine.EROS_ENGINE_PROGRAM_ADDRESS })).data.id;
// 2. The CP09 runner's deployment steps (solana/tests/cp09/runner.ts `initializeNativeVault`, lookup table, manifest).
const payer = await createKeyPairSignerFromBytes(Uint8Array.from(f.payer));
const upgrade = await createKeyPairSignerFromBytes(Uint8Array.from(f.upgrade));
const governance = await createKeyPairSignerFromBytes(Uint8Array.from(f.governance));
const admin = createSolanaChain({ rpcUrl: f.rpcUrl, wsUrl: ws.toString(), signer: payer, commitment: 'finalized' });
const adminSend = async (instructions: readonly Instruction[]) =>
  admin.confirm(await admin.send(await admin.buildTx({ instructions, computeUnitLimit: 1_260_000 })));
const marketId = Uint8Array.from(f.market.id);
const ops = { rpc: rpc as never, reads: admin.reads as never, send: adminSend, payer };
await setupNativeVault(ops, { upgrade, governance, mint: address(f.mint), market: address(f.market.market), marketId });
// A lookup table of the market's trading accounts (CP12 task 4 sends through it), the trust inputs and the manifest.
const altAddresses = [...new Set([trader.core.market, trader.core.traders, trader.core.observations, trader.core.reserve, trader.core.program,
  trader.core.eventAuthority, trader.accounts.book])];
mkdirSync(out, { recursive: true, mode: 0o700 });
await writeLocalManifest(ops, { rpcUrl: f.rpcUrl, genesisHash: f.genesisHash, upgrade: upgrade.address, marketIds: [marketId], altAddresses, out });
log('deployment verified; manifest written to tmp/solana-dev/');

// 5. The YES/NO OpenBook books (CP12 task 7).
const spot = await setupSpotBooks(ops, { governance, mintAuthority: await createKeyPairSignerFromBytes(Uint8Array.from(f.mintAuthority)),
  mint: address(f.mint), market: address(f.market.market), marketId });
writeFileSync(join(out, 'native-dex.json'), JSON.stringify({ genesisHash: f.genesisHash, markets: [{ marketId: Buffer.from(marketId).toString('hex'),
  engine: f.market.market, vault: spot.vault, registration: spot.registration }] }, null, 2) + '\n', { mode: 0o600 });
log(`spot books: YES ${spot.yes.address}, NO ${spot.no.address} (registration ${spot.registration})`);
const crank = () => crankBooks(ops, spot, tryKeep);

const markReady = async () => (await simulateView(rpc, owner.address, [trader.previewOrder(id, { isBuy: true, tick: 500, size: 2n, reduceOnly: false })],
  engine.getViewPreviewOrderReturnDecoder())).value.id.markAvailable;

// 3. Funding a browser test wallet (loopback only, dev stack only).
const mintAuthority = await createKeyPairSignerFromBytes(Uint8Array.from(f.mintAuthority));
const controlUrl = await controlServer({ '/fund': (body) => fundWallet({ rpc: rpc as never, send: (ixs) => send(ixs, 200_000), payer: owner, mintAuthority,
  mint: address(f.mint) }, String(body.address), 1_000_000_000n) });

// 4. Keep the market priced, forever.
let rounds = 0;
const writeStack = (ready: boolean) => writeFileSync(join(out, 'stack.json'), JSON.stringify({ rpcUrl: f.rpcUrl, genesisHash: f.genesisHash,
  controlUrl, market: f.market.market, ready, rounds }, null, 2) + '\n', { mode: 0o600 });
writeStack(false);
await keep(); await sample();
for (;;) {
  const ready = await markReady().catch(() => false);
  writeStack(ready);
  if (rounds === 0 || rounds % 30 === 0) log(`round ${rounds}: mark ${ready ? 'available' : 'not yet'}; rpc ${f.rpcUrl}; control ${controlUrl}`);
  rounds++;
  await new Promise((ok) => setTimeout(ok, 10_000));
  try { await observe(await chainNow()); await keep(); await requote(); await sample(); await crank(); } catch (e) { log('keeping failed (retrying):', (e as Error).message); }
}
