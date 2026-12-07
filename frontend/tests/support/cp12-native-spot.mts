// CP12 task 7 fixture steps shared by the dev stack (R12) and the spot validator runner. Operator setup only; no UI
// code runs here:
// - the native outcome vault: CP09 runner's `initializeNativeVault` steps (extend the native program, initialize it
//   with the deployment's governance, create the market's vault, bind it to the listed engine market);
// - the YES/NO OpenBook books: pricefeed `SpotDesk.createMarkets` (three zeroed OpenBook-owned accounts + createMarket
//   with the native parameters), registered by governance with `register_dex_markets`;
// - maker quotes from the payer: 20 split pairs, then a 5-claim (5,000-lot) bid at 480 and ask at 520 on each book;
// - the crank: `consumeEvents` for whatever accounts the event heaps name (fills credit makers only when consumed);
// - the deployment record (CP09 runner): a lookup table, the trust inputs and the verified public manifest;
// - funding a wallet (2 SOL and test USDC) and the loopback control endpoint the local stacks serve.
import {
  address, getAddressEncoder, getProgramDerivedAddress, getU256Encoder, generateKeyPairSigner, isAddress, lamports,
  type Address, type Instruction, type KeyPairSigner,
} from '@solana/kit';
import { findAssociatedTokenPda, getCreateAssociatedTokenIdempotentInstruction, getMintToInstruction, TOKEN_PROGRAM_ADDRESS } from '@solana-program/token';
import { getCreateAccountInstruction, SYSTEM_PROGRAM_ADDRESS } from '@solana-program/system';
import { LOADER_V3_PROGRAM_ADDRESS, getExtendProgramInstruction } from '@solana-program/loader-v3';
import { createHash } from 'node:crypto';
import { readFileSync, writeFileSync } from 'node:fs';
import { createServer } from 'node:http';
import { join, resolve } from 'node:path';
import { ADDRESS_LOOKUP_TABLE_PROGRAM_ADDRESS, getAddressLookupTableDecoder, getCreateLookupTableInstructionAsync,
  getExtendLookupTableInstruction } from '@solana-program/address-lookup-table';
import * as engine from '@eros/solana-clients/engine';
import * as venue from '@eros/solana-clients/venue';
import * as oracle from '@eros/solana-clients/oracle';
import { runManifestRoundTrip } from '../../../solana/clients/test/manifest-roundtrip.ts';
import * as native from '@eros/solana-clients/native';
import * as ob from '@eros/solana-clients/openbook';
import * as obx from '@eros/solana-clients/openbook-ix';

type Rpc = {
  getSlot(c: { commitment: 'finalized' }): { send(): Promise<bigint> };
  getMinimumBalanceForRentExemption(n: bigint): { send(): Promise<bigint> };
  getAccountInfo(a: Address, c: { encoding: 'base64'; commitment: 'confirmed' }): { send(): Promise<{ value: { data: [string, string] } | null }> };
};
type Reads = <T>(r: { address: Address; decoder: { decode(b: Uint8Array): T }; expectedOwner: Address }) => Promise<{ data: T }>;
export type Admin = { rpc: Rpc; reads: Reads; send: (ixs: readonly Instruction[]) => Promise<{ block: bigint }>; payer: KeyPairSigner };

const pda = async (program: Address, ...seeds: (string | Uint8Array)[]) => (await getProgramDerivedAddress({ programAddress: program, seeds }))[0];
const nativeProgram = native.EROS_NATIVE_PROGRAM_ADDRESS;

