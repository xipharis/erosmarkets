// CP14: lists one native-index perpetual from a market file (markets/<slug>.json), in the order the native tests use
// (solana/tests/native-tests/tests/native_lifecycle.rs, CP13 cp13.rs):
//   1. governed (Squads): evidence-host providers and the AI category;
//   2. native outcome vault (source = the engine market PDA), YES/NO OpenBook books, register_dex_markets;
//   3. index rules hash over the registered YES book (pricefeed dexRulesHash, the publisher's own rule);
//   4. stage the ListingPack, fund the bond (ASSERTION ledger), create_market, create and bind the large accounts;
//   5. bind the vault to the listed market;
//   6. stage the risk profile, fund and allocate the reserve, activate.
// Every step is recorded and re-checked on chain, so an interrupted run resumes. Expected values are not computed by
// the code under test: the registry decodes the staged pack and checks its hash; this tool then re-reads the listing
// through the services' own decoder and compares question, rules, allow-list and FeedSpec with the market file.
import {
  address, generateKeyPairSigner, getAddressEncoder, getProgramDerivedAddress, type Address, type Instruction,
  type KeyPairSigner, AccountRole, createNoopSigner,
} from '@solana/kit';
import { getCreateAccountInstruction, SYSTEM_PROGRAM_ADDRESS } from '@solana-program/system';
import { findAssociatedTokenPda, getCreateAssociatedTokenIdempotentInstruction, TOKEN_PROGRAM_ADDRESS } from '@solana-program/token';
import { keccak_256 } from '@noble/hashes/sha3';
import * as engine from '@eros/solana-clients/engine';
import * as oracle from '@eros/solana-clients/oracle';
import * as venue from '@eros/solana-clients/venue';
import * as native from '@eros/solana-clients/native';
import * as ob from '@eros/solana-clients/openbook';
import * as obx from '@eros/solana-clients/openbook-ix';
import { Connection, PublicKey } from '@solana/web3.js';
import { createHash } from 'node:crypto';
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { REPO, DECISIONS, type Role } from './env.ts';
import { done, value, type DeploymentRecord } from './record.ts';
import type { Sender } from './chain.ts';
import { governed, keypair, type Squads } from './squads.ts';
import { encodeListingPack, u256le, type ListingText } from './listing-pack.ts';
import { tsdbFeed, type TsdbBinding } from '../../../../oracle/packages/feedspec/src/thesportsdb.ts';
import { specHash } from '../../../../oracle/packages/feedspec/src/hash.ts';
import { dexRulesHash } from '../../../../packages/pricefeed/src/native/dex.ts';
import { decodeRegistryListing } from '../../../../oracle/services/local-integration/src/solana-listing.ts';

export type MarketFile = {
  slug: string; question: string; rules: string;
  feed: { adapter: 'tsdb-nfl-v1'; binding: TsdbBinding };
  evidenceHosts: string[]; voidDeadline: number;
  ai: { models: [string, string, string]; category: string; highConfBps: number };
  uma: { minBond: number; bondBps: number; livenessL1: number; livenessAuto: number; livenessReviewed: number };
  l2DeadlineSecs: number; oiCapLots: number;
  engine: { deploymentCapX: number; depthNLots: number; maxSpreadWad: string; bootstrapBandWad: string; minOrderLots: number;
    maxOrderLots: number; maxLiqLotsPerSlot: number; maxTraders: number; bookCapacity: number; riskProfile: string };
  native: { issuanceCapAtoms: string };
  reserveAtoms: number;
};

export type MarketCtx = {
  s: Sender; r: DeploymentRecord; k: Record<Role, KeyPairSigner>; conn: Connection; squads: Squads; deployerKey: Uint8Array;
  step: (name: string, check: () => Promise<boolean>, run: () => Promise<{ signatures: string[]; values: Record<string, unknown> }>) => Promise<void>;
};

