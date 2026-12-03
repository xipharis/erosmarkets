// CP12 task 7: the generated @solana/kit OpenBook client (openbook/, scripts/generate-openbook.mjs) against the
// official OpenBook SDK that packages/pricefeed uses (its Anchor coder over the same pinned IDL). For every
// instruction the spot UI sends, both must produce identical data bytes and identical account lists (address, signer,
// writable, in order). The expected side is the SDK's, never the code under test.
import assert from 'node:assert/strict';
import { test } from 'node:test';
import { createRequire } from 'node:module';
import { readFileSync } from 'node:fs';
import { address, createNoopSigner, AccountRole, type Instruction } from '@solana/kit';
import * as ob from '../dist/openbook/index.js';
import * as ix from '../dist/openbook-ix.js';
import { bookLevels } from '../dist/openbook-book.js';
import { SYSTEM_PROGRAM_ADDRESS } from '@solana-program/system';

const pricefeed = createRequire(new URL('../../../packages/pricefeed/package.json', import.meta.url));
const anchor = pricefeed('@coral-xyz/anchor');
const { PublicKey, Connection, Keypair } = pricefeed('@solana/web3.js');
const { IDL } = pricefeed('@openbook-dex/openbook-v2');
const pin = JSON.parse(readFileSync(new URL('../../tests/fixtures/openbook-pin.json', import.meta.url), 'utf8'));
const programId = new PublicKey(pin.program_id);
const provider = new anchor.AnchorProvider(new Connection('http://127.0.0.1:9'), new anchor.Wallet(Keypair.generate()), {});
const program = new anchor.Program(IDL, programId, provider);

// Fixed, distinct keys (derived, so the test is deterministic).
const key = (n: number) => PublicKey.findProgramAddressSync([Buffer.from(`openbook-test-${n}`)], programId)[0];
const K = { owner: key(1), market: key(2), bids: key(3), asks: key(4), eventHeap: key(5), vault: key(6), user: key(7), oo: key(8),
  indexer: key(9), authority: key(10), base: key(11), quote: key(12), userBase: key(13), userQuote: key(14), referrer: key(15), payer: key(16) };
const k = (p: InstanceType<typeof PublicKey>) => address(p.toBase58());
const sdkShape = (ix: { programId: InstanceType<typeof PublicKey>; data: Buffer; keys: { pubkey: InstanceType<typeof PublicKey>; isSigner: boolean; isWritable: boolean }[] }) =>
  ({ program: ix.programId.toBase58(), data: Buffer.from(ix.data).toString('hex'), keys: ix.keys.map((m) => [m.pubkey.toBase58(), m.isSigner, m.isWritable]) });
const kitShape = (ix: Instruction) => ({ program: ix.programAddress as string, data: Buffer.from(ix.data ?? []).toString('hex'),
  keys: (ix.accounts ?? []).map((m) => [m.address as string, m.role === AccountRole.READONLY_SIGNER || m.role === AccountRole.WRITABLE_SIGNER,
    m.role === AccountRole.WRITABLE || m.role === AccountRole.WRITABLE_SIGNER]) });
const signer = (p: InstanceType<typeof PublicKey>) => createNoopSigner(k(p));
const BN = anchor.BN;

