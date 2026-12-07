// CP12 task 3: the Solana market snapshot, in exactly the shape `lib/reads.ts` gives the screens on EVM
// (`MarketSnapshot`), so components don't care which chain is active.
// - Account state (listing, epoch, tariff, reserve, open interest, participants, flags) comes from the engine
//   `MarketAccount` through the compiler-checked layout bridge (`@eros/solana-clients/layouts`), and the book from
//   the book account; both are fetched in one pinned `getMultipleAccounts` batch (one slot).
// - Computed views (`view_market_risk`, settlement, profile, coverage slacks, liquidation budget, freshness,
//   leverage caps, price-ready, book depth, max fills) are simulated at or after that slot.
// - Each value is converted to the EVM ABI's type for that field (uint256/int256 bytes → bigint, bytes32 → hex),
//   using the EVM ABI itself as the schema, so a field cannot silently change meaning between chains.
import type { Address, Decoder, Instruction } from "@solana/kit";
import type { ContractFunctionName, ContractFunctionReturnType } from "viem";
import { getU256Decoder } from "@solana/kit";
import * as engine from "@eros/solana-clients/engine";
import { decodeBookOrders, decodeEngineListing, decodeEngineServiceState, getBookMaxFillsDecoder } from "@eros/solana-clients/layouts";
import { engineAbi } from "@/abi/engine";
import type { SolanaPinnedRead, SolanaAccount } from "./pinned-read";
import { simulateView, type SimulateRpc } from "./simulate";

export type SolanaMarketRef = { engine: string; book: string; traders: string; observations: string; reserve: string };
type AbiParam = { name?: string; type: string; components?: readonly AbiParam[] };

const u256 = (b: ArrayLike<number>) => getU256Decoder().decode(Uint8Array.from(b));
const hex = (b: ArrayLike<number>) => `0x${Array.from(b, (x) => x.toString(16).padStart(2, "0")).join("")}` as `0x${string}`;

/** Convert a decoded Solana value to the EVM ABI type of the same field. */
export function toEvmValue(value: unknown, param: AbiParam): unknown {
  if (param.components) {
    const v = value as Record<string, unknown>;
    return Object.fromEntries(param.components.map((c) => {
      if (!(c.name! in v)) throw new Error(`Solana view is missing ${c.name}`);
      return [c.name!, toEvmValue(v[c.name!], c)];
    }));
  }
  const bytes = value instanceof Uint8Array || Array.isArray(value);
  if (param.type === "uint256") return bytes ? u256(value as ArrayLike<number>) : BigInt(value as bigint);
  if (param.type === "int256") return bytes ? BigInt.asIntN(256, u256(value as ArrayLike<number>)) : BigInt(value as bigint);
  if (param.type === "bytes32") return bytes ? hex(value as ArrayLike<number>) : value;
  if (/^u?int(8|16|32)$/.test(param.type)) return Number(value);
  if (/^u?int\d+$/.test(param.type)) return BigInt(value as bigint);
  return value; // bool, address (base58 on Solana)
}
function evmOutputs(functionName: string): readonly AbiParam[] {
  const f = (engineAbi as readonly { type: string; name?: string; outputs?: readonly AbiParam[] }[])
    .find((x) => x.type === "function" && x.name === functionName);
  if (!f?.outputs) throw new Error(`EVM ABI has no ${functionName}`);
  return f.outputs;
}
/** A single struct output (`marketRiskView() returns (View v)`) or a tuple of named outputs. */
type EngineView = ContractFunctionName<typeof engineAbi, "view" | "pure">;
/** The value converted to the EVM function's ABI output, typed as viem types that output (`readContract`'s result). */
export const asEvm = <F extends EngineView>(functionName: F, value: unknown) => {
  const outs = evmOutputs(functionName);
  // viem's rule: one output is returned as itself, several as an array in output order (picked by name here).
  return (outs.length === 1 ? toEvmValue(value, outs[0])
    : outs.map((o) => { const v = value as Record<string, unknown>; if (!o.name || !(o.name in v)) throw new Error(`Solana view is missing ${o.name}`); return toEvmValue(v[o.name], o); })) as
    ContractFunctionReturnType<typeof engineAbi, "view" | "pure", F>;
};

