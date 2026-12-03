"use client";
// CP12: the Solana build's `@/lib/order-reads`. The EVM app finds its order ids from recent logs, this browser's
// memory and the indexer, then reads each order. On Solana the book account holds every resting order with its
// trader id, so the trader's orders come straight from one pinned read of the book, the market and the trader table,
// and the list is complete. Liveness uses the same rule as EVM (`lib/orders.ts` `orderStatus`: epochs, expiry,
// reduce-only position version).
import { useQuery } from "@tanstack/react-query";
import { address } from "@solana/kit";
import * as engine from "@eros/solana-clients/engine";
import { decodeBookOrders, decodeEngineServiceState, decodeTraderRowState } from "@eros/solana-clients/layouts";
import { chain } from "@/config/chain";
import { marketByEngine } from "@/config/deployment";
import { openOrdersAt, rememberOrders } from "../orders";
import { createSolanaPinnedReader } from "./pinned-read";
import { rpc } from "./rpc";

const reader = createSolanaPinnedReader(rpc as never, {});

export async function readSolanaOrders(engineAddress: string, owner: string, traderId: number, minSlot: bigint) {
  const m = marketByEngine(engineAddress) as unknown as { engine: string; solana: { book: string; traders: string } } | undefined;
  if (!m) throw new Error("This market is not part of the verified deployment.");
  const read = await reader.readAccounts([address(m.engine), address(m.solana.book), address(m.solana.traders)]);
  if (read.slot < minSlot) throw new Error("Account read is older than the market snapshot.");
  const [market, book, table] = read.value;
  for (const a of [market, book, table]) if (!a || a.owner !== engine.EROS_ENGINE_PROGRAM_ADDRESS) throw new Error("Market accounts not found for this deployment.");
  const marketEpoch = decodeEngineServiceState(engine.getMarketAccountDecoder().decode(market!.data).engine).marketOrderEpoch;
  const row = decodeTraderRowState(table!.data, traderId);
  const mine = decodeBookOrders(book!.data).filter((o) => o.owner === traderId).map((o) => ({
    id: o.orderId, owner: o.owner, size: o.size, tick: o.tick, flags: o.flags, gen: Math.floor(o.orderId / 2 ** 24),
    marketEpoch: o.marketEpoch, accountEpoch: o.accountEpoch, reduceVersion: o.reduceVersion, expiryBlock: Number(o.expirySlot) }));
  rememberOrders(chain.id, m.engine, owner, mine.map((o) => o.id));
  return { block: read.slot, complete: true, orders: openOrdersAt(mine, { traderId, block: read.slot, marketEpoch,
    accountEpoch: row.orderEpoch, positionVersion: row.positionVersion }) };
}

export function useOrders(engineAddress: string, owner: string | undefined, traderId: number | undefined, block: bigint | undefined) {
  return useQuery({
    queryKey: ["orders", engineAddress, owner, traderId],
    enabled: !!owner && traderId !== undefined && block !== undefined,
    refetchInterval: 4000,
    staleTime: 3500,
    queryFn: async () => (!traderId ? { block: block!, complete: true, orders: [] } : readSolanaOrders(engineAddress, owner!, traderId, block!)),
  });
}