// OpenBook instructions from openbook-ix equal the official SDK: data bytes and accounts.
test('openbook_instructions_match_official_sdk', async () => {
  const none = { key: SYSTEM_PROGRAM_ADDRESS };
  const m = { address: k(K.market), data: { bids: k(K.bids), asks: k(K.asks), eventHeap: k(K.eventHeap), marketBaseVault: k(K.base),
    marketQuoteVault: k(K.quote), marketAuthority: k(K.authority), openOrdersAdmin: none, oracleA: none, oracleB: none } } as unknown as ix.BookMarket;
  const owner = signer(K.owner), token = anchor.utils.token.TOKEN_PROGRAM_ID, system = anchor.web3.SystemProgram.programId;
  const cases: [string, Promise<unknown>, Instruction][] = [];
  // Limit buy: 3 base lots at 490 quote lots per lot, client id 77. A buy locks quote, so the market vault is the quote vault.
  const place = { side: { bid: {} }, priceLots: new BN(490), maxBaseLots: new BN(3), maxQuoteLotsIncludingFees: new BN(1470),
    clientOrderId: new BN(77), orderType: { limit: {} }, expiryTimestamp: new BN(0), selfTradeBehavior: { decrementTake: {} }, limit: 16 };
  cases.push(['placeOrder (buy)', program.methods.placeOrder(place).accounts({ signer: K.owner, openOrdersAccount: K.oo, openOrdersAdmin: null,
    userTokenAccount: K.userQuote, market: K.market, bids: K.bids, asks: K.asks, eventHeap: K.eventHeap, marketVault: K.quote,
    oracleA: null, oracleB: null, tokenProgram: token }).instruction(),
  ix.placeOrder(m, owner, k(K.oo), k(K.userQuote), { side: ob.Side.Bid, priceLots: 490n, maxBaseLots: 3n, maxQuoteLotsIncludingFees: 1470n,
    clientOrderId: 77n, orderType: ob.PlaceOrderType.Limit, expiryTimestamp: 0n, selfTradeBehavior: ob.SelfTradeBehavior.DecrementTake, limit: 16 })]);
  // Limit sell, post-only: locks base, so the base vault.
  const sell = { ...place, side: { ask: {} }, orderType: { postOnly: {} }, maxQuoteLotsIncludingFees: new BN(0) };
  cases.push(['placeOrder (sell)', program.methods.placeOrder(sell).accounts({ signer: K.owner, openOrdersAccount: K.oo, openOrdersAdmin: null,
    userTokenAccount: K.userBase, market: K.market, bids: K.bids, asks: K.asks, eventHeap: K.eventHeap, marketVault: K.base,
    oracleA: null, oracleB: null, tokenProgram: token }).instruction(),
  ix.placeOrder(m, owner, k(K.oo), k(K.userBase), { side: ob.Side.Ask, priceLots: 490n, maxBaseLots: 3n, maxQuoteLotsIncludingFees: 0n,
    clientOrderId: 77n, orderType: ob.PlaceOrderType.PostOnly, expiryTimestamp: 0n, selfTradeBehavior: ob.SelfTradeBehavior.DecrementTake, limit: 16 })]);
  // Market sell (take): 2 base lots, worst price 1.
  const take = { side: { ask: {} }, priceLots: new BN(1), maxBaseLots: new BN(2), maxQuoteLotsIncludingFees: new BN(0),
    orderType: { immediateOrCancel: {} }, limit: 16 };
  cases.push(['placeTakeOrder', program.methods.placeTakeOrder(take).accounts({ signer: K.owner, penaltyPayer: K.owner, market: K.market,
    marketAuthority: K.authority, bids: K.bids, asks: K.asks, marketBaseVault: K.base, marketQuoteVault: K.quote, eventHeap: K.eventHeap,
    userBaseAccount: K.userBase, userQuoteAccount: K.userQuote, oracleA: null, oracleB: null, tokenProgram: token, systemProgram: system,
    openOrdersAdmin: null }).instruction(),
  ix.placeTakeOrder(m, owner, k(K.userBase), k(K.userQuote), { side: ob.Side.Ask, priceLots: 1n, maxBaseLots: 2n, maxQuoteLotsIncludingFees: 0n,
    orderType: ob.PlaceOrderType.ImmediateOrCancel, limit: 16 })]);
  cases.push(['cancelOrder', program.methods.cancelOrder(new BN('123456789012345678901234567890')).accounts({ signer: K.owner, openOrdersAccount: K.oo,
    market: K.market, bids: K.bids, asks: K.asks }).instruction(), ix.cancelOrder(m, owner, k(K.oo), 123456789012345678901234567890n)]);
  cases.push(['settleFunds', program.methods.settleFunds().accounts({ owner: K.owner, penaltyPayer: K.owner, openOrdersAccount: K.oo, market: K.market,
    marketAuthority: K.authority, marketBaseVault: K.base, marketQuoteVault: K.quote, userBaseAccount: K.userBase, userQuoteAccount: K.userQuote,
    referrerAccount: null, tokenProgram: token, systemProgram: system }).instruction(), ix.settleFunds(m, owner, k(K.oo), k(K.userBase), k(K.userQuote))]);
  cases.push(['createOpenOrdersIndexer', program.methods.createOpenOrdersIndexer().accounts({ payer: K.owner, owner: K.owner, openOrdersIndexer: K.indexer,
    systemProgram: system }).instruction(), ix.createOpenOrdersIndexer(owner, k(K.indexer))]);
  cases.push(['createOpenOrdersAccount', program.methods.createOpenOrdersAccount('eros').accounts({ payer: K.owner, owner: K.owner, delegateAccount: null,
    openOrdersIndexer: K.indexer, openOrdersAccount: K.oo, market: K.market, systemProgram: system }).instruction(),
  ix.createOpenOrdersAccount(m, owner, k(K.indexer), k(K.oo))]);
  cases.push(['consumeEvents', program.methods.consumeEvents(new BN(16)).accounts({ consumeEventsAdmin: null, market: K.market, eventHeap: K.eventHeap })
    .remainingAccounts([K.oo, K.indexer].map((pubkey) => ({ pubkey, isSigner: false, isWritable: true }))).instruction(),
  ix.consumeEvents(m, [k(K.oo), k(K.indexer)])]);
  for (const [name, expected, actual] of cases) assert.deepEqual(kitShape(actual), sdkShape(await expected as never), name);
});

