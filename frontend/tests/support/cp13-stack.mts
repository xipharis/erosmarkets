// CP13 local stack runner. Started by `solana/scripts/local_stack.py` through `cargo test ... cp13_local_stack`
// (deployment and listing, `solana/tests/oracle-tests/tests/cp13.rs`) and the validator driver's `cp09` op, which
// hands this process the fixture on stdin (keys never leave it, except as 0600 files in EROS_CP13_KEYS, outside the
// repository, for the services) and serves `advanceUrl`, the real validator clock warp.
//
// Real: the validator and programs, the shipped Solana services with local keys (market-ops supervisor = keeper,
// two makers and the sampler; CRE listener through the real CRE CLI simulation; watchdog), and the CP11 indexer.
// Scripted (they are people or outside sources, not services): the INDEX source (signed with each listing's index key,
// as the CP12 dev stack), the traders, and the clock. The shipped publisher cannot run after a warp: it refuses a chain
// clock more than 30 s from wall time (SOLANA_PUBLISHER_CHAIN_CLOCK_STALE).
//
// EROS_CP13_MODE=scenarios: runs the scenario rows (solana/scripts/local_stack_scenarios.json), writes
// tmp/solana-dev/cp13-result.json and then waits, so the audit can read the running stack. EROS_CP13_MODE=up: keeps the
// markets priced for a person; POST {control}/advance {"to": "wind-down" | "reduce-only" | "halt" | "resolved"} moves
// the clock (only a validator's first warp lands exactly; it reports where the clock and each market's stage are),
// POST {control}/fund {"address"} funds a browser test wallet. Stop either with SIGTERM.
import { execFile, spawn, type ChildProcess } from 'node:child_process';
import { promisify } from 'node:util';
import { keccak256, toBytes } from 'viem';
import { generateKeyPairSync } from 'node:crypto';
import { mkdirSync, readdirSync, readFileSync, writeFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import {
  address, createKeyPairSignerFromBytes, createSolanaRpc, getProgramDerivedAddress, getU256Encoder, type Address, type Instruction, type KeyPairSigner,
} from '@solana/kit';
import type { ReadonlyUint8Array } from '@solana/kit';
import { createSolanaChain } from '@eros/chain/solana';
import * as engine from '@eros/solana-clients/engine';
import * as oracle from '@eros/solana-clients/oracle';
import * as venue from '@eros/solana-clients/venue';
import { decodeBookOrders, decodeEngineServiceState } from '@eros/solana-clients/layouts';
import { ed25519Instruction, signObservation } from '@eros-oracle/oracle-sdk/solana';
import { findAssociatedTokenPda, TOKEN_PROGRAM_ADDRESS } from '@solana-program/token';
import * as native from '@eros/solana-clients/native';
import * as ob from '@eros/solana-clients/openbook';
import * as obx from '@eros/solana-clients/openbook-ix';
import { controlServer, fundWallet, setupNativeVault, setupSpotBooks, writeLocalManifest } from './cp12-native-spot.mts';
import { solanaTrader, type SolanaTrader } from '../../src/lib/solana/trader.ts';
import { computeUnitLimitFor, simulateInstructions, simulateView } from '../../src/lib/solana/simulate.ts';
import { transactionEngineEvents } from '../../src/lib/solana/events.ts';

const root = resolve(import.meta.dirname, '../../..');
// One stack's output directory and indexer port: set per stack by local_stack.py (parallel stacks each have their own).
const out = process.env.EROS_CP13_OUT ?? join(root, 'tmp/solana-dev');
const indexerPort = process.env.EROS_CP13_INDEXER_PORT ?? '42169';
const keys = process.env.EROS_CP13_KEYS!;
const mode = process.env.EROS_CP13_MODE ?? 'scenarios';
const log = (...a: unknown[]) => console.error('[cp13]', ...a);
const sleep = (ms: number) => new Promise((ok) => setTimeout(ok, ms));
// Under the tsx loader a rejected top-level await does not end the process: make any failure end the runner visibly.
for (const event of ['unhandledRejection', 'uncaughtException'] as const)
  process.on(event, (e) => { log('runner failed:', (e as Error)?.stack ?? e); process.exit(1); });
// The step the runner is waiting on, repeated each minute, so a stall names itself in the log.
let step = 'setup';
const at = (label: string) => { step = label; log(label); };
setInterval(() => log(`still waiting at: ${step}`), 60_000).unref();
let input = '';
for await (const chunk of process.stdin) input += chunk.toString();
const f = JSON.parse(input);
const table = JSON.parse(readFileSync(join(root, 'solana/scripts/local_stack_scenarios.json'), 'utf8')).scenarios;
type Market = { name: string; id: number[]; market: string; book: string; traders: string; observations: string; reserve: string;
  sourceId: number[]; sourceRulesHash: number[]; tau: number };
const markets: Market[] = f.markets;

const rpc = createSolanaRpc(f.rpcUrl);
const ws = new URL(f.rpcUrl); ws.protocol = 'ws:'; ws.port = String(Number(ws.port) + 1);
const signer = (bytes: number[]) => createKeyPairSignerFromBytes(Uint8Array.from(bytes));
// A new local key as the 64 secret||public bytes Solana keypair files hold.
const newKey = async () => {
  const jwk = generateKeyPairSync('ed25519').privateKey.export({ format: 'jwk' });
  const bytes = [...Buffer.from(jwk.d!, 'base64url'), ...Buffer.from(jwk.x!, 'base64url')];
  return { ...await signer(bytes), bytes }; // kit signers are frozen: a copy carries the bytes
};
const payer = await signer(f.payer), mintAuthority = await signer(f.mintAuthority), mint = address(f.mint);
const chainFor = (s: KeyPairSigner, commitment: 'confirmed' | 'finalized' = 'confirmed') =>
  createSolanaChain({ rpcUrl: f.rpcUrl, wsUrl: ws.toString(), signer: s, commitment, timeoutMs: 180_000 });
const big = (_: string, v: unknown) => typeof v === 'bigint' ? String(v) : v;
/** Send and confirm. The 180 s confirmation window outlasts the blockhash (~150 blocks), so a transaction that never
 * landed ends as "expired" (its signature absent from history) and is sent again, at most twice; anything else fails
 * the run. Every unconfirmed transaction is logged with its status and the chain's slots, to show where it stopped. */
const deliver = async (c: ReturnType<typeof chainFor>, instructions: readonly Instruction[], computeUnitLimit: number) => {
  for (let attempt = 1; ; attempt++) {
    const id = await c.send(await c.buildTx({ instructions, computeUnitLimit }));
    try { return await c.confirm(id); } catch (e) {
      const message = (e as Error).message;
      const [status] = (await rpc.getSignatureStatuses([id as never], { searchTransactionHistory: true }).send()).value;
      const slots = await Promise.all((['processed', 'confirmed', 'finalized'] as const).map((commitment) => rpc.getSlot({ commitment }).send()));
      log(`transaction ${id} not confirmed (attempt ${attempt}): ${message}; status ${JSON.stringify(status, big)}; slots processed/confirmed/finalized ${slots.join('/')}`);
      if (status !== null || attempt >= 3 || !message.includes('expired before')) throw e;
    }
  }
};
// Simulate first, then send with the measured CU, as the app does (src/lib/solana/send.ts).
const sendAs = (s: KeyPairSigner, instructions: readonly Instruction[]) => Promise.race([send1(s, instructions),
  sleep(600_000).then(() => { throw new Error(`no confirmation within 600 s (signer ${s.address})`); })]);
const send1 = async (s: KeyPairSigner, instructions: readonly Instruction[]) => {
  const sim = await simulateInstructions(rpc, s.address, instructions);
  if (sim.err) throw new Error(`simulation failed: ${JSON.stringify(sim.err, (_, v) => typeof v === 'bigint' ? String(v) : v)} ${sim.logs.slice(-6).join(' | ')}`);
  const c = chainFor(s);
  return (await deliver(c, instructions, computeUnitLimitFor(sim.unitsConsumed))).id;
};
const admin = chainFor(payer, 'finalized');
const ops = { rpc: rpc as never, reads: admin.reads as never, payer,
  send: (ixs: readonly Instruction[]) => deliver(admin, ixs, 1_260_000) };
const fund = (wallet: string, usdcAtoms: bigint) => fundWallet({ rpc: rpc as never, send: (ixs) => sendAs(payer, ixs), payer, mintAuthority, mint }, wallet, usdcAtoms);
const keyFile = (name: string, bytes: number[]) => {
  const file = join(keys, `${name}.json`);
  writeFileSync(file, JSON.stringify(bytes), { mode: 0o600 });
  return file;
};
const traderFor = (m: Market, s: KeyPairSigner) => solanaTrader({ engine: m.market, book: m.book, traders: m.traders,
  observations: m.observations, reserve: m.reserve }, s, mint);
const view = <T,>(ix: Instruction, decoder: { decode(b: Uint8Array): T }) => simulateView(rpc, payer.address, [ix], decoder as never).then((r) => r.value as T);
const core = async (m: Market) => (await traderFor(m, payer)).core;
const settlement = async (m: Market) => view(engine.getViewSettlementStatusInstruction(await core(m)), engine.getViewSettlementStatusReturnDecoder());
const stage = async (m: Market) => Number(await view(engine.getViewCurrentStageInstruction(await core(m)), engine.getViewCurrentStageReturnDecoder()));
const resolution = async (m: Market) => (await admin.reads({ address: (await oracle.findResolutionPda({ marketId: Uint8Array.from(m.id) }))[0],
  decoder: oracle.getResolutionDecoder(), expectedOwner: oracle.EROS_ORACLE_PROGRAM_ADDRESS })).data;
// Accounting epochs end on the whole hour (eros-risk accrual). Before the keeper starts, a setup that crosses an hour
// finds the epoch over and every allocation refused (BadState): roll it over with the keeper's permissionless roll_pages.
const rollIfDue = async (m: Market) => {
  for (let n = 0; n < 20; n++) {
    const raw = await rpc.getAccountInfo(address(m.market), { encoding: 'base64', commitment: 'confirmed' }).send();
    const s = decodeEngineServiceState(engine.getMarketAccountDecoder().decode(Buffer.from(raw.value!.data[0], 'base64')).engine);
    if (s.work === 0 && s.epochEnd > await chainNow()) return;
    log(`${m.name}: accounting epoch ${s.epochId} ended (work ${s.work}, cursor ${s.cursor}); rolling it over`);
    await sendAs(payer, [engine.getRollPagesInstruction({ ...await core(m), eventAuthority: (await getProgramDerivedAddress({ programAddress: engine.EROS_ENGINE_PROGRAM_ADDRESS, seeds: ['__event_authority'] }))[0],
      program: engine.EROS_ENGINE_PROGRAM_ADDRESS, expectedEpoch: s.epochId, expectedWork: s.work, expectedCursor: s.cursor, maxPages: 1 })]);
  }
  throw new Error(`${m.name}: the accounting rollover did not finish`);
};
const balance = async (token: Address) => BigInt((await rpc.getTokenAccountBalance(token, { commitment: 'confirmed' }).send()).value.amount);
const chainNow = async () => BigInt((await rpc.getBlockTime(await rpc.getSlot({ commitment: 'confirmed' }).send()).send()) ?? 0n);
async function until<T>(label: string, read: () => Promise<T | undefined | false>, timeoutMs = 600_000): Promise<T> {
  step = label;
  const end = Date.now() + timeoutMs;
  for (let last = ''; Date.now() < end; await sleep(2_000)) {
    try { const v = await read(); if (v !== undefined && v !== false) return v; } catch (e) { last = String(e); if (Date.now() + 2_000 >= end) log(label, last); }
  }
  throw new Error(`timed out: ${label}`);
}

// 1. The native program and the first market's outcome vault (as the CP12 dev stack; the manifest records the native
// configuration), then one lookup table of every market's trading accounts, trust inputs and the verified manifest.
mkdirSync(out, { recursive: true, mode: 0o700 });
const upgrade = await signer(f.upgrade), governance = await signer(f.governance);
// The native outcome vault (one per stack): the native_market row's market when it is listed, else the first market (the
// manifest needs the native config either way); the native row also gets its YES/NO books with the CP12 maker quotes.
const nativeMarket = markets.find((m) => table[m.name].native) ?? markets[0]!;
await setupNativeVault(ops, { upgrade, governance, mint, market: address(nativeMarket.market), marketId: Uint8Array.from(nativeMarket.id) });
const books = table[nativeMarket.name].native
  ? await setupSpotBooks(ops, { governance, mintAuthority, mint, market: address(nativeMarket.market), marketId: Uint8Array.from(nativeMarket.id) }) : undefined;
const shared = (await traderFor(markets[0]!, payer)).core;
await writeLocalManifest(ops, { rpcUrl: f.rpcUrl, genesisHash: f.genesisHash, upgrade: upgrade.address,
  marketIds: markets.map((m) => Uint8Array.from(m.id)), out,
  altAddresses: [...new Set([shared.program, shared.eventAuthority, ...markets.flatMap((m) => [m.market, m.traders, m.observations, m.reserve, m.book])])] as Address[] });
log('deployment verified; manifest written to tmp/solana-dev/');

// 2. Service keys (distinct roles; the market-ops supervisor refuses a shared key) and configuration.
// Rows resolved by the L2 panel (shipped panel runner, real models) and the committee review.
const panelRows = markets.filter((m) => table[m.name].panel);
const roles = Object.fromEntries(await Promise.all(['keeper', 'makerBuy', 'makerSell', 'sampler', 'index-relay',
  ...(panelRows.length ? ['panel-relayer', 'committee-relayer'] : [])]
  .map(async (name) => [name, await newKey()] as const))) as Record<string, Awaited<ReturnType<typeof newKey>>>;
at('funding service keys');
// Each maker quotes EROS_MAKER_TARGET_LOTS (2,000,000 lots = 2,000 claims) per market, fully backed in bootstrap: a 0.490 bid
// or a 0.510 ask (1 - 0.510 = 0.490 a claim) needs 2,000 x 0.490 = 980 USDC; 1,100 USDC a market leaves room for fees.
const makerPerMarket = 1_100_000_000n, makerTotal = makerPerMarket * BigInt(markets.length);
for (const [name, s] of Object.entries(roles)) await fund(s.address, name.startsWith('maker') ? makerTotal : 0n);
log('service keys funded');
// Each maker quotes every market from one collateral deposit, allocated per market.
for (const name of ['makerBuy', 'makerSell']) {
  at(`${name}: deposit`);
  const t0 = await traderFor(markets[0]!, roles[name]!);
  await sendAs(roles[name]!, [t0.deposit(makerTotal)]);
  for (const m of markets) {
    await rollIfDue(m);
    at(`${name}: allocate to ${m.name}`);
    await sendAs(roles[name]!, [(await traderFor(m, roles[name]!)).allocate(makerPerMarket)]);
  }
}
const budget = { computeUnitMarginBps: '1000', maxPriorityFeeMicroLamports: '0', maxFeeLamports: '100000',
  totalFeeLamports: '1000000000', maxTransactions: '100000', minBalanceLamports: '1' };
const common = { rpcUrl: f.rpcUrl, manifestFile: join(out, 'public-manifest.solana.json'), trustFile: join(out, 'trust.json'),
  stateDir: join(keys, 'state'), budget, pollMs: 2_000 };
const config = (name: string, value: object) => { const file = join(keys, `${name}.config.json`); writeFileSync(file, JSON.stringify(value), { mode: 0o600 }); return file; };
writeFileSync(join(keys, 'project.yaml'), `local-sim:\n  rpcs:\n    - chain-name: solana-devnet\n      url: ${f.rpcUrl}\n`);
writeFileSync(join(keys, 'cre-base.json'), JSON.stringify({ chainSelectorName: 'solana-devnet', isTestnet: true, simulation: true, authorizedKeys: [],
  httpTimeout: '10s', computeLimit: 300000, authSecrets: [] })); // The CP10 resolution validator's simulation settings.
const node = join(root, 'packages/pricefeed/node_modules/node/bin/node'), tsx = join(root, 'oracle/node_modules/tsx/dist/loader.mjs');
const snapshots = join(keys, 'snapshots');
const services: { name: string; cwd: string; args: string[]; env?: Record<string, string> }[] = [
  { name: 'market-ops', cwd: 'oracle/services/market-ops', args: ['src/solana-main.ts', 'run', config('market-ops', { version: 1,
    manifestPath: common.manifestFile, trustPath: common.trustFile, rpcUrl: f.rpcUrl, stateDir: join(keys, 'state/market-ops'), markets: 'all',
    intervalMs: 2_000, roles: Object.fromEntries(['keeper', 'makerBuy', 'makerSell', 'sampler'].map((r) => [r, { keypairPath: keyFile(r, roles[r]!.bytes), budget }])) })],
    // The liquidation row's seven INDEX steps each need a re-quote: the shared maker policy's default of 12 actions per
    // accounting epoch ran out before the hourly roll and froze the ask above the liquidation mark (CP14 run 4).
    env: { EROS_MAKER_MAX_ACTIONS_PER_EPOCH: '40' } },
  { name: 'cre-listener', cwd: 'oracle/workflows/listen', args: ['solana-main.ts'], env: { CRE_SOLANA_PRIVATE_KEY: keyFile('cre', f.payer),
    SOLANA_SERVICE_CONFIG: config('cre-listener', { ...common, role: 'cre-listener', keypair: keyFile('cre', f.payer), creTransport: 'simulation',
      creProject: keys, creWorkflow: join(root, 'oracle/workflows/resolution/solana'), creConfig: join(keys, 'cre-base.json'), creTarget: 'local-sim' }) } },
  { name: 'watchdog', cwd: 'oracle/services/watchdog', args: ['src/solana-main.ts'],
    env: { SOLANA_SERVICE_CONFIG: config('watchdog', { ...common, role: 'watchdog', keypair: keyFile('watchdog', f.watchdog) }) } },
];
// The panel runner calls the real models through aicredits (CREDITED_API_KEY, passed on by local_stack.py from .env).
if (panelRows.length) services.push({ name: 'panel-runner', cwd: 'oracle/services/panel-runner', args: ['src/solana-main.ts'],
  env: { PANEL_MODELS: table[panelRows[0]!.name].panel.models.join(','), SNAPSHOT_DIR: snapshots,
    SOLANA_SERVICE_CONFIG: config('panel-runner', { ...common, role: 'panel-runner', keypair: keyFile('panel-relayer', roles['panel-relayer']!.bytes),
      attestorKeypair: keyFile('attestor', f.attestor), attestorAddress: (await signer(f.attestor)).address }) } });
const running = new Map<string, ChildProcess>();
// A service that exits is restarted, as a hosted supervisor would; every exit is in the log.
const start = (s: typeof services[number]) => {
  const child = spawn(node, ['--import', tsx, ...s.args], { cwd: join(root, s.cwd), env: { ...process.env, ...s.env }, stdio: ['ignore', 'pipe', 'pipe'] });
  for (const stream of [child.stdout!, child.stderr!]) stream.on('data', (d) => process.stderr.write(`[${s.name}] ${d}`));
  child.once('exit', (code, sig) => { if (running.get(s.name) === child) { log(`${s.name} exited ${code ?? sig}; restarting`); running.delete(s.name); setTimeout(() => start(s), 2_000); } });
  running.set(s.name, child);
};
const startServices = () => services.forEach(start);
const stopChildren = async (children: Map<string, ChildProcess>) => {
  const all = [...children.values()]; children.clear();
  await Promise.all(all.map((c) => new Promise<void>((ok) => { if (c.exitCode !== null || c.signalCode !== null) return ok(); c.once('exit', () => ok()); c.kill('SIGTERM'); })));
};

// 3. The CP11 indexer. A clock warp discards older RPC history: catch up, then continue on a new journal segment.
let segment = 0;
const indexer = new Map<string, ChildProcess>();
const indexerArgs = async () => {
  const first = Number(await rpc.getFirstAvailableBlock().send());
  return ['--import', 'tsx', 'src/main.ts', '--rpc', f.rpcUrl, '--manifest', common.manifestFile, '--trust', common.trustFile, '--chain-id', '7565165',
    '--journal', join(out, `journal-${segment}.sqlite`), '--db', join(out, 'index.sqlite'), ...(first > 0 ? ['--start-slot', String(first)] : [])];
};
const startIndexer = async () => {
  const child = spawn(node, [...await indexerArgs(), '--port', indexerPort], { cwd: join(root, 'solana/indexer'), stdio: ['ignore', 'pipe', 'pipe'] });
  for (const stream of [child.stdout!, child.stderr!]) stream.on('data', (d) => process.stderr.write(`[indexer] ${d}`));
  child.once('exit', (code) => { if (indexer.get('indexer') === child) { log(`indexer exited ${code}; restarting`); indexer.delete('indexer'); setTimeout(() => void startIndexer(), 2_000); } });
  indexer.set('indexer', child);
};
const catchUpIndexer = async () => {
  await stopChildren(indexer);
  const child = spawn(node, [...await indexerArgs(), '--once'], { cwd: join(root, 'solana/indexer'), stdio: ['ignore', 'inherit', 'inherit'] });
  const code = await new Promise<number | null>((ok) => child.once('exit', ok));
  if (code !== 0) throw new Error(`indexer catch-up exited ${code}`);
};

// 4. The synthetic INDEX source: one signed observation per market every round (paused during a warp).
const index = await signer(f.indexSigner);
const prices = new Map(markets.map((m) => [m.name, 500n * 10n ** 15n]));
const u = (v: bigint) => getU256Encoder().encode(v);
let paused = false;
const observeAll = async () => { for (const m of markets) {
  const t = await traderFor(m, roles['index-relay']!);
  const raw = await rpc.getAccountInfo(address(m.market), { encoding: 'base64', commitment: 'confirmed' }).send();
  const state = decodeEngineServiceState(engine.getMarketAccountDecoder().decode(Buffer.from(raw.value!.data[0], 'base64')).engine);
  if ((await settlement(m)).halted) continue;
  const now = await chainNow(), price = prices.get(m.name)!;
  const obs = { marketId: Uint8Array.from(m.id), sourceId: Uint8Array.from(m.sourceId), sequence: state.sourceLastSequence + 1n,
    // The first observation, and the first after a gap (a clock warp jumps past the index window and its carry), reports a
    // reading taken 65 s earlier, so the index window ending now is covered; the clock stands still after a warp.
    observedAt: now - state.sourceLastObservedAt > 120n ? now - 65n : now, publishedAt: now, priceWad: u(price),
    impactBidWad: u(price - 10n ** 16n), impactAskWad: u(price + 10n ** 16n), bidDepthLots: u(500n), askDepthLots: u(500n),
    sourceRulesHash: Uint8Array.from(m.sourceRulesHash) };
  if (obs.observedAt <= state.sourceLastObservedAt) continue;
  if (segment > 0) log(`${m.name}: INDEX observation ${obs.sequence} at ${obs.observedAt} (chain clock ${now})`);
  await sendAs(roles['index-relay']!, [ed25519Instruction([await signObservation(index, { programAddress: engine.EROS_ENGINE_PROGRAM_ADDRESS,
    clusterTag: Uint8Array.from(f.clusterTag) }, obs)]), engine.getSubmitObservationInstruction({ ...t.core, obs })]);
} };
void (async () => { for (;;) { if (!paused) await observeAll().catch((e) => log('INDEX round failed (retrying):', (e as Error).message)); await sleep(10_000); } })();

// 5. The clock: stop the services, let the indexer catch up, warp, then restart everything (a restart every warp).
const advance = async (unixTimestamp: bigint) => {
  paused = true;
  await stopChildren(running);
  const slot = await rpc.getSlot({ commitment: 'confirmed' }).send();
  await until('finality before the warp', async () => await rpc.getSlot({ commitment: 'finalized' }).send() >= slot);
  await catchUpIndexer();
  const reply = await fetch(f.advanceUrl, { method: 'POST', body: JSON.stringify({ unixTimestamp: Number(unixTimestamp) }) });
  if (!reply.ok) throw new Error(`warp failed: ${await reply.text()}`);
  segment++;
  await startIndexer(); startServices(); paused = false;
  log(`clock advanced to ${await chainNow()} (asked ${unixTimestamp}; segment ${segment})`);
};
// A validator's first clock warp lands where asked; after it the Clock stands still (slots advance, time does not) and every
// later warp lands hours late (Agave 4.1.2; CP13 runs 5-8: 17,437 to 61,935 s). So a run has one exact moment, entered
// with the first warp; everything that needs time to have passed only up to a deadline happens there, on the still clock.
const advanceInto = async (from: bigint, to: bigint) => {
  if (await chainNow() < from) await advance(from + 1n);
  const landed = await chainNow();
  if (landed < from || landed >= to) throw new Error(`the clock warp landed at ${landed}, outside the window [${from}, ${to})`);
};
// The resolving markets (listed seconds apart) and their exact moment: T + 360 s is past every one's halt and 300 s feed
// buffer and inside every one's 600 s CRE L1 window. The reduce-only companion (listed later) is then in its last hour.
const resolving = markets.filter((m) => table[m.name].outcome);
// Run alone, the companion's moment is inside its own reduce-only hour (T - 1 h, T), a minute clear of each end.
const companions = markets.filter((m) => table[m.name].reduceOnly);
const span = (ms: Market[], pick: (...n: number[]) => number) => BigInt(pick(...ms.map((m) => m.tau)));
const tau = span(resolving.length ? resolving : markets, Math.max);
// A run of rows that neither resolve nor go reduce-only (liquidation, native trading) needs no clock jump.
const moment: [bigint, bigint] | undefined = resolving.length ? [tau + 360n, span(resolving, Math.min) + 900n]
  : companions.length ? [span(companions, Math.max) - 3_540n, span(companions, Math.min) - 60n] : undefined;
// For a person (up mode): the lifecycle windows (eros-math lifecycle: grace from T-12h30, reduce-only from T-1h, halt at T).
const stages: Record<string, bigint> = { 'wind-down': tau - 45_000n + 60n, 'reduce-only': tau - 3_600n + 60n, halt: tau + 60n };
const writeStack = (extra: object) => writeFileSync(join(out, 'stack.json'), JSON.stringify({ rpcUrl: f.rpcUrl, genesisHash: f.genesisHash,
  indexerUrl: `http://127.0.0.1:${indexerPort}/v1/graphql`, markets: markets.map((m) => ({ name: m.name, market: m.market })), ...extra }, null, 2) + '\n', { mode: 0o600 });

// The services read at finalized: start them once the setup is final, not at its first sight.
const setupSlot = await rpc.getSlot({ commitment: 'confirmed' }).send();
await until('setup finality', async () => await rpc.getSlot({ commitment: 'finalized' }).send() >= setupSlot);
startServices(); await startIndexer();
at('services and indexer started; waiting for both makers to quote');
const quoted = async (m: Market) => {
  const [raw, b] = await Promise.all([m.market, m.book].map((a) => rpc.getAccountInfo(address(a), { encoding: 'base64', commitment: 'confirmed' }).send()));
  const epoch = decodeEngineServiceState(engine.getMarketAccountDecoder().decode(Buffer.from(raw.value!.data[0], 'base64')).engine).marketOrderEpoch;
  const live = decodeBookOrders(Buffer.from(b.value!.data[0], 'base64')).filter((o) => o.marketEpoch === epoch);
  return live.some((o) => o.isBuy) && live.some((o) => !o.isBuy);
};
for (const m of markets) await until(`${m.name}: both makers quoting`, () => quoted(m));
const controlUrl = await controlServer({ '/fund': (body) => fund(String(body.address), 1_000_000_000n),
  '/advance': async (body) => {
    const to = String(body.to);
    // For a person: only the first warp lands where asked, so report where the clock is and each market's stage.
    const target = to === 'resolved' ? (await chainNow() > tau + 360n ? await chainNow() : tau + 360n) + 960n : stages[to];
    if (target === undefined) throw new Error('to: wind-down | reduce-only | halt | resolved');
    if (await chainNow() < target) await advance(target + 1n);
    return { to, clock: String(await chainNow()), stages: Object.fromEntries(await Promise.all(markets.map(async (m) => [m.name, await stage(m)]))) };
  } });
writeStack({ ready: true, controlUrl, mode });
log(`stack ready; control ${controlUrl}`);

if (mode === 'scenarios') try {
  const result: Record<string, unknown> = {};
  const people = new Map<string, { s: KeyPairSigner; t: SolanaTrader }>();
  // Trades: each trader funds, deposits, allocates and takes the makers' quotes with an IOC order.
  for (const m of markets) for (const tr of table[m.name].trades) {
    const s = await newKey(), t = await traderFor(m, s), who = `${m.name}/${tr.trader}`;
    await fund(s.address, BigInt(tr.deposit));
    await sendAs(s, [t.deposit(BigInt(tr.deposit))]);
    await sendAs(s, [t.allocate(BigInt(tr.deposit))]);
    log(`${who}: funded, deposited and allocated ${tr.deposit} atoms`);
    const sig = await sendAs(s, [t.placeOrder({ kind: 1, isBuy: tr.isBuy, reduceOnly: false, tick: tr.tick, size: BigInt(tr.lots), maxFills: 8, expirySlot: 0n })]);
    const fills = (await transactionEngineEvents(rpc as never, sig as never)).filter((e) => e.eventName === 'Fill');
    log(`${who}: IOC ${tr.isBuy ? 'buy' : 'sell'} ${tr.lots} lots at ${tr.tick}: ${fills.length} fills (${sig})`);
    if (!fills.length) throw new Error(`${who}: the IOC order filled nothing`);
    people.set(`${m.name}/${tr.trader}`, { s, t });
  }
  // Native market, before the warp (issuance is open while trading): split, buy YES on the book, merge (the table's hand
  // arithmetic gives every balance); the YES left is redeemed after resolution.
  const nativeUser = books ? await newKey() : undefined;
  const nativeAccounts = async () => {
    const [usdc, yes, no] = await Promise.all([mint, books!.yesMint, books!.noMint].map(async (k) =>
      (await findAssociatedTokenPda({ owner: nativeUser!.address, mint: k, tokenProgram: TOKEN_PROGRAM_ADDRESS }))[0]));
    return { owner: nativeUser!, vault: books!.vault, collateral: mint, yes: books!.yesMint, no: books!.noMint,
      escrow: (await native.findEscrowPda({ marketId: Uint8Array.from(nativeMarket.id) }))[0],
      eventAuthority: (await getProgramDerivedAddress({ programAddress: native.EROS_NATIVE_PROGRAM_ADDRESS, seeds: ['__event_authority'] }))[0],
      program: native.EROS_NATIVE_PROGRAM_ADDRESS, usdc, yesAta: yes, noAta: no };
  };
  const nativeBalances = async () => { const a = await nativeAccounts();
    return { usdc: await balance(a.usdc), yes: await balance(a.yesAta), no: await balance(a.noAta) }; };
  const expectBalances = async (step: string, want: Record<string, number>) => {
    const got = await nativeBalances(); log(`${nativeMarket.name}: ${step}: USDC ${got.usdc}, YES ${got.yes}, NO ${got.no}`);
    for (const k of ['usdc', 'yes', 'no'] as const) if (got[k] !== BigInt(want[k]!)) throw new Error(`${nativeMarket.name}: ${step}: ${k} ${got[k]}, expected ${want[k]}`);
  };
  if (books) {
    const n = table[nativeMarket.name].native, a = await nativeAccounts();
    await fund(nativeUser!.address, BigInt(n.fund));
    const { getCreateAssociatedTokenIdempotentInstruction } = await import('@solana-program/token');
    await sendAs(nativeUser!, [...[books.yesMint, books.noMint].map((k, i) => getCreateAssociatedTokenIdempotentInstruction({ payer: nativeUser!, ata: i ? a.noAta : a.yesAta, owner: nativeUser!.address, mint: k })),
      native.getSplitInstruction({ owner: a.owner, vault: a.vault, collateral: a.collateral, yes: a.yes, no: a.no, escrow: a.escrow, collateralFrom: a.usdc,
        yesTo: a.yesAta, noTo: a.noAta, market: address(nativeMarket.market), eventAuthority: a.eventAuthority, program: a.program, atoms: BigInt(n.split) })]);
    await expectBalances('split', n.afterSplit);
    await sendAs(nativeUser!, [obx.placeTakeOrder(books.yes, nativeUser!, a.yesAta, a.usdc, { side: ob.Side.Bid, priceLots: BigInt(n.buyTick),
      maxBaseLots: BigInt(n.buyLots), maxQuoteLotsIncludingFees: BigInt(n.buyTick * n.buyLots), orderType: ob.PlaceOrderType.ImmediateOrCancel, limit: 16 })]);
    await expectBalances('bought YES', n.afterBuy);
    await sendAs(nativeUser!, [native.getMergeInstruction({ owner: a.owner, vault: a.vault, collateral: a.collateral, yes: a.yes, no: a.no, escrow: a.escrow,
      yesFrom: a.yesAta, noFrom: a.noAta, collateralTo: a.usdc, eventAuthority: a.eventAuthority, program: a.program, atoms: BigInt(n.merge) })]);
    await expectBalances('merged', n.afterMerge);
  }
  // Liquidation, in real time before the warp (leverage needs live price windows): once the keeper has promoted pricing
  // (fast startup) and the market admits leverage, a trader opens a position larger than its collateral backs, the INDEX
  // falls, and the keeper must liquidate it.
  const i256 = (b: ReadonlyUint8Array) => { const v = Buffer.from(b).readBigUInt64LE(0) | (Buffer.from(b).readBigUInt64LE(8) << 64n)
    | (Buffer.from(b).readBigUInt64LE(16) << 128n) | (Buffer.from(b).readBigUInt64LE(24) << 192n); return v >= 1n << 255n ? v - (1n << 256n) : v; };
  for (const m of markets.filter((x) => table[x.name].liquidation)) {
    const l = table[m.name].liquidation, who = `${m.name}/${l.trader}`;
    let seen = 0;
    await until(`${m.name}: leverage admitted (pricing promoted by the keeper)`, async () => {
      const c = await view(engine.getViewRiskContextInstruction(await core(m)) as never, engine.getViewRiskContextReturnDecoder());
      if (Date.now() - seen > 60_000) {
        // Promotion needs the index, basis and perp windows all valid (eros-math pricing_transition): show each.
        seen = Date.now();
        const twap = async (name: string, ix: Instruction, dec: unknown) => { const t = await view(ix as never, dec as never) as { available: boolean; twapWad: ReadonlyUint8Array; coveredSecs: ReadonlyUint8Array };
          return `${name} ${t.available ? 'ok' : 'no'} (${i256(t.twapWad)} wad, ${i256(t.coveredSecs)} s)`; };
        const k = { ...await core(m), end: await chainNow() };
        // Engine events of this market by kind (from the CP11 indexer), to show what keeps the makers' quotes from resting.
        const kinds: Record<string, number> = {};
        try {
          const r = await (await fetch(`http://127.0.0.1:${indexerPort}/v1/graphql`, { method: 'POST', headers: { 'content-type': 'application/json' },
            body: JSON.stringify({ query: `{ TradingEvent(where: {engineBase58: {_eq: "${m.market}"}}, limit: 5000) { kind } }` }) })).json() as { data?: { TradingEvent: { kind: string }[] } };
          for (const e of r.data?.TradingEvent ?? []) kinds[e.kind] = (kinds[e.kind] ?? 0) + 1;
        } catch (e) { kinds.error = 1; }
        log(`${m.name}: engine events ${JSON.stringify(kinds)}`);
        // The sampler's last transactions on this market: depth captures and recorded perp samples (valid or not).
        const sigs = await rpc.getSignaturesForAddress(roles.sampler!.address, { limit: 30 }).send();
        const samples: string[] = [];
        for (const g of sigs) {
          const events = await transactionEngineEvents(rpc as never, g.signature as never).catch(() => []);
          for (const e of events as { eventName: string; args: Record<string, unknown> }[])
            if (/BookDepthCaptured|PerpObservationRecorded/.test(e.eventName)) samples.push(`${e.eventName} ${JSON.stringify(e.args, big)}`);
        }
        log(`${m.name}: sampler events (newest first, all markets): ${samples.slice(0, 8).join(' | ').slice(0, 2400)}`);
        const depth = await view(engine.getViewBookDepthInstruction({ ...await core(m), book: address(m.book) }) as never, engine.getViewBookDepthReturnDecoder());
        log(`${m.name}: book depth ${JSON.stringify(depth, (k, v) => v instanceof Uint8Array ? i256(v).toString() : typeof v === 'bigint' ? String(v) : v)}`);
        log(`${m.name}: pricing mode ${c.pricingMode}, admission ${c.admission}; ${await twap('index', engine.getViewIndexTwapInstruction(k), engine.getViewIndexTwapReturnDecoder())}, `
          + `${await twap('perp', engine.getViewPerpTwapInstruction(k), engine.getViewPerpTwapReturnDecoder())}, ${await twap('basis', engine.getViewBasisTwapInstruction(k), engine.getViewBasisTwapReturnDecoder())}`);
      }
      return c.admission === 2; });
    const s = await newKey(), t = await traderFor(m, s);
    await fund(s.address, BigInt(l.deposit));
    await sendAs(s, [t.deposit(BigInt(l.deposit))]);
    await sendAs(s, [t.allocate(BigInt(l.deposit))]);
    const sig = await sendAs(s, [t.placeOrder({ kind: 1, isBuy: true, reduceOnly: false, tick: l.tick, size: BigInt(l.lots), maxFills: 8, expirySlot: 0n })]);
    const fills = (await transactionEngineEvents(rpc as never, sig as never)).filter((e) => e.eventName === 'Fill');
    if (!fills.length) throw new Error(`${who}: the leveraged IOC order filled nothing`);
    // The trader index was created by this allocate; the reads are at finalized, so wait for it.
    const id = await until(`${who}: trader index finalized`, async () => (await admin.reads({ address: t.accounts.traderIndex,
      decoder: engine.getTraderIndexDecoder(), expectedOwner: engine.EROS_ENGINE_PROGRAM_ADDRESS })).data.id);
    const account = () => view(t.accountRisk(id) as never, engine.getViewAccountRiskReturnDecoder());
    const before = await account();
    log(`${who}: ${l.deposit} atoms back ${i256(before.positionLots)} lots (IM ${i256(before.imQ)} Q, MM ${i256(before.mmQ)} Q); INDEX falls to ${l.indexTo}`);
    // The INDEX steps down 0.030 every 130 s to `indexTo`, as the CP06 liquidation_cascade scenario does: at most three
    // steps (0.090) fall in any 300 s, under the 0.10-in-300 s movement guard that would make the market reduce-only and
    // stop the makers' quotes (a minute per step tripped it, CP14). The Python reference (`reference/b`, the calibrated
    // 5x fixture) sizes the row: 75,372 atoms is the least deposit `safe_taker_cap` admits for all 250 lots at the 540
    // limit and a 0.500 mark; the row adds 10% of IM (81,910). Filled at 0.510, the position is below MM once the mark is
    // under 0.3488, so `indexTo` 0.290 leaves room for the mark to lag the INDEX.
    const target = BigInt(Math.round(Number(l.indexTo) * 1000)) * 10n ** 15n, step = 30n * 10n ** 15n;
    let shown = 0, stepped = 0;
    const after = await until(`${m.name}: ${l.trader} liquidated by the keeper`, async () => {
      const price = prices.get(m.name) ?? 500n * 10n ** 15n;
      if (price > target && Date.now() - stepped > 130_000) { stepped = Date.now(); prices.set(m.name, price - step < target ? target : price - step); }
      const a = await account();
      if (Date.now() - shown > 60_000) { shown = Date.now(); log(`${who}: INDEX ${prices.get(m.name)}, position ${i256(a.positionLots)}, mark equity ${i256(a.markEquityQ)} Q, MM ${i256(a.mmQ)} Q, status ${a.status}`); }
      return i256(a.positionLots) < i256(before.positionLots) ? a : undefined; }, 1_500_000); // seven 0.030 steps, then the mark and the keeper
    log(`${who}: liquidated from ${i256(before.positionLots)} to ${i256(after.positionLots)} lots`);
    result[m.name] = { market: m.market, liquidated: true, positionBefore: String(i256(before.positionLots)), positionAfter: String(i256(after.positionLots)) };
  }
  // The exact moment, then the services do every keeper and resolution step on the still clock.
  if (moment) await advanceInto(...moment);
  const seen: Record<string, number> = {};
  for (const m of markets) seen[m.name] = await stage(m);
  // Reduce-only (the companion row): the position-increasing order is refused, the reducing one admitted.
  for (const m of markets.filter((x) => table[x.name].reduceOnly)) {
    if (seen[m.name] !== 3) throw new Error(`${m.name}: stage ${seen[m.name]} at the exact moment, expected 3 (reduce-only)`);
    const p = people.get(`${m.name}/${table[m.name].reduceOnly}`)!;
    // After the warp every order is refused until the keeper rolls the ended accounting epoch over (BadStage) and a fresh
    // INDEX observation gives the market an admission mode again (InvalidPriceOrSize while it is None).
    let shown = 0;
    const ready = await until(`${m.name}: accounting rolled over, floor reconciled and admission open after the warp`, async () => {
      // Accounting rolled over and the backing-floor sweep reconciled (from T - 12 h every action needs it).
      const risk = await view(engine.getViewMarketRiskInstruction(await core(m)) as never, engine.getViewMarketRiskReturnDecoder());
      if (risk.accountingState !== 0 || (risk.pendingWork & 3) !== 0) return undefined;
      const c = await view(engine.getViewRiskContextInstruction(await core(m)) as never, engine.getViewRiskContextReturnDecoder());
      if (Date.now() - shown > 60_000) { shown = Date.now(); log(`${m.name} pricing context: ${JSON.stringify({ economicTime: c.economicTime, stage: c.stage,
        pricingMode: c.pricingMode, indexOk: c.indexOk, markOk: c.markOk, admission: c.admission, halted: c.halted, fundingFreshThrough: c.fundingFreshThrough }, big)}`); }
      return c.admission !== 0 ? c : undefined; });
    log(`${m.name}: admission ${ready.admission}, index ${ready.indexOk ? 'ok' : 'stale'}, mark ${ready.markOk ? 'ok' : 'stale'}`);
    const order = (isBuy: boolean, reduceOnly: boolean) => [p.t.placeOrder({ kind: 1, isBuy, reduceOnly, tick: isBuy ? 540 : 460, size: 500n, maxFills: 8, expirySlot: 0n })];
    // The refusal reason: the program error from simulation, or the engine's OrderRejected code (eros-math RejectCode).
    const refusal = async (ixs: Instruction[]) => { const sim = await simulateInstructions(rpc, p.s.address, ixs);
      if (sim.err) return `simulation: ${sim.logs.filter((l) => /Error|failed/.test(l)).slice(-2).join(' | ')}`;
      const rejected = (await transactionEngineEvents(rpc as never, await sendAs(p.s, ixs) as never)).find((e) => e.eventName === 'OrderRejected');
      return rejected ? `OrderRejected reason ${String(rejected.args.reason)}` : ''; };
    const increaseWhy = await refusal(order(true, false)), reduceWhy = await refusal(order(false, true));
    const increase = !!increaseWhy, reduce = !!reduceWhy;
    log(`${m.name}: stage 3; increasing order refused: ${increaseWhy || 'no'}; reducing order refused: ${reduceWhy || 'no'}`);
    if (!increase || reduce) throw new Error(`${m.name}: in reduce-only the increasing order must be refused and the reducing one admitted`);
    result[m.name] = { market: m.market, stage: 3, increaseRefused: increase, reduceAdmitted: !reduce, claims: [] };
  }
  for (const m of resolving) await until(`${m.name}: halted by the keeper`, async () => (await settlement(m)).halted);
  // L2 rows: the keeper's request opens L2 (no feed), the panel runner submits the real models' result, which routes to
  // review (placeholder calibration: every confidence maps to 0.49, below the high-confidence bar). The committee then
  // proposes the table's outcome through the shipped committee console: two members sign, the relayer submits.
  for (const m of panelRows) {
    let shownPanel = 0;
    await until(`${m.name}: panel result accepted, in committee review`, async () => {
      const r = await resolution(m);
      if (Date.now() - shownPanel > 60_000) { shownPanel = Date.now();
        // The panel runner logs only errors: its evidence and panel records show what it has done.
        let files: string[] = []; try { files = readdirSync(snapshots); } catch { /* not written yet */ }
        log(`${m.name}: resolution state ${r.state}, attempts ${r.attempts}; panel files: ${files.join(', ') || 'none'}`); }
      return r.state === 5; }, 1_200_000);
    const record = readdirSync(snapshots).filter((n) => n.endsWith('.panel.json')).map((n) => JSON.parse(readFileSync(join(snapshots, n), 'utf8')))
      .find((r) => r.marketId.toLowerCase() === `0x${Buffer.from(m.id).toString('hex')}`);
    log(`${m.name}: panel ${JSON.stringify(record.outcomes.map((o: { model: string; label: string; confidence: number }) => [o.model, o.label, o.confidence]))}, calibrated ${record.calibratedBps}`);
    const relayer = keyFile('committee-relayer', roles['committee-relayer']!.bytes);
    const cli = async (member: number | undefined, ...args: string[]) => (await promisify(execFile)(node, ['--import', tsx, 'src/solana-main.ts', ...args], {
      cwd: join(root, 'oracle/services/committee-console'), env: { ...process.env, SNAPSHOT_DIR: snapshots, SOLANA_SERVICE_CONFIG: config('committee-console',
        { ...common, role: 'committee-console', keypair: relayer, ...(member === undefined ? {} : {
          committeeKeypair: keyFile(`committee-${member}`, f.committee[member]), committeeAddress: (await signer(f.committee[member])).address }) }) } })).stdout;
    const input = join(keys, `${m.name}-proposal.json`), bundle = join(keys, `${m.name}-bundle.json`);
    writeFileSync(input, JSON.stringify({ marketId: record.marketId, outcome: table[m.name].outcome, evidenceHash: record.evidenceHash,
      evidenceURI: record.evidenceURI, noteHash: keccak256(toBytes(`CP13 committee review: ${table[m.name].panel.note}`)) }), { mode: 0o600 });
    writeFileSync(bundle, await cli(undefined, 'new', input), { mode: 0o600 });
    for (const member of [0, 1]) log(`${m.name}: committee ${(await cli(member, 'sign', bundle)).replace(/\s+/g, ' ')}`);
    // `submit` waits for finality (up to 2 min) and exits 0 when the proposal landed or is still in flight (it prints
    // "pending"); rerunning it resumes the same journal record without resending, so no entry is left pending.
    log(`${m.name}: committee submit ${(await cli(undefined, 'submit', bundle)).replace(/\s+/g, ' ')}`);
    await until(`${m.name}: committee proposal recorded`, async () => (await resolution(m)).proposed !== 0);
    log(`${m.name}: committee journal ${(await cli(undefined, 'submit', bundle)).replace(/\s+/g, ' ')}`);
  }
  // The keeper requests resolution; the CRE listener runs the real CRE CLI simulation, which delivers the L1 report.
  for (const m of resolving) await until(`${m.name}: resolution proposed`, async () => (await resolution(m)).proposed !== 0);
  // The keeper bonds each proposal (assertProposal); its liveness runs from that moment, and on the still clock only the next
  // warp can pass it, so every resolving market's assertion is live (finalized) before that warp.
  for (const m of resolving) await until(`${m.name}: proposal asserted`, async () => (await resolution(m)).assertionId.some((b) => b !== 0));
  // Disputed rows: a scripted disputer posts the assertion's bond in the venue during liveness, and the venue arbiter
  // answers (the table's `truthful`). An upheld assertion settles at once, paying the disputer's bond to the asserter.
  const disputes: Record<string, unknown> = {};
  for (const m of resolving.filter((x) => table[x.name].dispute)) {
    const [assertion] = await getProgramDerivedAddress({ programAddress: venue.EROS_VENUE_PROGRAM_ADDRESS, seeds: ['assertion', (await resolution(m)).assertionId] });
    const row = () => admin.reads({ address: assertion, decoder: venue.getAssertionDecoder(), expectedOwner: venue.EROS_VENUE_PROGRAM_ADDRESS }).then((r) => r.data);
    const bond = (await row()).bond, disputer = await newKey();
    await fund(disputer.address, bond);
    const [disputerToken] = await findAssociatedTokenPda({ owner: disputer.address, mint, tokenProgram: TOKEN_PROGRAM_ADDRESS });
    const eventAuthority = (await getProgramDerivedAddress({ programAddress: venue.EROS_VENUE_PROGRAM_ADDRESS, seeds: ['__event_authority'] }))[0];
    const disputeSig = await sendAs(disputer, [await venue.getDisputeInstructionAsync({ payer: disputer, payerToken: disputerToken, assertion, eventAuthority, program: venue.EROS_VENUE_PROGRAM_ADDRESS })]);
    const after = await balance(disputerToken);
    if (after !== 0n) throw new Error(`${m.name}: the disputer kept ${after} atoms after posting the ${bond}-atom bond`);
    const truthful = table[m.name].dispute.truthful, arbiter = await signer(f.arbiter);
    const [venueConfig] = await getProgramDerivedAddress({ programAddress: venue.EROS_VENUE_PROGRAM_ADDRESS, seeds: ['venue'] });
    const arbiterSig = await sendAs(arbiter, [venue.getArbiterResolveInstruction({ arbiter, venue: venueConfig, assertion, eventAuthority, program: venue.EROS_VENUE_PROGRAM_ADDRESS, truthful })]);
    // The reads are at finalized: wait for the arbiter's answer to finalize.
    const a = await until(`${m.name}: dispute and answer finalized`, async () => { const r = await row(); return r.resolved ? r : undefined; });
    log(`${m.name}: disputed with a ${bond}-atom bond (${disputeSig}); arbiter answered truthful=${truthful} (${arbiterSig}); resolved ${a.resolved}`);
    if (!a.resolved || a.disputer !== disputer.address) throw new Error(`${m.name}: the venue did not record the dispute and its answer`);
    disputes[m.name] = { assertion, bond: String(bond), disputer: disputer.address, disputerToken, truthful, disputeSig, arbiterSig };
  }
  if (resolving.length) {
    log('resolutions proposed');
    // Past the 900 s L1 and 1,200 s reviewed liveness (this warp may land hours late; the void deadline is ~T + 59 h): the
    // keeper finalizes.
    await advanceInto(await chainNow() + 1_260n, tau + 200_000n);
  }
  const outcomes = { 1: 'NO', 2: 'YES', 3: 'INVALID' } as Record<number, string>;
  for (const m of resolving) {
    const s = await until(`${m.name}: claims enabled`, async () => { const v = await settlement(m); return v.claimsEnabled ? v : undefined; });
    const outcome = outcomes[s.finalOutcome];
    if (outcome !== table[m.name].outcome) throw new Error(`${m.name}: final outcome ${outcome}, expected ${table[m.name].outcome}`);
    const claims = [];
    for (const [key, p] of people) {
      if (!key.startsWith(`${m.name}/`)) continue;
      const [ownerToken] = await findAssociatedTokenPda({ owner: p.s.address, mint, tokenProgram: TOKEN_PROGRAM_ADDRESS });
      const claim = engine.getClaimInstruction({ ...p.t.core, owner: p.s, global: (await engine.findGlobalPda())[0],
        collateralVault: (await engine.findCollateralVaultPda())[0], vaultToken: (await engine.findVaultTokenPda())[0], mint, ownerToken });
      const before = BigInt((await rpc.getTokenAccountBalance(ownerToken).send()).value.amount);
      const signature = await sendAs(p.s, [claim]);
      const after = BigInt((await rpc.getTokenAccountBalance(ownerToken).send()).value.amount);
      const again = await simulateInstructions(rpc, p.s.address, [claim]);
      if (!again.err) throw new Error(`${key}: a second claim was accepted`);
      const expected = table[m.name].trades.find((x: { trader: string }) => `${m.name}/${x.trader}` === key)?.paid;
      if (expected === undefined || after - before !== BigInt(expected)) throw new Error(`${key}: claim paid ${after - before} atoms, expected ${expected} (hand arithmetic in the table)`);
      claims.push({ trader: key, owner: p.s.address, paidAtoms: String(after - before), signature, secondClaimRefused: true });
    }
    const d = disputes[m.name] as { disputerToken: Address; truthful: boolean } | undefined;
    if (d) {
      // Upheld: the bond went to the asserter, so the disputer's account stays empty after settlement.
      const left = await balance(d.disputerToken);
      if (d.truthful && left !== 0n) throw new Error(`${m.name}: the disputer holds ${left} atoms after losing the dispute`);
    }
    result[m.name] = { market: m.market, outcome, stage: seen[m.name], claims, ...(d ? { dispute: d } : {}) };
  }
  if (books) {
    // After resolution the vault syncs the engine's final price (anyone may call it); the YES and NO left redeem at it.
    const n = table[nativeMarket.name].native, a = await nativeAccounts(), left = await nativeBalances();
    await sendAs(nativeUser!, [native.getSyncResolutionInstruction({ vault: a.vault, market: address(nativeMarket.market), eventAuthority: a.eventAuthority, program: a.program })]);
    await sendAs(nativeUser!, [native.getRedeemInstruction({ owner: a.owner, vault: a.vault, collateral: a.collateral, yes: a.yes, no: a.no, escrow: a.escrow,
      yesFrom: a.yesAta, noFrom: a.noAta, collateralTo: a.usdc, eventAuthority: a.eventAuthority, program: a.program, yesAtoms: left.yes, noAtoms: left.no })]);
    await expectBalances('redeemed', n.afterRedeem);
    result[`${nativeMarket.name} (native)`] = { vault: books.vault, balances: n.afterRedeem };
  }
  // The services keep running through the audit, so every operation in flight reaches a final state in its journal.
  writeFileSync(join(out, 'cp13-result.json'), JSON.stringify({ passed: true, segments: segment + 1, forwarder: f.forwarder, scenarios: result }, null, 2) + '\n', { mode: 0o600 });
  writeStack({ ready: true, controlUrl, mode, done: true });
  at('scenarios passed; result in tmp/solana-dev/cp13-result.json; the audit runs on the live stack');
} catch (e) { log('scenario failed:', (e as Error).stack ?? e); process.exit(1); }
// Wait until stopped (local_stack.py sends SIGTERM to the whole process group).
await new Promise(() => setInterval(() => {}, 60_000));
