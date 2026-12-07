"use client";
// CP12 task 7: `@/lib/spot`: a native market's YES/NO books on the pinned OpenBook v2 program (the
// CP08 DEX), with one snapshot shape for both outcome books:
// - books: the YES/NO OpenBook markets come from the native program's registration (`native_dex_markets`), and each
//   must be a native spot market of that outcome's mint against the deployment's collateral (else nothing is shown);
// - wallet: the owner's associated token accounts; "margin" is OpenBook's settled-but-unwithdrawn
//   funds in the owner's open-orders accounts, moved to the wallet by `settleFunds`;
// - allowances do not exist on Solana (the owner signs each transfer), so they read as the maximum;
// - orders: the owner's open-orders accounts list order ids; the remaining size is read from the book.
// OpenBook units on these markets (SD-37): 1 base lot = 0.001 claim, 1 quote lot = 1 atom, so a price in lots is the
// engine tick (1..999) and a fill of `lots` at `tick` costs `lots × tick` atoms, the same as the shared spot math.
import { useQuery } from "@tanstack/react-query";
import { address, getBooleanDecoder, getProgramDerivedAddress, type Address } from "@solana/kit";
import { findAssociatedTokenPda, getTokenDecoder, TOKEN_PROGRAM_ADDRESS } from "@solana-program/token";
import * as native from "@eros/solana-clients/native";
import * as ob from "@eros/solana-clients/openbook";
import * as obx from "@eros/solana-clients/openbook-ix";
import { bookOrders } from "@eros/solana-clients/openbook-book";
import { solanaManifest } from "@/config/solana";
import { nativeBinding } from "@/config/native";
import type { L2, L2Level } from "./spot-math";

type Outcome = "yes" | "no";
type SpotOrderView = { id: number; outcome: Outcome; isBuy: boolean; tick: number; lots: bigint };
type Balances = { usdc: bigint; yes: bigint; no: bigint };
/** A native market's spot books and the viewer's balances. */
type SpotSnapshot = {
  block: bigint; issuanceOpen: boolean; resolved: boolean; takerFeeBps: { yes: bigint; no: bigint };
  books: { yes: L2; no: L2 };
  wallet?: Balances; margin?: Balances;
  allowance?: { usdcVault: bigint; usdcYesBook: bigint; usdcNoBook: bigint; yesBook: bigint; noBook: bigint; usdcMargin: bigint; yesMargin: bigint; noMargin: bigint };
  orders?: SpotOrderView[];
};
import { readPinnedAccounts } from "./reads";
import * as ix from "./solana/spot-ix";
import type { SolanaDex, Side } from "./solana/spot-ix";
import { simulateView } from "./solana/simulate";
import { rpc } from "./solana/rpc";

export type { Outcome };
export type SolanaSpotOrder = { id: bigint; outcome: Outcome; isBuy: boolean; tick: number; lots: bigint };
export type { SolanaDex };
export type SolanaSpotSnapshot = Omit<SpotSnapshot, "orders"> & { orders?: SolanaSpotOrder[]; dex?: SolanaDex };
/** The name shared components import from `@/lib/spot`, which the Solana build resolves to this module. */
export type { SolanaSpotSnapshot as SpotSnapshot };

const MAX_U256 = (1n << 256n) - 1n;
const pda = async (program: Address, ...seeds: (string | Uint8Array)[]) => (await getProgramDerivedAddress({ programAddress: program, seeds }))[0];
const hex = (h: string) => Uint8Array.from(h.replace(/^0x/, "").match(/../g)!.map((b) => parseInt(b, 16)));
const ata = async (owner: Address, mint: Address) => (await findAssociatedTokenPda({ owner, mint, tokenProgram: TOKEN_PROGRAM_ADDRESS }))[0];
const same = (a: { discriminator: ArrayLike<number> }, d: ArrayLike<number>) => Array.from(a.discriminator).every((b, i) => b === d[i]);

function bindingFor(engine: string) {
  const b = nativeBinding(engine);
  if (!b) throw new Error("This market has no native outcome vault.");
  return b;
}
export const registrationAddress = (marketId: string) => pda(native.EROS_NATIVE_PROGRAM_ADDRESS, "native_dex_markets", hex(marketId));

const viewPayer = () => {
  const m = solanaManifest();
  return address(m.programs.engine.upgradeAuthority ?? m.configuration.governance);
};

