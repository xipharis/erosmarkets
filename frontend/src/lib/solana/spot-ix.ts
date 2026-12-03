// CP12 task 7: the instructions of each spot action (one wallet transaction each), for a native market's binding and
// its registered OpenBook books. No browser configuration: the spot terminal (via lib/solana/spot.ts) and the
// validator workflow test (tests/support/cp12-spot-runner.mts) run this same code.
import { address, createNoopSigner, getProgramDerivedAddress, type Address, type Instruction } from "@solana/kit";
import { findAssociatedTokenPda, getCreateAssociatedTokenIdempotentInstruction, TOKEN_PROGRAM_ADDRESS } from "@solana-program/token";
import * as native from "@eros/solana-clients/native";
import * as ob from "@eros/solana-clients/openbook";
import * as obx from "@eros/solana-clients/openbook-ix";

export type Outcome = "yes" | "no";
export type Side = { market: Address; data: ob.Market; openOrders?: { address: Address; data: ob.OpenOrdersAccount } };
export type SolanaDex = { registration: Address; yes: Side; no: Side; indexer?: { address: Address; createdCounter: number } };
/** The verified native binding fields the instructions use. */
export type SpotBinding = { engine: string; vault: string; escrow: string; collateral: string; yesToken: string; noToken: string };
const pda = async (program: Address, ...seeds: (string | Uint8Array)[]) => (await getProgramDerivedAddress({ programAddress: program, seeds }))[0];
const ata = async (owner: Address, mint: Address) => (await findAssociatedTokenPda({ owner, mint, tokenProgram: TOKEN_PROGRAM_ADDRESS }))[0];
const signer = (owner: string) => createNoopSigner(address(owner));
const createAta = async (owner: string, mint: string) => getCreateAssociatedTokenIdempotentInstruction({ payer: signer(owner), owner: address(owner),
  mint: address(mint), ata: await ata(address(owner), address(mint)), tokenProgram: TOKEN_PROGRAM_ADDRESS });
const book = (dex: SolanaDex, o: Outcome): obx.BookMarket => ({ address: dex[o].market, data: dex[o].data });
const I64_MAX = (1n << 63n) - 1n;