type Core = { market: Address; traders: Address; observations: Address; reserve: Address };
/** `previewAccount(trader)` in the EVM shape. On Solana `usableReleaseAtoms` is not part of `view_preview_account`: its
 * search runs a bounded part per `view_usable_release` call, each resuming from the bracket the last returned (SD-46). */
export async function previewAccount(rpc: SimulateRpc, payer: Address, core: Core, trader: number, opts: { minContextSlot?: bigint }) {
  const view = async <T,>(ix: Instruction, d: Decoder<T>) => (await simulateView(rpc, payer, [ix], d, opts)).value;
  const release = async () => {
    for (let lo = 0n, hi = 2n ** 64n - 1n; ;) {
      ({ lo, hi } = await view(engine.getViewUsableReleaseInstruction({ ...core, trader, lo, hi }), engine.getViewUsableReleaseReturnDecoder()));
      if (lo === hi) return lo;
    }
  };
  const [preview, usableReleaseAtoms] = await Promise.all([
    view(engine.getViewPreviewAccountInstruction({ ...core, trader }), engine.getViewPreviewAccountReturnDecoder()), release()]);
  return asEvm("previewAccount", { ...preview, usableReleaseAtoms });
}

/** Live orders on the current market epoch; best prices and touch sizes as `Book.sol` reports them (0 when empty). */
export function bookTouch(orders: ReturnType<typeof decodeBookOrders>, marketEpoch: bigint) {
  let bid = 0, ask = 0, bidSize = 0n, askSize = 0n;
  for (const o of orders) {
    if (o.marketEpoch !== marketEpoch) continue;
    if (o.isBuy) { if (o.tick > bid) { bid = o.tick; bidSize = 0n; } if (o.tick === bid) bidSize += o.size; }
    else { if (ask === 0 || o.tick < ask) { ask = o.tick; askSize = 0n; } if (o.tick === ask) askSize += o.size; }
  }
  return { bid, ask, bidSize, askSize };
}

