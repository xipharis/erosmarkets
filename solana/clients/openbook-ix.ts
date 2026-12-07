// CP12 task 7: the OpenBook v2 instructions the spot terminal sends, built from a decoded OpenBook `Market` so a
// caller cannot mix one market's books, vaults or authority with another's. The generated client (openbook/) has no
// defaults for the token and system programs (the pinned IDL is the legacy format), so they are filled here from
// their official constants. Native spot books have no open-orders admin and no oracles (CP08 `checkNativeMarket`);
// any other market is refused rather than built with missing accounts. Checked against the official OpenBook SDK in
// test/openbook.test.ts.
import { AccountRole, getAddressEncoder, getProgramDerivedAddress, getU32Encoder, none, type Address, type Instruction, type TransactionSigner } from '@solana/kit';
import { ASSOCIATED_TOKEN_PROGRAM_ADDRESS, TOKEN_PROGRAM_ADDRESS, findAssociatedTokenPda } from '@solana-program/token';
import { SYSTEM_PROGRAM_ADDRESS } from '@solana-program/system';
import * as ob from './openbook/index.js';

const unset = (o: { key: Address }) => getAddressEncoder().encode(o.key).every((b) => b === 0);
export type BookMarket = { address: Address; data: ob.Market };

export function assertNativeSpotMarket(m: BookMarket) {
  if (!unset(m.data.openOrdersAdmin) || !unset(m.data.oracleA) || !unset(m.data.oracleB)) {
    throw new Error('This OpenBook market needs an admin or oracle, which native spot markets never have.');
  }
}
const accounts = (m: BookMarket) => ({ market: m.address, bids: m.data.bids, asks: m.data.asks, eventHeap: m.data.eventHeap });

/** A resting limit (or post-only) order. Buys lock quote in the market's quote vault, sells lock base. */
export function placeOrder(m: BookMarket, owner: TransactionSigner, openOrdersAccount: Address, userTokenAccount: Address, args: ob.PlaceOrderArgsArgs) {
  assertNativeSpotMarket(m);
  const bid = args.side === ob.Side.Bid;
  return ob.getPlaceOrderInstruction({ ...accounts(m), signer: owner, openOrdersAccount, userTokenAccount,
    marketVault: bid ? m.data.marketQuoteVault : m.data.marketBaseVault, tokenProgram: TOKEN_PROGRAM_ADDRESS, args });
}

/** An immediate order that settles straight to the wallet's token accounts (no open-orders account needed). */
export function placeTakeOrder(m: BookMarket, owner: TransactionSigner, userBaseAccount: Address, userQuoteAccount: Address, args: ob.PlaceTakeOrderArgsArgs) {
  assertNativeSpotMarket(m);
  return ob.getPlaceTakeOrderInstruction({ ...accounts(m), signer: owner, penaltyPayer: owner, marketAuthority: m.data.marketAuthority,
    marketBaseVault: m.data.marketBaseVault, marketQuoteVault: m.data.marketQuoteVault, userBaseAccount, userQuoteAccount,
    tokenProgram: TOKEN_PROGRAM_ADDRESS, systemProgram: SYSTEM_PROGRAM_ADDRESS, args });
}

export function cancelOrder(m: BookMarket, owner: TransactionSigner, openOrdersAccount: Address, orderId: bigint) {
  return ob.getCancelOrderInstruction({ ...accounts(m), signer: owner, openOrdersAccount, orderId });
}

/** Moves filled and released funds from the open-orders account back to the wallet's token accounts. */
export function settleFunds(m: BookMarket, owner: TransactionSigner, openOrdersAccount: Address, userBaseAccount: Address, userQuoteAccount: Address) {
  return ob.getSettleFundsInstruction({ owner, penaltyPayer: owner, openOrdersAccount, market: m.address, marketAuthority: m.data.marketAuthority,
    marketBaseVault: m.data.marketBaseVault, marketQuoteVault: m.data.marketQuoteVault, userBaseAccount, userQuoteAccount,
    tokenProgram: TOKEN_PROGRAM_ADDRESS, systemProgram: SYSTEM_PROGRAM_ADDRESS });
}

/** The owner's open-orders indexer (one per owner) and an open-orders account for one market. */
export function createOpenOrdersIndexer(owner: TransactionSigner, openOrdersIndexer: Address) {
  return ob.getCreateOpenOrdersIndexerInstruction({ payer: owner, owner, openOrdersIndexer, systemProgram: SYSTEM_PROGRAM_ADDRESS });
}
export function createOpenOrdersAccount(m: BookMarket, owner: TransactionSigner, openOrdersIndexer: Address, openOrdersAccount: Address, name = 'eros') {
  return ob.getCreateOpenOrdersAccountInstruction({ payer: owner, owner, openOrdersIndexer, openOrdersAccount, market: m.address,
    systemProgram: SYSTEM_PROGRAM_ADDRESS, name });
}