/** Market buy: spend up to `spendAtoms`, paying at most `limitTick` per lot (the slippage bound). */
export async function marketBuy(b: SpotBinding, owner: string, dex: SolanaDex, o: Outcome, spendAtoms: bigint, limitTick: number): Promise<Instruction[]> {
  const base = o === "yes" ? b.yesToken : b.noToken;
  return [await createAta(owner, base), obx.placeTakeOrder(book(dex, o), signer(owner), await ata(address(owner), address(base)), await ata(address(owner), address(b.collateral)),
    { side: ob.Side.Bid, priceLots: BigInt(limitTick), maxBaseLots: spendAtoms, maxQuoteLotsIncludingFees: spendAtoms, orderType: ob.PlaceOrderType.ImmediateOrCancel, limit: 16 })];
}
/** Market sell: sell up to `lots`, accepting no less than `limitTick` per lot. */
export async function marketSell(b: SpotBinding, owner: string, dex: SolanaDex, o: Outcome, lots: bigint, limitTick: number): Promise<Instruction[]> {
  const base = o === "yes" ? b.yesToken : b.noToken;
  return [await createAta(owner, b.collateral), obx.placeTakeOrder(book(dex, o), signer(owner), await ata(address(owner), address(base)), await ata(address(owner), address(b.collateral)),
    { side: ob.Side.Ask, priceLots: BigInt(limitTick), maxBaseLots: lots, maxQuoteLotsIncludingFees: I64_MAX, orderType: ob.PlaceOrderType.ImmediateOrCancel, limit: 16 })];
}
/** A post-only limit order; creates the owner's open-orders index and account for this book first when missing. */
export async function limitOrder(b: SpotBinding, owner: string, dex: SolanaDex, o: Outcome, isBuy: boolean, tick: number, lots: bigint): Promise<Instruction[]> {
  const m = book(dex, o), who = signer(owner);
  const pre: Instruction[] = [];
  let oo = dex[o].openOrders?.address;
  if (!oo) {
    const indexer = await obx.openOrdersIndexerAddress(address(owner));
    if (!dex.indexer) pre.push(obx.createOpenOrdersIndexer(who, indexer));
    oo = await obx.openOrdersAddress(address(owner), (dex.indexer?.createdCounter ?? 0) + 1);
    pre.push(obx.createOpenOrdersAccount(m, who, indexer, oo));
  }
  const from = await ata(address(owner), address(isBuy ? b.collateral : o === "yes" ? b.yesToken : b.noToken));
  return [...pre, obx.placeOrder(m, who, oo, from, { side: isBuy ? ob.Side.Bid : ob.Side.Ask, priceLots: BigInt(tick), maxBaseLots: lots,
    maxQuoteLotsIncludingFees: BigInt(tick) * lots, clientOrderId: BigInt(Date.now()), orderType: ob.PlaceOrderType.PostOnly, expiryTimestamp: 0n,
    selfTradeBehavior: ob.SelfTradeBehavior.DecrementTake, limit: 16 })];
}
export function cancelOrders(owner: string, dex: SolanaDex, o: Outcome, ids: bigint[]): Instruction[] {
  const oo = dex[o].openOrders;
  if (!oo) throw new Error("You have no open orders on this book.");
  return ids.map((id) => obx.cancelOrder(book(dex, o), signer(owner), oo.address, id));
}
/** Move settled OpenBook funds (fills, cancelled orders) from the open-orders account to the wallet. */
export async function settle(b: SpotBinding, owner: string, dex: SolanaDex, o: Outcome): Promise<Instruction[]> {
  const base = o === "yes" ? b.yesToken : b.noToken, oo = dex[o].openOrders;
  if (!oo) throw new Error("Nothing to move on this book.");
  return [await createAta(owner, base), await createAta(owner, b.collateral),
    obx.settleFunds(book(dex, o), signer(owner), oo.address, await ata(address(owner), address(base)), await ata(address(owner), address(b.collateral)))];
}
async function vaultAccounts(b: SpotBinding, owner: string) {
  const who = address(owner);
  return { owner: signer(owner), vault: address(b.vault), collateral: address(b.collateral), yes: address(b.yesToken), no: address(b.noToken), escrow: address(b.escrow),
    eventAuthority: await pda(native.EROS_NATIVE_PROGRAM_ADDRESS, "__event_authority"), program: native.EROS_NATIVE_PROGRAM_ADDRESS,
    usdc: await ata(who, address(b.collateral)), yesAta: await ata(who, address(b.yesToken)), noAta: await ata(who, address(b.noToken)) };
}
/** Mint pairs: `atoms` collateral → `atoms` YES + `atoms` NO. */
export async function split(b: SpotBinding, owner: string, atoms: bigint): Promise<Instruction[]> {
  const a = await vaultAccounts(b, owner);
  return [await createAta(owner, b.yesToken), await createAta(owner, b.noToken), native.getSplitInstruction({ owner: a.owner, vault: a.vault, collateral: a.collateral,
    yes: a.yes, no: a.no, escrow: a.escrow, collateralFrom: a.usdc, yesTo: a.yesAta, noTo: a.noAta, market: address(b.engine), eventAuthority: a.eventAuthority, program: a.program, atoms })];
}
/** Redeem pairs: `atoms` YES + `atoms` NO → `atoms` collateral. */
export async function merge(b: SpotBinding, owner: string, atoms: bigint): Promise<Instruction[]> {
  const a = await vaultAccounts(b, owner);
  return [native.getMergeInstruction({ owner: a.owner, vault: a.vault, collateral: a.collateral, yes: a.yes, no: a.no, escrow: a.escrow,
    yesFrom: a.yesAta, noFrom: a.noAta, collateralTo: a.usdc, eventAuthority: a.eventAuthority, program: a.program, atoms })];
}
