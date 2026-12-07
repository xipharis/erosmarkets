import assert from 'node:assert/strict';
import { createHash, createPublicKey, verify } from 'node:crypto';
import { mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import test from 'node:test';
import { Connection, Ed25519Program, Keypair, PublicKey, TransactionInstruction } from '@solana/web3.js';
import { IDL, OPENBOOK_PROGRAM_ID } from '@openbook-dex/openbook-v2';
import { summarizeBook } from '../src/book.js';
import { checkNativeMarket, decodeDexBook, decodeDexMarket, dexRulesHash, inspectDexSnapshot, readDexSnapshot } from '../src/native/dex.js';
import { encodeDexObservation, signDexObservation } from '../src/native/dex-observation.js';
import { arbitragePlan, breakerReady, quoteTicks } from '../src/native/dex-plans.js';
import { dexTradeResponse, fillLogs, heapFills, parseDexManifest } from '../src/native/dex-history.js';
import { SolanaTxJournal, SolanaTxService, type TxRecord } from '@eros/solana-tx';
import { durableNativeTransport, NativeKeeper } from '../src/native/dex-keeper.js';
import type { DexChain, DexSendPort } from '../src/native/dex-chain.js';

const fixtureDir = fileURLToPath(new URL('../../../../solana/tests/fixtures', import.meta.url));
const fixture = JSON.parse(readFileSync(resolve(fixtureDir, 'openbook-devnet-book.json'), 'utf8'));
const e = fixture.expected;
const [market, bids, asks] = (fixture.accounts as { address: string; owner: string; data: [string, string] }[])
  .map(a => ({ key: new PublicKey(a.address), owner: new PublicKey(a.owner), data: Buffer.from(a.data[0], 'base64') }));
if (!market || !bids || !asks) throw new Error('Missing shared devnet fixture accounts');
const header = decodeDexMarket(market);
const blockTime = BigInt(fixture.block_time);
const archived = { market, bids, asks, blockTime };
const pin = { market: market.key, baseMint: header.baseMint, quoteMint: header.quoteMint,
  scheduledT: blockTime + 1n, depthNLots: BigInt(e.depth_n_lots), maxSpreadWad: BigInt(e.max_spread_wad) };
const h = (s: string) => createHash('sha256').update(s).digest();

test('finalized_shared_book_prices_signs_or_withholds_the_existing_engine_packet', async () => {
  assert.equal(OPENBOOK_PROGRAM_ID.toBase58(), fixture.program_id);
  assert.equal(fixture.program_id, JSON.parse(readFileSync(resolve(fixtureDir, 'openbook-pin.json'), 'utf8')).program_id);
  // The SDK lowercases account initials; restore upstream IDL spelling before hashing.
  const upstreamIdl = { ...IDL, accounts: IDL.accounts.map(a => ({ ...a, name: a.name[0]!.toUpperCase() + a.name.slice(1) })) };
  assert.equal(createHash('sha256').update(JSON.stringify(upstreamIdl, null, 2) + '\n').digest('hex'),
    JSON.parse(readFileSync(resolve(fixtureDir, 'openbook-pin.json'), 'utf8')).idl_sha256);
  const zero = header.timeExpiry.muln(0), absent = { key: PublicKey.default };
  const native = { ...header, baseLotSize: zero.addn(1000), quoteLotSize: zero.addn(1), makerFee: zero, takerFee: zero,
    timeExpiry: zero, oracleA: absent, oracleB: absent, openOrdersAdmin: absent, consumeEventsAdmin: absent, closeMarketAdmin: absent };
  checkNativeMarket(native, header.baseMint, header.quoteMint);
  assert.throws(() => checkNativeMarket({ ...native, timeExpiry: zero.addn(1) }, header.baseMint, header.quoteMint), /REGISTERED_MARKET_IDENTITY/);
  const rpc = new Connection('http://127.0.0.1:8899');
  const wire = (a: typeof market) => ({ ...a, lamports: 1, executable: false, rentEpoch: 0 });
  rpc.getAccountInfoAndContext = async (key, commitment) => {
    assert.ok(key.equals(market.key)); assert.equal(commitment, 'finalized');
    return { context: { slot: fixture.context.slot - 1 }, value: wire(market) };
  };
  rpc.getMultipleAccountsInfoAndContext = async (keys, config) => {
    assert.deepEqual(keys.map(k => k.toBase58()), [market.key, bids.key, asks.key].map(k => k.toBase58()));
    assert.deepEqual(config, { commitment: 'finalized', minContextSlot: fixture.context.slot - 1 });
    return { context: { slot: fixture.context.slot }, value: [market, bids, asks].map(wire) };
  };
  rpc.getBlockTime = async slot => { assert.equal(slot, fixture.context.slot); return fixture.block_time; };
  assert.equal((await readDexSnapshot(rpc, market.key)).blockTime, blockTime);
  rpc.getBlockTime = async () => null;
  await assert.rejects(readDexSnapshot(rpc, market.key), /MISSING_BLOCK_TIME/);
  const data = decodeDexBook(header, bids.data, asks.data, blockTime, pin.depthNLots);
  const s = summarizeBook(data, pin.depthNLots, pin.maxSpreadWad, 'vwap');
  assert.deepEqual([header.baseLotSize, header.quoteLotSize, header.timeExpiry].map(x => x.toString()),
    [e.base_lot_size, e.quote_lot_size, e.time_expiry]);
  assert.deepEqual([data.bids[0]?.priceWad, data.asks[0]?.priceWad, s.impactBidWad, s.impactAskWad,
    s.priceWad, s.bidDepthLots, s.askDepthLots].map(String),
  [e.best_bid_wad, e.best_ask_wad, e.impact_bid_wad, e.impact_ask_wad, e.price_wad, e.bid_depth_lots, e.ask_depth_lots]);
  assert.equal(inspectDexSnapshot(archived, pin, blockTime * 1000n, null, 1n).status, 'DEGRADED');

  // A fresh replay changes ONLY market expiry. Published prices must match the archival arithmetic.
  const open = { ...archived, market: { ...market, data: Buffer.from(market.data) } };
  open.market.data.writeBigInt64LE(0n, 48);
  const inspect = (ms = blockTime * 1000n, last: bigint | null = null) => inspectDexSnapshot(open, pin, ms, last, 1n);
  assert.deepEqual([inspect().status, inspect().summary?.priceWad], ['COLLECTING', BigInt(e.price_wad)]);
  const outside = fixture.out_of_domain_case;
  const endpoint = { ...open, asks: { ...asks, data: Buffer.from(asks.data) } };
  endpoint.asks.data.writeBigUInt64LE(BigInt(outside.price_lots), outside.ask_node_offset + 16);
  const beyond = inspectDexSnapshot(endpoint, pin, blockTime * 1000n, null, 1n);
  assert.equal(beyond.prices?.priceWad, BigInt(e.price_wad));
  assert.equal(beyond.prices?.askDepthLots, BigInt(outside.ask_depth_lots));
  assert.equal(inspectDexSnapshot(endpoint, { ...pin, depthNLots: BigInt(outside.within_depth_n_lots) },
    blockTime * 1000n, null, 1n).reason, 'PRICE_OUT_OF_DOMAIN');
  for (const [ms, last, status] of [[-1n, null, 'DEGRADED'], [29_999n, null, 'COLLECTING'],
    [30_000n, null, 'DEGRADED'], [0n, blockTime, 'DEGRADED'], [0n, blockTime + 1n, 'QUARANTINED']] as const)
    assert.equal(inspect(blockTime * 1000n + ms, last).status, status);

  const thin = inspectDexSnapshot(open, { ...pin, depthNLots: 2_000_000n }, blockTime * 1000n, null, 1n);
  const wide = inspectDexSnapshot(open, { ...pin, maxSpreadWad: 0n }, blockTime * 1000n, null, 1n);
  const empty = Buffer.alloc(asks.data.length);
  asks.data.copy(empty, 0, 0, 8); empty[312] = 1;
  const one = inspectDexSnapshot({ ...open, asks: { ...asks, data: empty } }, pin, blockTime * 1000n, null, 1n);
  for (const result of [thin, wide, one]) {
    assert.equal(result.status, 'INVALID_DEPTH');
    assert.equal(result.prices?.priceWad, 0n);
    assert.equal(result.prices?.impactAskWad, 0n);
    assert.equal(result.prices?.bidDepthLots, BigInt(e.bid_depth_lots));
  }
  // Preserve one real leaf and rebuild its one-node root. The archived lot sizes are 10,000/100.
  const leafSide = (side: Buffer, tick: bigint, tif: number) => {
    const one = Buffer.from(side);
    const leafAt = Array.from({ length: 1024 }, (_, i) => 840 + 88 * i).find(at => side[at] === 2)!;
    side.copy(one, 840, leafAt, leafAt + 88);
    one.writeUInt32LE(0, 8); one.writeUInt32LE(1, 12); one.writeUInt32LE(1, 316); one.writeUInt32LE(0, 320);
    one.writeBigUInt64LE(tick, 856); one.writeBigInt64LE(10000n, 896);
    one.writeUInt16LE(tif, 842); one.writeBigUInt64LE(blockTime - 5n, 904);
    return one;
  };
  const crossed = { ...open, bids: { ...bids, data: leafSide(bids.data, 80n, 6) },
    asks: { ...asks, data: leafSide(asks.data, 79n, 0) } };
  assert.equal(inspectDexSnapshot(crossed, pin, blockTime * 1000n, null, 1n).reason, 'CROSSED_BOOK');
  crossed.bids.data.writeUInt16LE(5, 842);
  assert.equal(inspectDexSnapshot(crossed, pin, blockTime * 1000n, null, 1n).prices?.bidDepthLots, 0n);
  const bad = Buffer.from(bids.data); bad.writeUInt32LE(0, 840 + 24); // cycle at the fixed root
  assert.throws(() => decodeDexBook(header, bad, asks.data, blockTime, pin.depthNLots), /BOOK/);
  assert.equal(inspectDexSnapshot({ ...open, bids: asks }, pin, blockTime * 1000n, null, 1n).status, 'QUARANTINED');

  const rv = fixture.rules_vector;
  const field = (name: string) => Buffer.from(rv[name], 'hex');
  const rules = dexRulesHash({ clusterTag: field('cluster_tag'), marketId: field('market_id'), sourceId: field('source_id'),
    market: market.key, bids: bids.key, asks: asks.key, yes: header.baseMint, no: new PublicKey(field('no_mint')),
    collateral: header.quoteMint, vault: new PublicKey(field('vault')), eventRulesHash: field('event_rules_hash'),
    scheduledT: BigInt(e.time_expiry), depthNLots: pin.depthNLots, maxSpreadWad: pin.maxSpreadWad });
  assert.equal(rules.toString('hex'), rv.sha256);
  const valid = fixture.valid_packet;
  const liveRules = dexRulesHash({ clusterTag: field('cluster_tag'), marketId: field('market_id'), sourceId: field('source_id'),
    market: market.key, bids: bids.key, asks: asks.key, yes: header.baseMint, no: new PublicKey(field('no_mint')),
    collateral: header.quoteMint, vault: new PublicKey(field('vault')), eventRulesHash: field('event_rules_hash'),
    scheduledT: BigInt(valid.scheduled_t), depthNLots: pin.depthNLots, maxSpreadWad: pin.maxSpreadWad });
  assert.equal(liveRules.toString('hex'), valid.rules_sha256);
  assert.equal(encodeDexObservation({ marketId: field('market_id'), sourceId: field('source_id'), sequence: BigInt(valid.sequence),
    observedAt: blockTime, publishedAt: BigInt(valid.published_at), ...inspect().prices!, sourceRulesHash: liveRules }).toString('hex'), valid.hex);
  const packet = { marketId: field('market_id'), sourceId: field('source_id'), sequence: 17n, observedAt: blockTime,
    publishedAt: blockTime + 2n, ...thin.prices!, sourceRulesHash: rules };
  const encoded = encodeDexObservation(packet);
  assert.equal(encoded.length, 280);
  assert.equal(encoded.readBigUInt64LE(64), 17n);
  assert.equal(encoded.readBigUInt64LE(72), blockTime);
  assert.deepEqual(encoded.subarray(88, 184), Buffer.alloc(96));
  assert.equal(encoded.readBigUInt64LE(184), BigInt(e.bid_depth_lots));
  assert.equal(encoded.readBigUInt64LE(216), BigInt(e.ask_depth_lots));
  assert.deepEqual(encoded.subarray(248), rules);
  const signer = Keypair.generate(), engine = Keypair.generate().publicKey;
  const ix = signDexObservation(engine, field('cluster_tag'), encoded, signer);
  assert.ok(ix.programId.equals(Ed25519Program.programId));
  const domain = createHash('sha256').update(Buffer.concat([Buffer.from('eros:observation'), engine.toBuffer(),
    field('cluster_tag'), Buffer.from([1, 0, 0, 0])])).digest();
  const digest = createHash('sha256').update(domain).update(encoded).digest();
  const pub = createPublicKey({ key: Buffer.concat([Buffer.from('302a300506032b6570032100', 'hex'), signer.publicKey.toBuffer()]), format: 'der', type: 'spki' });
  const sigAt = ix.data.readUInt16LE(2), msgAt = ix.data.readUInt16LE(10);
  assert.deepEqual(ix.data.subarray(msgAt, msgAt + 32), digest);
  assert.ok(verify(null, digest, pub, ix.data.subarray(sigAt, sigAt + 64)));
  assert.throws(() => encodeDexObservation({ ...packet, sequence: 1n << 64n }));
});

test('native_operators_quote_trade_complete_sets_and_clear_only_a_stable_movement_breaker', async t => {
  assert.deepEqual(quoteTicks(501500000000000000n, 10n), { bid: 492n, ask: 512n });
  assert.throws(() => quoteTicks(1000000000000000n, 10n));
  assert.deepEqual(arbitragePlan('split-sell', 1n, { tick: 530n, lots: 1000n }, { tick: 480n, lots: 1250n }),
    { atoms: 1000000n, lots: 1000n, grossAtoms: 10000n });
  assert.throws(() => arbitragePlan('buy-merge', 1n, { tick: 480n, lots: 999n }, { tick: 510n, lots: 1000n }));
  assert.throws(() => arbitragePlan('buy-merge', 1n, { tick: 490n, lots: 1000n }, { tick: 510n, lots: 1000n }));
  assert.equal(breakerReady(1500n, 1200n, 300n, false, 400000000000000000n, 500000000000000000n), true);
  assert.equal(breakerReady(1500n, 1200n, 300n, true, 400000000000000000n, 500000000000000000n), false);
  assert.equal(breakerReady(1500n, 1200n, 300n, false, null, 500000000000000000n), false);
  for (const state of ['failed', 'pending-failure', 'expired', 'confirmed-unavailable'] as const) await t.test(state, async ctx => {
    const directory = mkdtempSync(join(tmpdir(), 'native-keeper-recovery-'));
    const keypair = Keypair.generate(), genesisHash = Keypair.generate().publicKey.toBase58();
    let record: TxRecord = { id: 'native:recovery', requestHash: '', signature: 'original-signature', wire: '',
      attempts: [], lastValidBlockHeight: 5n, status: state === 'failed' ? 'finalized' : 'pending',
      ...(state === 'failed' ? { outcome: 'failed' as const } : {}) };
    let resumed = 0;
    ctx.mock.method(SolanaTxJournal.prototype, 'list', () => [record]);
    ctx.mock.method(SolanaTxJournal.prototype, 'pending', () => ['pending', 'confirmed'].includes(record.status) ? [record] : []);
    ctx.mock.method(SolanaTxService.prototype, 'resume', async (_id: string, options: { rebuild?: boolean }) => {
      assert.equal(options?.rebuild, false, 'recovery must stop at the journal expiry proof without signing a replacement');
      resumed++;
      record = { ...record, ...(state === 'expired' ? { status: 'expired', outcome: 'expired' } :
        state === 'confirmed-unavailable' ? { status: 'confirmed' } : { status: 'finalized', outcome: 'failed' }) };
      return record;
    });
    const chain = { assertWritable() {}, setSendPort() {}, rpc: { rpcEndpoint: 'http://127.0.0.1:1',
      getGenesisHash: async () => genesisHash, getBlockHeight: async () => 6 } } as unknown as DexChain;
    const roles = [{ name: 'keeper', keypair, budget: { computeUnitMarginBps: 1000n, maxPriorityFeeMicroLamports: 0n,
      maxFeeLamports: 5000n, totalFeeLamports: 10000n, maxTransactions: 2n, minBalanceLamports: 0n } }];
    try {
      for (let restart = 0; restart < 2; restart++) (await durableNativeTransport(chain, directory, roles)).close();
      assert.equal(resumed, state === 'failed' ? 0 : state === 'confirmed-unavailable' ? 2 : 1);
      assert.equal(record.signature, 'original-signature', 'restart retains the terminal or unresolved original operation');
    } finally { rmSync(directory, { recursive: true, force: true }); }
  });
  await t.test('failed-send-is-terminal-across-passes', async ctx => {
    const directory = mkdtempSync(join(tmpdir(), 'native-keeper-pass-')), keypair = Keypair.generate();
    let port: DexSendPort, record: TxRecord | undefined, submitted = 0;
    ctx.mock.method(SolanaTxJournal.prototype, 'get', () => record);
    ctx.mock.method(SolanaTxService.prototype, 'submit', async ({ id }: { id: string }) => {
      submitted++;
      return record = { id, requestHash: '', status: 'finalized', outcome: 'failed', signature: 'failed-signature',
        wire: '', lastValidBlockHeight: 5n, attempts: [] };
    });
    ctx.mock.method(globalThis, 'fetch', async () => new Response('{"result":{"value":10000}}'));
    const chain = { assertWritable() {}, setSendPort(value: DexSendPort) { port = value; },
      send: (payer: Keypair, instructions: TransactionInstruction[], extra = []) => port(payer, instructions, extra), marketId: h('keeper'), engineId: keypair.publicKey,
      engineIdl: { instructions: [{ name: 'sample_perp', discriminator: [0] }] }, now: async () => 1n,
      engineState: async () => ({ halted: false, scheduledT: 10n, work: 1, epoch: 1n, cursor: 0n, keys: {} }),
      ix: () => new TransactionInstruction({ keys: [], programId: keypair.publicKey, data: Buffer.from([1]) }),
      rpc: { rpcEndpoint: 'http://127.0.0.1:1', getGenesisHash: async () => keypair.publicKey.toBase58(),
        getMultipleAccountsInfo: async () => [] } } as unknown as DexChain;
    const roles = [{ name: 'keeper', keypair, budget: { computeUnitMarginBps: 1000n, maxPriorityFeeMicroLamports: 0n,
      maxFeeLamports: 5000n, totalFeeLamports: 10000n, maxTransactions: 2n, minBalanceLamports: 0n } }];
    const runtime = await durableNativeTransport(chain, directory, roles);
    try {
      const keeper = new NativeKeeper(chain, keypair, keypair);
      for (let pass = 0; pass < 2; pass++) {
        const result = await keeper.pass(async () => []);
        assert.equal((result.operation as { outcome: string }).outcome, 'failed');
      }
      assert.equal(submitted, 1, 'the journal result prevents re-submitting a known terminal operation');
    } finally { runtime.close(); rmSync(directory, { recursive: true, force: true }); }
  });
});

test('configured_markets_report_only_successful_openbook_fill_logs_in_exact_units', async () => {
  const addresses = Array.from({length: 6}, () => Keypair.generate().publicKey);
  const [engine, vault, registration, y, n, maker] = addresses as [PublicKey, PublicKey, PublicKey, PublicKey, PublicKey, PublicKey];
  const manifest = { genesisHash: engine.toBase58(), markets: [{ engine: engine.toBase58(), vault: vault.toBase58(),
    registration: registration.toBase58(), marketId: h('paired').toString('hex') }] };
  assert.deepEqual(parseDexManifest(manifest), manifest);
  assert.throws(() => parseDexManifest({ ...manifest, markets: [...manifest.markets, ...manifest.markets] }));
  const event = Buffer.alloc(179);
  h('event:FillLog').copy(event, 0, 0, 8); y.toBuffer().copy(event, 8); event[40] = 0;
  event.writeBigUInt64LE(1700n, 43); maker.toBuffer().copy(event, 59);
  engine.toBuffer().copy(event, 115); event.writeBigInt64LE(501n, 163); event.writeBigInt64LE(9007199254740993n, 171);
  const data = 'Program data: ' + event.toString('base64');
  const match = Buffer.concat([h('event:TakerSignatureLog').subarray(0, 8), y.toBuffer(), Buffer.alloc(8)]);
  const dex = OPENBOOK_PROGRAM_ID.toBase58(), alien = maker.toBase58();
  const { fills: trades, matches } = fillLogs([`Program ${dex} invoke [1]`, `Program ${alien} invoke [2]`, data,
    `Program ${alien} success`, 'Program data: ' + match.toString('base64'), data, `Program ${dex} success`], dex, { yes: y.toBase58(), no: n.toBase58() });
  assert.deepEqual(matches, ['yes/0']);
  assert.equal(trades.length, 1);
  assert.deepEqual([trades[0]?.outcome, trades[0]?.tick, trades[0]?.lots, trades[0]?.maker, trades[0]?.takerBuy],
    ['yes', '501', '9007199254740993', maker.toBase58(), true]);
  assert.equal(fillLogs([`Program ${dex} invoke [1]`, data, `Program ${dex} failed: error`], dex,
    { yes: y.toBase58(), no: n.toBase58() }).fills.length, 0);
  const heap = Buffer.alloc(91288); heap.writeUInt16LE(1, 12);
  const at = 32;
  heap.writeBigUInt64LE(1700n, at + 8); maker.toBuffer().copy(heap, at + 24);
  engine.toBuffer().copy(heap, at + 64); heap.writeBigInt64LE(501n, at + 104); heap.writeBigInt64LE(9007199254740993n, at + 120);
  const held = heapFills(heap, 'yes');
  assert.deepEqual(held.map(f => [f.maker, f.tick, f.lots, f.heapSlot]), [[maker.toBase58(), '501', '9007199254740993', 0]]);
  heap.writeUInt16LE(1, 24);
  assert.throws(() => heapFills(heap, 'yes'), /BAD_HEAP/);
  let called = 0;
  const lookup = async (key: string) => { ++called; return key === engine.toBase58() ? { trades } : null; };
  assert.equal((await dexTradeResponse('../../rpc?url=http://other', lookup)).status, 404);
  assert.equal(called, 0);
  assert.equal((await dexTradeResponse(vault.toBase58(), lookup)).status, 404);
  const ok = await dexTradeResponse(engine.toBase58(), lookup);
  assert.equal(ok.headers.get('Cache-Control'), 'no-store');
  assert.deepEqual(await ok.json(), { trades });
  assert.equal((await dexTradeResponse(engine.toBase58(), async () => { throw new Error('rpc'); })).status, 503);
});