/** OpenBook PDAs (seeds as in the official SDK): the owner's indexer, and the open-orders account at `index` (the
 * indexer's `createdCounter + 1` for a new one; indices start at 1). */
export async function openOrdersIndexerAddress(owner: Address) {
  return (await getProgramDerivedAddress({ programAddress: ob.OPENBOOK_V2_PROGRAM_ADDRESS, seeds: ['OpenOrdersIndexer', getAddressEncoder().encode(owner)] }))[0];
}
export async function openOrdersAddress(owner: Address, index: number) {
  return (await getProgramDerivedAddress({ programAddress: ob.OPENBOOK_V2_PROGRAM_ADDRESS,
    seeds: ['OpenOrders', getAddressEncoder().encode(owner), getU32Encoder().encode(index)] }))[0];
}
export async function marketAuthorityAddress(market: Address) {
  return (await getProgramDerivedAddress({ programAddress: ob.OPENBOOK_V2_PROGRAM_ADDRESS, seeds: ['Market', getAddressEncoder().encode(market)] }))[0];
}

/** The native program's required OpenBook parameters (crates/eros-dex BASE_LOT_SIZE / QUOTE_LOT_SIZE; zero fees, no
 * expiry, no admins, no oracles; `register_dex_markets` refuses anything else). 1 base lot = 0.001 claim. */
export const NATIVE_BASE_LOT_SIZE = 1000n, NATIVE_QUOTE_LOT_SIZE = 1n;

/** createMarket for a native spot book: `bids`, `asks` and `eventHeap` must already exist as zeroed OpenBook-owned
 * accounts of `getBookSideSize()` / `getEventHeapSize()` bytes (created by the caller, as the SDK does). */
export async function createNativeSpotMarket(i: { payer: TransactionSigner; market: TransactionSigner; bids: Address; asks: Address; eventHeap: Address;
  baseMint: Address; quoteMint: Address; collectFeeAdmin: Address; name: string }) {
  const marketAuthority = await marketAuthorityAddress(i.market.address);
  const vault = async (mint: Address) => (await findAssociatedTokenPda({ owner: marketAuthority, mint, tokenProgram: TOKEN_PROGRAM_ADDRESS }))[0];
  const eventAuthority = (await getProgramDerivedAddress({ programAddress: ob.OPENBOOK_V2_PROGRAM_ADDRESS, seeds: ['__event_authority'] }))[0];
  return ob.getCreateMarketInstruction({ market: i.market, marketAuthority, bids: i.bids, asks: i.asks, eventHeap: i.eventHeap, payer: i.payer,
    marketBaseVault: await vault(i.baseMint), marketQuoteVault: await vault(i.quoteMint), baseMint: i.baseMint, quoteMint: i.quoteMint,
    systemProgram: SYSTEM_PROGRAM_ADDRESS, tokenProgram: TOKEN_PROGRAM_ADDRESS, associatedTokenProgram: ASSOCIATED_TOKEN_PROGRAM_ADDRESS,
    collectFeeAdmin: i.collectFeeAdmin, eventAuthority, program: ob.OPENBOOK_V2_PROGRAM_ADDRESS, name: i.name,
    oracleConfig: { confFilter: 0, maxStalenessSlots: none() }, quoteLotSize: NATIVE_QUOTE_LOT_SIZE, baseLotSize: NATIVE_BASE_LOT_SIZE,
    makerFee: 0n, takerFee: 0n, timeExpiry: 0n });
}

/** The open-orders accounts that pending events credit (fill makers, out-event owners), oldest event first. */
export function eventHeapAccounts(heap: Uint8Array): Address[] {
  const h = ob.getEventHeapDecoder().decode(heap), any = ob.getAnyEventEncoder(), out = new Set<Address>();
  for (let i = 0, at = h.header.usedHead; i < h.header.count; i++) {
    const node = h.nodes[at];
    if (!node) throw new Error('Corrupt OpenBook event heap.');
    const bytes = any.encode(node.event);
    if (node.event.eventType === 0) out.add(ob.getFillEventDecoder().decode(bytes).maker);
    else if (node.event.eventType === 1) out.add(ob.getOutEventDecoder().decode(bytes).owner);
    else throw new Error('Corrupt OpenBook event heap.');
    at = node.next;
  }
  return [...out];
}
/** Permissionless crank (native books have no consume-events admin): credits makers so they can settle. */
export function consumeEvents(m: BookMarket, openOrdersAccounts: readonly Address[], limit = 16): Instruction {
  assertNativeSpotMarket(m);
  const ix = ob.getConsumeEventsInstruction({ market: m.address, eventHeap: m.data.eventHeap, limit });
  return { ...ix, accounts: [...ix.accounts, ...openOrdersAccounts.map((address) => ({ address, role: AccountRole.WRITABLE }))] };
}