test('OpenBook PDAs equal the SDK derivations; markets with an admin or oracle are refused', async () => {
  const [indexer] = PublicKey.findProgramAddressSync([Buffer.from('OpenOrdersIndexer'), K.owner.toBuffer()], programId);
  assert.equal(await ix.openOrdersIndexerAddress(k(K.owner)), indexer.toBase58());
  for (const n of [1, 2, 300]) {
    const [oo] = PublicKey.findProgramAddressSync([Buffer.from('OpenOrders'), K.owner.toBuffer(), new BN(n).toArrayLike(Buffer, 'le', 4)], programId);
    assert.equal(await ix.openOrdersAddress(k(K.owner), n), oo.toBase58(), `open orders #${n}`);
  }
  const [authority] = PublicKey.findProgramAddressSync([Buffer.from('Market'), K.market.toBuffer()], programId);
  assert.equal(await ix.marketAuthorityAddress(k(K.market)), authority.toBase58());
  const none = { key: SYSTEM_PROGRAM_ADDRESS };
  const base = { bids: k(K.bids), asks: k(K.asks), eventHeap: k(K.eventHeap), marketBaseVault: k(K.base), marketQuoteVault: k(K.quote),
    marketAuthority: k(K.authority), openOrdersAdmin: none, oracleA: none, oracleB: none };
  for (const field of ['openOrdersAdmin', 'oracleA', 'oracleB']) {
    const m = { address: k(K.market), data: { ...base, [field]: { key: k(K.payer) } } } as unknown as ix.BookMarket;
    assert.throws(() => ix.assertNativeSpotMarket(m), /admin or oracle/, field);
  }
});