function owned<T>(account: { owner: Address; data: Uint8Array } | null, program: Address, decode: (d: Uint8Array) => T, what: string): T {
  if (!account || account.owner !== program) throw new Error(`${what} is missing or not owned by the expected program.`);
  return decode(account.data);
}
const levels = (orders: { priceLots: bigint; lots: bigint }[]): L2Level[] => {
  const out: L2Level[] = [];
  for (const o of orders) {
    const tick = Number(o.priceLots), last = out.at(-1);
    if (last?.tick === tick) last.lots += o.lots; else out.push({ tick, lots: o.lots });
  }
  return out;
};

export async function readSpot(engine: string, owner: string | undefined, slot: bigint): Promise<SolanaSpotSnapshot | undefined> {
  const b = nativeBinding(engine);
  if (!b) return undefined;
  const registration = await registrationAddress(b.marketId);
  const first = await readPinnedAccounts([address(b.vault), registration]);
  const vault = owned(first.value[0]!, native.EROS_NATIVE_PROGRAM_ADDRESS, (d) => native.getOutcomeVaultDecoder().decode(d), "The outcome vault");
  if (vault.engine !== engine || vault.yes !== b.yesToken || vault.no !== b.noToken || vault.collateral !== b.collateral) throw new Error("The outcome vault does not match the verified deployment.");
  const issuanceOpen = (await simulateView(rpc as never, viewPayer(), [native.getViewIssuanceOpenInstruction({ vault: address(b.vault), market: address(engine) })], getBooleanDecoder())).value;
  const empty = (): L2 => ({ block: first.slot, bids: [], asks: [] });
  const snap: SolanaSpotSnapshot = { block: first.slot, issuanceOpen, resolved: vault.resolved, takerFeeBps: { yes: 0n, no: 0n }, books: { yes: empty(), no: empty() } };
  if (!first.value[1]) return snap; // no books registered yet
  const reg = owned(first.value[1], native.EROS_NATIVE_PROGRAM_ADDRESS, (d) => native.getNativeDexMarketsDecoder().decode(d), "The book registration");
  const markets = await readPinnedAccounts([reg.yesMarket, reg.noMarket]);
  const sides = (["yes", "no"] as const).map((o, i) => {
    const data = owned(markets.value[i]!, ob.OPENBOOK_V2_PROGRAM_ADDRESS, (d) => ob.getMarketDecoder().decode(d), `The ${o.toUpperCase()} book`);
    if (!same(data, ob.MARKET_DISCRIMINATOR) || data.baseMint !== (o === "yes" ? b.yesToken : b.noToken) || data.quoteMint !== b.collateral
      || data.baseLotSize !== obx.NATIVE_BASE_LOT_SIZE || data.quoteLotSize !== obx.NATIVE_QUOTE_LOT_SIZE) throw new Error(`The ${o.toUpperCase()} book is not this market's native book.`);
    obx.assertNativeSpotMarket({ address: o === "yes" ? reg.yesMarket : reg.noMarket, data });
    return { market: o === "yes" ? reg.yesMarket : reg.noMarket, data } as Side;
  });
  const dex: SolanaDex = { registration, yes: sides[0]!, no: sides[1]! };
  const who = owner ? address(owner) : undefined;
  const indexer = who ? await obx.openOrdersIndexerAddress(who) : undefined;
  const tokenKeys = who ? await Promise.all([b.collateral, b.yesToken, b.noToken].map((m) => ata(who, address(m)))) : [];
  const books = await readPinnedAccounts([dex.yes.data.bids, dex.yes.data.asks, dex.no.data.bids, dex.no.data.asks, ...(indexer ? [indexer] : []), ...tokenKeys]);
  const now = books.timestamp;
  const book = (i: number, ask: boolean, what: string) => bookOrders(owned(books.value[i]!, ob.OPENBOOK_V2_PROGRAM_ADDRESS, (d) => d, what), ask, now);
  const orders = { yes: { bids: book(0, false, "YES bids"), asks: book(1, true, "YES asks") }, no: { bids: book(2, false, "NO bids"), asks: book(3, true, "NO asks") } };
  snap.block = books.slot;
  snap.books = { yes: { block: books.slot, bids: levels(orders.yes.bids), asks: levels(orders.yes.asks) },
    no: { block: books.slot, bids: levels(orders.no.bids), asks: levels(orders.no.asks) } };
  snap.dex = dex;
  if (!who || !indexer) return snap;
  const idx = books.value[4] ? owned(books.value[4], ob.OPENBOOK_V2_PROGRAM_ADDRESS, (d) => ob.getOpenOrdersIndexerDecoder().decode(d), "Your open-orders index") : undefined;
  dex.indexer = idx ? { address: indexer, createdCounter: idx.createdCounter } : undefined;
  const balance = (i: number) => { const a = books.value[5 + i]; return a && a.owner === TOKEN_PROGRAM_ADDRESS ? getTokenDecoder().decode(a.data).amount : 0n; };
  snap.wallet = { usdc: balance(0), yes: balance(1), no: balance(2) };
  // The owner's open-orders accounts for these two markets.
  const listed = idx?.addresses ?? [];
  const ooRead = listed.length ? await readPinnedAccounts(listed) : { value: [] };
  for (const [i, a] of ooRead.value.entries()) {
    if (!a || a.owner !== ob.OPENBOOK_V2_PROGRAM_ADDRESS) continue;
    const data = ob.getOpenOrdersAccountDecoder().decode(a.data);
    if (data.owner !== who) continue;
    for (const o of ["yes", "no"] as const) if (data.market === dex[o].market && !dex[o].openOrders) dex[o].openOrders = { address: listed[i]!, data };
  }
  const free = (o: Outcome) => dex[o].openOrders?.data.position;
  snap.margin = { usdc: (free("yes")?.quoteFreeNative ?? 0n) + (free("no")?.quoteFreeNative ?? 0n), yes: free("yes")?.baseFreeNative ?? 0n, no: free("no")?.baseFreeNative ?? 0n };
  snap.allowance = { usdcVault: MAX_U256, usdcYesBook: MAX_U256, usdcNoBook: MAX_U256, yesBook: MAX_U256, noBook: MAX_U256, usdcMargin: MAX_U256, yesMargin: MAX_U256, noMargin: MAX_U256 };
  snap.orders = (["yes", "no"] as const).flatMap((o) => {
    const oo = dex[o].openOrders;
    if (!oo) return [];
    const resting = [...orders[o].bids, ...orders[o].asks].filter((x) => x.owner === oo.address);
    // sideAndTree: 0 bid (fixed), 1 ask (fixed), 2/3 oracle-pegged (never on native books).
    return oo.data.openOrders.filter((x) => !x.isFree).flatMap((x) => {
      const r = resting.find((y) => y.key === x.id);
      return r ? [{ id: x.id, outcome: o, isBuy: x.sideAndTree === 0, tick: Number(r.priceLots), lots: r.lots }] : [];
    });
  });
  return snap;
}