/** The native outcome vault for `marketId`, bound to the listed engine market `market`. */
export async function setupNativeVault(a: Admin, i: { upgrade: KeyPairSigner; governance: KeyPairSigner; mint: Address; market: Address; marketId: Uint8Array }) {
  const programData = await pda(LOADER_V3_PROGRAM_ADDRESS, Uint8Array.from(getAddressEncoder().encode(nativeProgram)));
  const extended = await a.send([getExtendProgramInstruction({ programDataAccount: programData, programAccount: nativeProgram,
    payer: a.payer, systemProgram: SYSTEM_PROGRAM_ADDRESS, additionalBytes: 10_240 })]);
  while (await a.rpc.getSlot({ commitment: 'finalized' }).send() <= extended.block) await new Promise((ok) => setTimeout(ok, 200));
  await a.send([await native.getInitializeNativeInstructionAsync({ payer: a.payer, upgradeAuthority: i.upgrade, program: nativeProgram, programData,
    oracleProgram: oracle.EROS_ORACLE_PROGRAM_ADDRESS, collateral: i.mint, governance: i.governance.address })]);
  const registryCore = await pda(oracle.EROS_ORACLE_PROGRAM_ADDRESS, 'market_core', i.marketId);
  const core = (await a.reads({ address: registryCore, decoder: oracle.getMarketCoreDecoder(), expectedOwner: oracle.EROS_ORACLE_PROGRAM_ADDRESS })).data;
  await a.send([await native.getCreateOutcomeVaultInstructionAsync({ payer: a.payer, governance: i.governance, collateral: i.mint, marketId: i.marketId,
    rulesHash: core.rulesHash, scheduledT: core.tau, issuanceCap: getU256Encoder().encode(1_000_000_000_000n) })]);
  await a.send([native.getBindMarketInstruction({ config: (await native.findConfigPda())[0], vault: (await native.findVaultPda({ marketId: i.marketId }))[0],
    registryCore, market: i.market, eventAuthority: await pda(nativeProgram, '__event_authority'), program: nativeProgram })]);
}

export type SpotBooks = { yes: obx.BookMarket; no: obx.BookMarket; registration: Address; vault: Address;
  yesMint: Address; noMint: Address; makerOrders: { yes: Address; no: Address } };

/** Creates and registers the YES/NO books, then quotes 480 / 520 × 5,000 lots on each from the payer. */
export async function setupSpotBooks(a: Admin, i: { governance: KeyPairSigner; mintAuthority: KeyPairSigner; mint: Address; market: Address; marketId: Uint8Array }): Promise<SpotBooks> {
  const vault = (await native.findVaultPda({ marketId: i.marketId }))[0];
  const v = (await a.reads({ address: vault, decoder: native.getOutcomeVaultDecoder(), expectedOwner: nativeProgram })).data;
  const registration = await pda(nativeProgram, 'native_dex_markets', i.marketId);
  const books = {} as Record<'yes' | 'no', obx.BookMarket>;
  for (const side of ['yes', 'no'] as const) {
    const [market, bids, asks, eventHeap] = await Promise.all([0, 1, 2, 3].map(() => generateKeyPairSigner()));
    const create = async (s: KeyPairSigner, space: number) => getCreateAccountInstruction({ payer: a.payer, newAccount: s,
      lamports: await a.rpc.getMinimumBalanceForRentExemption(BigInt(space)).send(), space, programAddress: ob.OPENBOOK_V2_PROGRAM_ADDRESS });
    await a.send([await create(bids!, ob.getBookSideSize()), await create(asks!, ob.getBookSideSize()), await create(eventHeap!, ob.getEventHeapSize()),
      await obx.createNativeSpotMarket({ payer: a.payer, market: market!, bids: bids!.address, asks: asks!.address, eventHeap: eventHeap!.address,
        baseMint: side === 'yes' ? v.yes : v.no, quoteMint: i.mint, collectFeeAdmin: a.payer.address, name: `${side.toUpperCase()}/USDC` })]);
    books[side] = { address: market!.address, data: (await a.reads({ address: market!.address, decoder: ob.getMarketDecoder(), expectedOwner: ob.OPENBOOK_V2_PROGRAM_ADDRESS })).data };
  }
  await a.send([await native.getRegisterDexMarketsInstructionAsync({ payer: a.payer, governance: i.governance, vault, markets: registration,
    yesMarket: books.yes.address, noMarket: books.no.address })]);
  const ata = async (mint: Address) => (await findAssociatedTokenPda({ owner: a.payer.address, mint, tokenProgram: TOKEN_PROGRAM_ADDRESS }))[0];
  const [usdc, yes, no] = await Promise.all([i.mint, v.yes, v.no].map(ata));
  await a.send([...([[i.mint, usdc], [v.yes, yes], [v.no, no]] as const).map(([mint, account]) =>
    getCreateAssociatedTokenIdempotentInstruction({ payer: a.payer, ata: account!, owner: a.payer.address, mint: mint! })),
    getMintToInstruction({ mint: i.mint, token: usdc!, mintAuthority: i.mintAuthority, amount: 100_000_000n })]);
  await a.send([native.getSplitInstruction({ owner: a.payer, vault, collateral: i.mint, yes: v.yes, no: v.no,
    escrow: (await native.findEscrowPda({ marketId: i.marketId }))[0], collateralFrom: usdc!, yesTo: yes!, noTo: no!, market: i.market,
    eventAuthority: await pda(nativeProgram, '__event_authority'), program: nativeProgram, atoms: 20_000_000n })]);
  const indexer = await obx.openOrdersIndexerAddress(a.payer.address);
  const makerOrders = { yes: await obx.openOrdersAddress(a.payer.address, 1), no: await obx.openOrdersAddress(a.payer.address, 2) };
  await a.send([obx.createOpenOrdersIndexer(a.payer, indexer), obx.createOpenOrdersAccount(books.yes, a.payer, indexer, makerOrders.yes),
    obx.createOpenOrdersAccount(books.no, a.payer, indexer, makerOrders.no)]);
  const quote = (side: 'yes' | 'no', isBuy: boolean, tick: bigint) => obx.placeOrder(books[side], a.payer, makerOrders[side],
    isBuy ? usdc! : side === 'yes' ? yes! : no!, { side: isBuy ? ob.Side.Bid : ob.Side.Ask, priceLots: tick, maxBaseLots: 5000n,
      maxQuoteLotsIncludingFees: tick * 5000n, clientOrderId: tick, orderType: ob.PlaceOrderType.PostOnly, expiryTimestamp: 0n,
      selfTradeBehavior: ob.SelfTradeBehavior.DecrementTake, limit: 16 });
  for (const side of ['yes', 'no'] as const) await a.send([quote(side, true, 480n), quote(side, false, 520n)]);
  return { yes: books.yes, no: books.no, registration, vault, yesMint: v.yes, noMint: v.no, makerOrders };
}