test('native spot market creation equals the SDK call pricefeed makes (SpotDesk.createMarkets)', async () => {
  const { OpenBookV2Client } = pricefeed('@openbook-dex/openbook-v2');
  const sdk = new OpenBookV2Client(provider, programId);
  provider.connection.getMinimumBalanceForRentExemption = async () => 1; // offline: rent is not what is compared
  const market = Keypair.generate();
  const [ixs, signers] = await sdk.createMarketIx(K.payer, 'YES/USDC', K.quote, K.base, new BN(1), new BN(1000), new BN(0), new BN(0), new BN(0),
    null, null, null, null, null, { confFilter: 0, maxStalenessSlots: null }, market);
  const [, bids, asks, heap] = signers;
  const created = await ix.createNativeSpotMarket({ payer: signer(K.payer), market: signer(market.publicKey), bids: k(bids.publicKey), asks: k(asks.publicKey),
    eventHeap: k(heap.publicKey), baseMint: k(K.base), quoteMint: k(K.quote), collectFeeAdmin: k(K.payer), name: 'YES/USDC' });
  assert.deepEqual(kitShape(created), sdkShape(ixs[3]));
  // The three accounts the caller creates first are the SDK's sizes.
  const space = (i: { data: Buffer }) => Number(Buffer.from(i.data).readBigUInt64LE(12));
  assert.deepEqual([space(ixs[0]), space(ixs[1]), space(ixs[2])], [ob.getBookSideSize(), ob.getBookSideSize(), ob.getEventHeapSize()]);
});

test('book levels equal the SDK-based pricefeed decoder on the archived devnet book (and expired orders drop out)', async () => {
  const fixture = JSON.parse(readFileSync(new URL('../../tests/fixtures/openbook-devnet-book.json', import.meta.url), 'utf8'));
  const dex = pricefeed('./dist/src/native/dex.js');
  const [market, bids, asks] = (fixture.accounts as { address: string; owner: string; data: [string, string] }[])
    .map((a) => ({ key: new PublicKey(a.address), owner: new PublicKey(a.owner), data: Buffer.from(a.data[0], 'base64') }));
  const m = dex.decodeDexMarket(market);
  const base = BigInt(m.baseLotSize.toString());
  const expected = (levels: { priceWad: bigint; quantityScaled: bigint }[], tickWad: bigint) =>
    levels.map((l) => ({ priceLots: l.priceWad / tickWad, lots: l.quantityScaled / (base * 10n ** 12n) }));
  for (const now of [BigInt(fixture.block_time), 1n << 62n]) {
    const book = dex.decodeDexBook(m, bids!.data, asks!.data, now, 1n << 60n);
    // pricefeed scales quantity as lots × base atoms × atomScaled (1e12: 1e18 per claim over 1e6 atoms).
    assert.deepEqual(bookLevels(bids!.data, false, now), expected(book.bids, book.tickWad), `bids at ${now}`);
    assert.deepEqual(bookLevels(asks!.data, true, now), expected(book.asks, book.tickWad), `asks at ${now}`);
  }
  assert.ok(bookLevels(bids!.data, false, BigInt(fixture.block_time)).length > 0, 'the archived book has bids');
  // The archive has no expiring orders: give one bid leaf a 10 s time-in-force and compare both decoders around it.
  const side = ob.getBookSideDecoder().decode(bids!.data);
  const at = side.nodes.nodes.findIndex((n: { tag: number }) => n.tag === 2);
  const l = ob.getLeafNodeDecoder().decode(ob.getAnyNodeEncoder().encode(side.nodes.nodes[at]!));
  const leafBytes = ob.getLeafNodeEncoder().encode({ ...l, timeInForce: 10, timestamp: 1000n });
  side.nodes.nodes[at] = { tag: leafBytes[0]!, data: leafBytes.slice(1) };
  const timed = Buffer.from(ob.getBookSideEncoder().encode(side));
  for (const now of [1009n, 1010n]) {
    const book = dex.decodeDexBook(m, timed, asks!.data, now, 1n << 60n);
    assert.deepEqual(bookLevels(timed, false, now), expected(book.bids, book.tickWad), `expiring bid at ${now}`);
  }
  assert.notDeepEqual(bookLevels(timed, false, 1009n), bookLevels(timed, false, 1010n), 'the order expires at its expiry second');
  assert.throws(() => bookLevels(bids!.data, true, 0n), /Unexpected OpenBook book/);
});