export function useSpot(engine: string, owner: string | undefined, block: bigint | undefined) {
  return useQuery({ queryKey: ["spot", engine, owner], enabled: !!nativeBinding(engine) && block !== undefined,
    queryFn: () => readSpot(engine, owner, block!), refetchInterval: 8000 });
}

// Instructions (lib/solana/spot-ix.ts, free of browser config so the validator test runs the same code), for the
// verified binding of `engine`.
export const marketBuy = (engine: string, owner: string, dex: SolanaDex, o: Outcome, spendAtoms: bigint, limitTick: number) => ix.marketBuy(bindingFor(engine), owner, dex, o, spendAtoms, limitTick);
export const marketSell = (engine: string, owner: string, dex: SolanaDex, o: Outcome, lots: bigint, limitTick: number) => ix.marketSell(bindingFor(engine), owner, dex, o, lots, limitTick);
export const limitOrder = (engine: string, owner: string, dex: SolanaDex, o: Outcome, isBuy: boolean, tick: number, lots: bigint) => ix.limitOrder(bindingFor(engine), owner, dex, o, isBuy, tick, lots);
export const cancelOrders = ix.cancelOrders;
export const settle = (engine: string, owner: string, dex: SolanaDex, o: Outcome) => ix.settle(bindingFor(engine), owner, dex, o);
export const split = (engine: string, owner: string, atoms: bigint) => ix.split(bindingFor(engine), owner, atoms);
export const merge = (engine: string, owner: string, atoms: bigint) => ix.merge(bindingFor(engine), owner, atoms);