const keccak = (...parts: Uint8Array[]) => {
  const h = keccak_256.create();
  for (const p of parts) h.update(p);
  return h.digest();
};
const utf8 = (s: string) => new TextEncoder().encode(s);
const hex = (b: Uint8Array) => Buffer.from(b).toString('hex');
const enc = getAddressEncoder();
const pda = async (program: Address, ...seeds: (string | Uint8Array)[]) => (await getProgramDerivedAddress({ programAddress: program, seeds }))[0];
const eventAuthority = (program: Address) => pda(program, '__event_authority');
/** abi.encode-style word for a u64 (big-endian in the last 8 bytes), as the oracle's gate hash uses. */
const wordU64 = (v: number) => { const b = new Uint8Array(32); new DataView(b.buffer).setBigUint64(24, BigInt(v)); return b; };
const ZERO32 = new Uint8Array(32);
/** The oracle's engine-capture grace (eros-oracle-core ENGINE_CAPTURE_GRACE_SECS). */
const CAPTURE_GRACE_SECS = 3_600;
/** Engine large accounts (eros-engine state.rs): book_bytes(cap) = 48,320 + 88·cap, table_bytes(0), OBS, RESERVE. */
const bookBytes = (cap: number) => 48_320 + 88 * cap;
const TABLE_BYTES = 48, OBS_BYTES = 344_352, RESERVE_BYTES = 45_152;
const FAUCET_CAP_ATOMS = 100_000_000_000n;

export function loadMarket(slug: string): MarketFile {
  if (!/^[a-z0-9-]{3,64}$/.test(slug)) throw new Error('market slug: lower-case letters, digits and dashes');
  const m = JSON.parse(readFileSync(join(REPO, 'solana/scripts/devnet/markets', `${slug}.json`), 'utf8')) as MarketFile;
  if (m.slug !== slug) throw new Error(`markets/${slug}.json names slug ${m.slug}`);
  return m;
}

/** keccak256("eros-devnet:<slug>"): one fixed id per market file. */
export const marketIdOf = (slug: string) => keccak(utf8(`eros-devnet:${slug}`));

/** The oracle faucet (testnet build). Built by hand: the generated client's IDL comes from the build without it. */
async function faucetIx(usdc: Address, destination: Address, amount: bigint): Promise<Instruction> {
  const data = new Uint8Array(16);
  data.set(createHash('sha256').update('global:faucet').digest().subarray(0, 8), 0);
  new DataView(data.buffer).setBigUint64(8, amount, true);
  return { programAddress: oracle.EROS_ORACLE_PROGRAM_ADDRESS, data, accounts: [
    { address: (await oracle.findConfigPda())[0], role: AccountRole.READONLY },
    { address: usdc, role: AccountRole.WRITABLE },
    { address: destination, role: AccountRole.WRITABLE },
    { address: await pda(oracle.EROS_ORACLE_PROGRAM_ADDRESS, 'faucet'), role: AccountRole.READONLY },
    { address: TOKEN_PROGRAM_ADDRESS, role: AccountRole.READONLY },
  ] };
}