/** Consumes pending events on both books (credits makers so they can settle); returns the accounts it named per book. */
export async function crankBooks(a: Pick<Admin, 'rpc'>, books: Pick<SpotBooks, 'yes' | 'no'>, send: (ix: Instruction) => Promise<unknown>) {
  const named = { yes: [] as Address[], no: [] as Address[] };
  for (const side of ['yes', 'no'] as const) {
    const heap = await a.rpc.getAccountInfo(books[side].data.eventHeap, { encoding: 'base64', commitment: 'confirmed' }).send();
    if (!heap.value) continue;
    const makers = obx.eventHeapAccounts(Buffer.from(heap.value.data[0], 'base64')).slice(0, 20);
    if (makers.length) { await send(obx.consumeEvents(books[side], makers)); named[side] = makers; }
  }
  return named;
}

/** A lookup table of `altAddresses`, the trust inputs (`trust.json`, which the CP11 indexer also verifies against) and
 * the verified manifest (`public-manifest.solana.json`, through the CP09 manifest CLI), both written to `out`. */
export async function writeLocalManifest(a: Admin & { rpc: Rpc & { getSlot(c: { commitment: 'finalized' }): { send(): Promise<bigint> } } },
  i: { rpcUrl: string; genesisHash: string; upgrade: Address; marketIds: Uint8Array[]; altAddresses: Address[]; out: string }) {
  const root = resolve(import.meta.dirname, '../../..');
  let alt: Address | undefined;
  for (let attempt = 0; !alt; attempt++) {
    // Admin transactions preflight against the finalized bank: the slot must be older than it and present in its
    // SlotHashes, so step back from the finalized slot (a skipped slot is refused, hence the retry).
    const finalized = await a.rpc.getSlot({ commitment: 'finalized' }).send();
    const create = await getCreateLookupTableInstructionAsync({ authority: a.payer.address, payer: a.payer, recentSlot: finalized - 1n - BigInt(attempt) });
    try {
      await a.send([create]);
      alt = create.accounts[0].address;
    } catch (e) { if (attempt >= 5) throw e; await new Promise((ok) => setTimeout(ok, 1000)); }
  }
  // Extended 20 addresses a transaction (640 bytes of keys), so the table fits any number of listed markets in 1,232 bytes.
  for (let k = 0; k < i.altAddresses.length; k += 20)
    await a.send([getExtendLookupTableInstruction({ address: alt, authority: a.payer, payer: a.payer, addresses: i.altAddresses.slice(k, k + 20) })]);
  const table = await a.reads({ address: alt, decoder: getAddressLookupTableDecoder(), expectedOwner: ADDRESS_LOOKUP_TABLE_PROGRAM_ADDRESS });
  while (await a.rpc.getSlot({ commitment: 'finalized' }).send() <= table.data.lastExtendedSlot) await new Promise((ok) => setTimeout(ok, 250));
  const ids = { engine: engine.EROS_ENGINE_PROGRAM_ADDRESS, oracle: oracle.EROS_ORACLE_PROGRAM_ADDRESS, venue: venue.EROS_VENUE_PROGRAM_ADDRESS, native: nativeProgram };
  const programs = Object.fromEntries(Object.entries(ids).map(([name, id]) => {
    const artifact = readFileSync(join(root, `solana/target/deploy/eros_${name}.so`));
    return [name, { address: id, buildSha256: createHash('sha256').update(artifact).digest('hex'), buildBytes: artifact.length, upgradeAuthority: i.upgrade }];
  }));
  const trusted = { cluster: 'localnet', genesisHash: i.genesisHash, programs, altAddresses: [alt] };
  writeFileSync(join(i.out, 'trust.json'), JSON.stringify(trusted, null, 2) + '\n');
  await runManifestRoundTrip({ rpc: a.rpc as never, cluster: 'localnet', trusted: trusted as never, marketIds: i.marketIds, altAddresses: [alt] },
    { rpcUrl: i.rpcUrl, artifactsDir: join(root, 'solana/target/deploy'), outputPath: join(i.out, 'public-manifest.solana.json') });
}