export async function readSolanaMarket(rpc: SimulateRpc, read: (a: readonly Address[]) => Promise<SolanaPinnedRead<(SolanaAccount | null)[]>>,
  m: SolanaMarketRef, payer: Address) {
  const core = { market: m.engine as Address, traders: m.traders as Address, observations: m.observations as Address, reserve: m.reserve as Address };
  const accounts = await read([core.market, m.book as Address]);
  const [marketAcc, bookAcc] = accounts.value;
  if (!marketAcc || marketAcc.owner !== engine.EROS_ENGINE_PROGRAM_ADDRESS) throw new Error("Market account not found for this deployment.");
  if (!bookAcc || bookAcc.owner !== engine.EROS_ENGINE_PROGRAM_ADDRESS) throw new Error("Book account not found for this deployment.");
  const state = engine.getMarketAccountDecoder().decode(marketAcc.data);
  const listing = decodeEngineListing(state.engine), svc = decodeEngineServiceState(state.engine);
  const orders = decodeBookOrders(bookAcc.data);
  const opts = { minContextSlot: accounts.slot };
  const view = <T,>(ix: Instruction, d: Decoder<T>) => simulateView(rpc, payer, [ix], d, opts);
  const [risk, settlement, profile, slacks, liq, freshness, caps, ready, depth] = await Promise.all([
    view(engine.getViewMarketRiskInstruction(core), engine.getViewMarketRiskReturnDecoder()),
    view(engine.getViewSettlementStatusInstruction(core), engine.getViewSettlementStatusReturnDecoder()),
    view(engine.getViewActiveProfileInstruction(core), engine.getViewActiveProfileReturnDecoder()),
    view(engine.getViewCoverageSlacksInstruction(core), engine.getViewCoverageSlacksReturnDecoder()),
    view(engine.getViewLiquidationSlotBudgetInstruction(core), engine.getViewLiquidationSlotBudgetReturnDecoder()),
    view(engine.getViewFreshnessInstruction(core), engine.getViewFreshnessReturnDecoder()),
    view(engine.getViewLeverageCapsInstruction(core), engine.getViewLeverageCapsReturnDecoder()),
    view(engine.getViewPriceReadyInstruction(core), engine.getViewPriceReadyReturnDecoder()),
    view(engine.getViewBookDepthInstruction({ ...core, book: m.book as Address }), engine.getViewBookDepthReturnDecoder()),
  ]);
  const touch = bookTouch(orders, svc.marketOrderEpoch);
  const pair = (p: { first: ArrayLike<number>; second: ArrayLike<number> }, signed: boolean) =>
    [p.first, p.second].map((b) => (signed ? BigInt.asIntN(256, u256(b)) : u256(b)));
  const [s0, s1] = pair(slacks.value as never, true);
  const [longCap, shortCap] = pair(caps.value as never, false);
  const fresh = freshness.value as { freshThrough: bigint; epochFreshStop: bigint; movementRestricted: boolean };
  const budget = liq.value as { cap: bigint; remaining: bigint };
  return {
    block: accounts.slot,
    /** The slot's identity on Solana is the slot itself; kept for the EVM field name. */
    blockHash: `0x${accounts.slot.toString(16)}` as `0x${string}`,
    timestamp: accounts.timestamp,
    active: svc.active !== 0,
    halted: svc.halted !== 0,
    priceReady: ready.value as boolean,
    risk: asEvm("marketRiskView", risk.value),
    settlement: asEvm("getSettlementStatus", settlement.value),
    listing: {
      ...asEvm("listing", { ...listing, maxLiqLotsPerBlock: listing.maxLiqLotsPerSlot, fundingEnabled: listing.fundingEnabled !== 0,
        invalidRule: { fallbackListed: listing.fallbackListed !== 0, captureGraceSecs: listing.captureGraceSecs,
          fallbackPriceWad: listing.fallbackPriceWad, voidSecs: listing.voidSecs } }),
      marketId: hex(listing.marketId), sourceHash: hex(listing.sourceHash), rulesHash: hex(listing.rulesHash),
      indexSourceId: hex(listing.indexSourceId), indexRulesHash: hex(listing.indexRulesHash),
    },
    bestBid: touch.bid, bestAsk: touch.ask,
    touch,
    depth: asEvm("bookDepth", depth.value),
    oiLots: svc.oiAllLots,
    participants: svc.participants,
    epoch: { id: svc.epochId, start: svc.epochStart, end: svc.epochEnd, rate: svc.epochRate, stopped: svc.epochStopped !== 0 },
    tariff: { h0: svc.tariffHazard0WadPerDay, h1: svc.tariffHazard1WadPerDay, load: svc.tariffLoadWad },
    fundingEnabled: svc.fundingFeatureEnabled !== 0,
    profile: asEvm("activeProfile", profile.value),
    leverageCaps: { long: longCap, short: shortCap },
    reserve: { lots: svc.reserveLots, cashQ: svc.reserveCashQ },
    reserveCapBaseQ: svc.reserveCapBaseQ,
    slacks: { s0, s1 },
    liqBudget: { cap: budget.cap, remaining: budget.remaining },
    maxFills: getBookMaxFillsDecoder().decode(bookAcc.data),
    freshness: { freshThrough: fresh.freshThrough, movementRestricted: fresh.movementRestricted },
    orders,
  };
}
export type SolanaMarketSnapshot = Awaited<ReturnType<typeof readSolanaMarket>>;
