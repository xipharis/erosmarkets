// CP12 task 7 fixture steps shared by the dev stack (R12) and the spot validator runner. Operator setup only; no UI
// code runs here:
// - the native outcome vault: CP09 runner's `initializeNativeVault` steps (extend the native program, initialize it
//   with the deployment's governance, create the market's vault, bind it to the listed engine market);
// - the YES/NO OpenBook books: pricefeed `SpotDesk.createMarkets` (three zeroed OpenBook-owned accounts + createMarket
//   with the native parameters), registered by governance with `register_dex_markets`;
// - maker quotes from the payer: 20 split pairs, then a 5-claim (5,000-lot) bid at 480 and ask at 520 on each book;
// - the crank: `consumeEvents` for whatever accounts the event heaps name (fills credit makers only when consumed).
import {
  address, getAddressEncoder, getProgramDerivedAddress, getU256Encoder, generateKeyPairSigner,
  type Address, type Instruction, type KeyPairSigner,
} from '@solana/kit';
import { findAssociatedTokenPda, getCreateAssociatedTokenIdempotentInstruction, getMintToInstruction, TOKEN_PROGRAM_ADDRESS } from '@solana-program/token';
import { getCreateAccountInstruction, SYSTEM_PROGRAM_ADDRESS } from '@solana-program/system';
import { LOADER_V3_PROGRAM_ADDRESS, getExtendProgramInstruction } from '@solana-program/loader-v3';
import * as oracle from '@eros/solana-clients/oracle';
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