export async function listMarket(c: MarketCtx, slug: string) {
  const { s, r, k } = c;
  const m = loadMarket(slug);
  const d = k.deployer;
  const id = marketIdOf(slug);
  const tag = `market:${slug}`;
  const usdc = address(value(r, 'usdc-mint', 'mint'));
  const oracleId = oracle.EROS_ORACLE_PROGRAM_ADDRESS, engineId = engine.EROS_ENGINE_PROGRAM_ADDRESS, nativeId = native.EROS_NATIVE_PROGRAM_ADDRESS;
  const feed = tsdbFeed(m.feed.binding);
  const tau = BigInt(m.feed.binding.kickoff);
  if (m.evidenceHosts[0] !== new URL(feed.urlTemplate.replace('{id}', feed.urlParam)).host) throw new Error('evidenceHosts[0] must be the feed host');
  console.error(`market ${slug}  id ${hex(id)}  tau ${new Date(Number(tau) * 1000).toISOString()}`);

  // AI config: the panel runner's own hashes (as CP13): keccak of each model id, of the category prompt file, of the
  // placeholder calibration maps in their canonical JSON form, and of the category name.
  const prompt = readFileSync(join(REPO, 'oracle/services/panel-runner/src/prompts/templates', `${m.ai.category}.txt`));
  const maps = m.ai.models.map((model) => `{"breakpoints":[[0,0.49],[1,0.49]],"model":${JSON.stringify(model)}}`);
  const ai = {
    modelIdHashes: m.ai.models.map((x) => keccak(utf8(x))), promptHash: keccak(prompt),
    calibratorHash: keccak(utf8(`[${maps.join(',')}]`)), categoryId: keccak(utf8(m.ai.category)), highConfBps: m.ai.highConfBps,
  };
  const gateHash = keccak(...ai.modelIdHashes, ai.promptHash, ai.calibratorHash, wordU64(ai.highConfBps));

  // 1. Governed: one provider per evidence host, and the category with this gate (not validated: L2 results go to review).
  const gov = createNoopSigner(c.squads.vault.toBase58() as Address);
  const ev = await eventAuthority(oracleId);
  const globalsV = (await oracle.fetchOracleConfig(s.rpc, (await oracle.findConfigPda())[0])).data.globalsVersion;
  const globals = (await oracle.fetchGlobalsAccount(s.rpc, await pda(oracleId, 'globals', u32le(globalsV)))).data.globals;
  const actions = [];
  for (const host of m.evidenceHosts) {
    const hostHash = keccak(utf8(host));
    const provider = (await oracle.findProviderPda({ hostHash }))[0];
    if (await s.exists(provider)) continue;
    actions.push({ step: `provider:${host}`, label: `set_provider ${host}`, instructions: [await oracle.getSetProviderInstructionAsync({
      governance: gov, provider, eventAuthority: ev, program: oracleId, hostHash, host: utf8(host), allowed: true })] });
  }
  const category = (await oracle.findCategoryPda({ categoryId: ai.categoryId }))[0];
  if (!(await s.exists(category))) actions.push({ step: `category:${m.ai.category}`, label: `set_category ${m.ai.category}`,
    instructions: [await oracle.getSetCategoryInstructionAsync({ governance: gov, category, eventAuthority: ev, program: oracleId,
      categoryId: ai.categoryId, gateHash, u95Bps: globals.deltaPmaxBps, sampleN: globals.nMin, validated: false })] });
  if (actions.length) {
    const results = await governed(c.conn, keypair(c.deployerKey), c.squads, actions, DECISIONS.squadsTimeLockSeconds);
    for (const [i, o] of results.entries()) done(r, actions[i]!.step, o.signatures, { squadsTransactionIndex: o.index });
  }

  // 2. Native vault (source = the engine market PDA it will be bound to), then the YES/NO books.
  const engineMarket = await pda(engineId, 'market', id);
  const engineEv = await eventAuthority(engineId);
  const rulesHash = keccak(utf8(m.rules));
  const vault = (await native.findVaultPda({ marketId: id }))[0];
  await c.step(`${tag}:vault`, () => s.exists(vault), async () => {
    const t = await s.send(d, [await native.getCreateOutcomeVaultInstructionAsync({ payer: d, governance: d, collateral: usdc, marketId: id,
      rulesHash, scheduledT: tau, issuanceCap: u256le(BigInt(m.native.issuanceCapAtoms)) })], 'native create_outcome_vault');
    return { signatures: [t.signature], values: { vault, engineMarket } };
  });
  const v = (await native.fetchOutcomeVault(s.rpc, vault)).data;
  const registration = await pda(nativeId, 'native_dex_markets', id);
  await c.step(`${tag}:books`, () => s.exists(registration), async () => {
    const sigs: string[] = [], books: Record<string, Address> = {};
    for (const side of ['yes', 'no'] as const) {
      const [market, bids, asks, heap] = await Promise.all([0, 1, 2, 3].map(() => generateKeyPairSigner()));
      const create = async (signer: KeyPairSigner, space: number) => getCreateAccountInstruction({ payer: d, newAccount: signer,
        lamports: await s.rpc.getMinimumBalanceForRentExemption(BigInt(space)).send(), space, programAddress: ob.OPENBOOK_V2_PROGRAM_ADDRESS });
      const t = await s.send(d, [await create(bids!, ob.getBookSideSize()), await create(asks!, ob.getBookSideSize()), await create(heap!, ob.getEventHeapSize()),
        await obx.createNativeSpotMarket({ payer: d, market: market!, bids: bids!.address, asks: asks!.address, eventHeap: heap!.address,
          baseMint: side === 'yes' ? v.yes : v.no, quoteMint: usdc, collectFeeAdmin: d.address, name: `${side.toUpperCase()}/USDC` })], `openbook ${side} book`);
      sigs.push(t.signature); books[side] = market!.address;
    }
    const t = await s.send(d, [await native.getRegisterDexMarketsInstructionAsync({ payer: d, governance: d, vault, markets: registration,
      yesMarket: books.yes!, noMarket: books.no! })], 'native register_dex_markets');
    return { signatures: [...sigs, t.signature], values: { yesBook: books.yes, noBook: books.no, registration } };
  });
  const yesBook = address(value(r, `${tag}:books`, 'yesBook'));
  const yesMarket = (await ob.fetchMarket(s.rpc, yesBook)).data;

  // 3. Index: the publisher's source id and rules over the registered YES book.
  const clusterTag = Buffer.from(value(r, 'oracle-init', 'clusterTag'), 'hex');
  const sourceId = Buffer.from(keccak(utf8(`eros-devnet-index:${slug}`)));
  const pk = (a: Address) => new PublicKey(a);
  const indexRulesHash = dexRulesHash({ clusterTag, marketId: Buffer.from(id), sourceId, market: pk(yesBook), bids: pk(yesMarket.bids),
    asks: pk(yesMarket.asks), yes: pk(v.yes), no: pk(v.no), collateral: pk(usdc), vault: pk(vault), eventRulesHash: Buffer.from(rulesHash),
    scheduledT: tau, depthNLots: BigInt(m.engine.depthNLots), maxSpreadWad: BigInt(m.engine.maxSpreadWad) });

  // 4. The listing.
  const core = (await oracle.findCorePda({ marketId: id }))[0];
  // The pack is fixed on the first attempt (its listing time is recorded), so a resumed run stages the same bytes.
  await c.step(`${tag}:pack`, async () => r.steps[`${tag}:pack`] !== undefined, async () =>
    ({ signatures: [], values: { now: String(Math.floor(Date.now() / 1000)) } }));
  const now = BigInt(value(r, `${tag}:pack`, 'now'));
  const claimTemplate = JSON.parse(readFileSync(join(REPO, 'oracle/listings/example/pack.json'), 'utf8')).marketInput.claimTemplate as string;
  const text: ListingText = { question: m.question, rules: m.rules, claimTemplate, allowList: m.evidenceHosts,
    feed: { ...feed, authRef: ZERO32 } };
  const bond = BigInt(Math.max(m.uma.minBond, Number(DECISIONS.venueMinimumBondAtoms), Math.ceil(m.oiCapLots * 1000 * m.uma.bondBps / 10_000)));
  // Void deadline listed_at + voidSecs = the market file's deadline (the rules state it). listed_at >= now, so the
  // on-chain deadline is at or a few seconds after the stated one.
  const voidSecs = m.voidDeadline - Number(now);
  if (voidSecs > globals.maxVoidSecs || voidSecs < Number(tau - now) + CAPTURE_GRACE_SECS) throw new Error(`voidSecs ${voidSecs} outside the globals/engine bounds`);
  const listing = { marketId: id, windowStart: now, windowEnd: tau, tau, groupId: ZERO32, groupExclusive: false, hasFeed: true, ai,
    uma: { bondCurrency: usdc, ...m.uma }, l2DeadlineSecs: m.l2DeadlineSecs, voidSecs, monitor: k.monitor.address,
    oiCapLots: BigInt(m.oiCapLots), dryRunHash: keccak(utf8(`native-spot-perp-listing:${m.rules}`)),
    ambiguityLogHash: keccak(utf8('Eros perp on a native spot market\'s YES book: TheSportsDB Layer-1 feed; review route fallback; INVALID settles 0.5.')) };
  const e = m.engine;
  // Fields the registry fills (market id, registry, authorities, hashes, times) are zero: the all-zero address is the
  // system program's.
  const engineListing = { marketId: ZERO32, token: usdc, registry: SYSTEM_PROGRAM_ADDRESS, resolutionAuthority: SYSTEM_PROGRAM_ADDRESS,
    monitor: SYSTEM_PROGRAM_ADDRESS, governance: d.address, sourceHash: ZERO32, rulesHash: ZERO32, indexSourceId: sourceId,
    indexSigner: k['index-publisher'].address, indexRulesHash, scheduledT: 0n, listedAt: 0n, captureGraceSecs: 0n, voidSecs: 0n,
    minOrderLots: BigInt(e.minOrderLots), maxOrderLots: BigInt(e.maxOrderLots), maxLiqLotsPerSlot: BigInt(e.maxLiqLotsPerSlot),
    fallbackPriceWad: ZERO32, deploymentCapX: u256le(BigInt(e.deploymentCapX)), depthNLots: u256le(BigInt(e.depthNLots)),
    maxSpreadWad: u256le(BigInt(e.maxSpreadWad)), bootstrapBandWad: u256le(BigInt(e.bootstrapBandWad)), maxTraders: e.maxTraders,
    fallbackListed: 0, template: 0, fundingEnabled: 0 };
  const pack = encodeListingPack(listing, text, engineListing);
  const textPda = (await oracle.findTextPda({ marketId: id }))[0];
  // Staged: the MarketText holds exactly these bytes after its header.
  const staged = async () => {
    const a = await s.rpc.getAccountInfo(textPda, { encoding: 'base64', commitment: 'finalized' }).send();
    if (!a.value) return false;
    const body = Buffer.from(a.value.data[0], 'base64').subarray(oracle.getMarketTextSize());
    return body.length === pack.length && Buffer.from(pack).equals(body);
  };
  await c.step(`${tag}:text`, staged, async () => {
    const sigs: string[] = [];
    if (!(await s.exists(textPda)))
      sigs.push((await s.send(d, [await oracle.getBeginListingTextInstructionAsync({ lister: d, text: textPda, marketId: id, totalLen: pack.length })], 'begin_listing_text')).signature);
    for (let at = 0; at < pack.length; at += 768)
      sigs.push((await s.send(d, [await oracle.getStageListingChunkInstructionAsync({ lister: d, text: textPda, marketId: id, offset: at,
        bytes: pack.subarray(at, at + 768) })], `stage_listing_chunk ${at}`)).signature);
    if (!(await staged())) throw new Error('staged listing text does not match the pack');
    return { signatures: sigs, values: { packBytes: pack.length, textHash: hex(keccak(pack)) } };
  });
  // The bond: test USDC from the faucet into the treasury's ASSERTION ledger (once; recorded).
  const [ata] = await findAssociatedTokenPda({ owner: d.address, mint: usdc, tokenProgram: TOKEN_PROGRAM_ADDRESS });
  await c.step(`${tag}:bond`, async () => r.steps[`${tag}:bond`] !== undefined || await s.exists(core), async () => {
    const a = await s.send(d, [getCreateAssociatedTokenIdempotentInstruction({ payer: d, ata, owner: d.address, mint: usdc }),
      await faucetIx(usdc, ata, bond)], 'faucet bond');
    const b = await s.send(d, [await oracle.getDepositInstructionAsync({ from: d, fromToken: ata, eventAuthority: ev, program: oracleId,
      ledger: 0, amount: bond })], 'oracle deposit bond');
    return { signatures: [a.signature, b.signature], values: { bond: String(bond) } };
  });
  await c.step(`${tag}:listed`, () => s.exists(core), async () => {
    const config = (await oracle.fetchOracleConfig(s.rpc, (await oracle.findConfigPda())[0])).data;
    const create = await oracle.getCreateMarketInstructionAsync({ lister: d, globals: await pda(oracleId, 'globals', u32le(config.globalsVersion)),
      trustSet: await pda(oracleId, 'trust_set', u32le(config.activeTrustSetId)), venueConfig: (await venue.findVenuePda())[0], text: textPda,
      group: SYSTEM_PROGRAM_ADDRESS, engineGlobal: (await engine.findGlobalPda())[0], engineMarket, engineProgram: engineId, eventAuthority: ev, program: oracleId,
      marketId: id, textHash: keccak(pack), bookCapacity: m.engine.bookCapacity });
    // Rule 4: one provider PDA per allow-list host, in order.
    const providers = await Promise.all(m.evidenceHosts.map(async (h) => ({ address: (await oracle.findProviderPda({ hostHash: keccak(utf8(h)) }))[0], role: AccountRole.READONLY })));
    const t = await s.send(d, [{ ...create, accounts: [...create.accounts, ...providers] }], 'create_market');
    return { signatures: [t.signature], values: { marketId: hex(id), core, engineMarket, voidSecs, bookCapacity: m.engine.bookCapacity } };
  });
  const big = { traders: '' as Address, observations: '' as Address, reserve: '' as Address };
  await c.step(`${tag}:accounts`, async () => {
    const mk = (await engine.fetchMarketAccount(s.rpc, engineMarket)).data;
    return mk.book !== SYSTEM_PROGRAM_ADDRESS;
  }, async () => {
    const ks = await Promise.all([0, 1, 2, 3].map(() => generateKeyPairSigner()));
    const sizes = [bookBytes(m.engine.bookCapacity), TABLE_BYTES, OBS_BYTES, RESERVE_BYTES];
    const ixs: Instruction[] = [];
    for (const [i, kp] of ks.entries()) ixs.push(getCreateAccountInstruction({ payer: d, newAccount: kp!,
      lamports: await s.rpc.getMinimumBalanceForRentExemption(BigInt(sizes[i]!)).send(), space: sizes[i]!, programAddress: engineId }));
    ixs.push(await engine.getInitMarketAccountsInstructionAsync({ creator: d, market: engineMarket, book: ks[0]!.address,
      traders: ks[1]!.address, observations: ks[2]!.address, reserve: ks[3]!.address, eventAuthority: engineEv, program: engineId }));
    const t = await s.send(d, ixs, 'init_market_accounts');
    return { signatures: [t.signature], values: { book: ks[0]!.address, traders: ks[1]!.address, observations: ks[2]!.address, reserve: ks[3]!.address } };
  });
  for (const key of Object.keys(big) as (keyof typeof big)[]) big[key] = address(value(r, `${tag}:accounts`, key));
  const ep = { eventAuthority: engineEv, program: engineId };

  // Re-read the listing through the services' decoder and compare it with the market file.
  const coreData = (await oracle.fetchMarketCore(s.rpc, core)).data;
  const textAcct = await s.rpc.getAccountInfo((await oracle.findTextPda({ marketId: id }))[0], { encoding: 'base64', commitment: 'finalized' }).send();
  const listed = decodeRegistryListing(`0x${hex(id)}`, coreData, Buffer.from(textAcct.value!.data[0], 'base64'));
  if (listed.question !== m.question || listed.rules !== m.rules || listed.allowList.join(',') !== m.evidenceHosts.join(',')
    || specHash(listed.feed) !== specHash(feed)) throw new Error('listed market does not match the market file');

  // 5. Bind the vault to the listed market.
  await c.step(`${tag}:bound`, async () => {
    // OutcomeVault.engine is set by bind_market (default before); a vault bound to another market is a mismatch.
    const bound = (await native.fetchOutcomeVault(s.rpc, vault)).data.engine;
    if (bound !== engineMarket && bound !== '11111111111111111111111111111111') throw new Error(`native vault bound to ${bound}, not ${engineMarket}`);
    return bound === engineMarket;
  }, async () => {
    const t = await s.send(d, [native.getBindMarketInstruction({ config: (await native.findConfigPda())[0], vault, registryCore: core,
      market: engineMarket, eventAuthority: await eventAuthority(nativeId), program: nativeId })], 'native bind_market');
    return { signatures: [t.signature], values: {} };
  });

  // 6. Risk profile (engine governance = deployer), reserve, activation.
  const params = readFileSync(join(REPO, m.engine.riskProfile));
  await c.step(`${tag}:risk-profile`, async () => r.steps[`${tag}:risk-profile`] !== undefined, async () => {
    const sigs: string[] = [];
    for (let at = 0; at < params.length; at += 800)
      sigs.push((await s.send(d, [await engine.getWriteParamsInstructionAsync({ governance: d, market: engineMarket, offset: at,
        bytes: params.subarray(at, at + 800) })], `write_params ${at}`)).signature);
    sigs.push((await s.send(d, [engine.getStageRiskParamsInstruction({ governance: d, market: engineMarket, ...big, params: (await engine.findParamsPda({ market: engineMarket }))[0], ...ep })],
      'stage_risk_params')).signature);
    return { signatures: sigs, values: { profileSha256: createHash('sha256').update(params).digest('hex') } };
  });
  await c.step(`${tag}:active`, async () => r.steps[`${tag}:active`] !== undefined, async () => {
    const sigs: string[] = [];
    for (let left = BigInt(m.reserveAtoms); left > 0n; left -= FAUCET_CAP_ATOMS) {
      const amount = left < FAUCET_CAP_ATOMS ? left : FAUCET_CAP_ATOMS;
      sigs.push((await s.send(d, [await faucetIx(usdc, ata, amount)], 'faucet reserve')).signature);
    }
    sigs.push((await s.send(d, [await engine.getDepositInstructionAsync({ owner: d, mint: usdc, ownerToken: ata, atoms: BigInt(m.reserveAtoms), ...ep })],
      'engine deposit reserve')).signature);
    sigs.push((await s.send(d, [await engine.getAllocateReserveInstructionAsync({ owner: d, market: engineMarket, ...big, atoms: BigInt(m.reserveAtoms), ...ep })],
      'allocate_reserve')).signature);
    sigs.push((await s.send(d, [engine.getActivateMarketInstruction({ governance: d, market: engineMarket, ...big, ...ep })],
      'activate_market')).signature);
    return { signatures: sigs, values: { reserveAtoms: m.reserveAtoms } };
  });
  console.error(`market ${slug} listed and active: engine market ${engineMarket}`);
}

function u32le(n: number) { const b = new Uint8Array(4); new DataView(b.buffer).setUint32(0, n, true); return b; }
void enc;