type FundRpc = { requestAirdrop(a: Address, l: ReturnType<typeof lamports>, c: { commitment: 'confirmed' }): { send(): Promise<string> };
  getSignatureStatuses(s: readonly string[]): { send(): Promise<{ value: readonly ({ confirmationStatus: string | null } | null)[] }> } };
/** Airdrops 2 SOL to `wallet` and mints `usdcAtoms` test USDC to its token account. */
export async function fundWallet(a: { rpc: FundRpc; send: (ixs: readonly Instruction[]) => Promise<unknown>; payer: KeyPairSigner;
  mintAuthority: KeyPairSigner; mint: Address }, wallet: string, usdcAtoms: bigint) {
  if (!isAddress(wallet)) throw new Error('not a base58 address');
  const recipient = address(wallet);
  const sig = await a.rpc.requestAirdrop(recipient, lamports(2_000_000_000n), { commitment: 'confirmed' }).send();
  for (let i = 0; i < 60; i++) {
    const [s] = (await a.rpc.getSignatureStatuses([sig as never]).send()).value;
    if (s?.confirmationStatus === 'confirmed' || s?.confirmationStatus === 'finalized') break;
    await new Promise((ok) => setTimeout(ok, 500));
  }
  const [ata] = await findAssociatedTokenPda({ owner: recipient, mint: a.mint, tokenProgram: TOKEN_PROGRAM_ADDRESS });
  await a.send([getCreateAssociatedTokenIdempotentInstruction({ payer: a.payer, ata, owner: recipient, mint: a.mint }),
    getMintToInstruction({ mint: a.mint, token: ata, mintAuthority: a.mintAuthority, amount: usdcAtoms })]);
  return { sol: '2', usdc: String(usdcAtoms / 1_000_000n), tokenAccount: ata };
}

/** A loopback-only JSON endpoint: POST to one of `routes`; returns its URL. */
export async function controlServer(routes: Record<string, (body: Record<string, unknown>) => Promise<unknown>>) {
  const server = createServer((req, res) => {
    const reply = (status: number, body: unknown) => { res.writeHead(status, { 'content-type': 'application/json' }); res.end(JSON.stringify(body)); };
    const route = req.method === 'POST' ? routes[req.url ?? ''] : undefined;
    if (!route) return reply(404, { error: 'not found' });
    let body = '';
    req.on('data', (d) => { body += d; if (body.length > 1000) req.destroy(); });
    req.on('end', () => { void (async () => {
      try { reply(200, await route(JSON.parse(body || '{}'))); } catch (e) { reply(400, { error: String((e as Error).message) }); }
    })(); });
  });
  await new Promise<void>((ok) => server.listen(0, '127.0.0.1', ok));
  return `http://127.0.0.1:${(server.address() as { port: number }).port}`;
}
