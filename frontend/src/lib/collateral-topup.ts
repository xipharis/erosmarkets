// CP14 (owner, 2026-12-06): `@/lib/collateral-topup`. The ticket asks the engine itself how much
// collateral an order needs: one simulation of [deposit (what the free vault balance lacks), allocate X, previewOrder]
// with the owner's own accounts, at the snapshot's slot, then `planTopUp` picks the amount. Nothing is signed or sent
// here; the real steps are the ticket's approve/deposit/allocate/place, and the order is previewed again before it is sent.
import { useQuery } from "@tanstack/react-query";
import { address, createNoopSigner } from "@solana/kit";
import * as engine from "@eros/solana-clients/engine";
import { deployment, marketByEngine } from "@/config/deployment";
import { asEvm } from "./solana/market-snapshot";
import { rpc } from "./solana/rpc";
import { simulateView } from "./solana/simulate";
import { solanaTrader } from "./solana/trader";
import { planTopUp, type TopUpPreview, type TopUpRequest, type TopUpState } from "./solana/collateral-topup-core";

export async function simulateTopUp(r: TopUpRequest & { owner: string; order: NonNullable<TopUpRequest["order"]>; block: bigint },
  addAtoms: bigint): Promise<TopUpPreview> {
  const m = marketByEngine(r.engine);
  if (!m) throw new Error("This market is not in a verified deployment.");
  const owner = createNoopSigner(address(r.owner));
  const sdk = await solanaTrader({ engine: m.engine, ...m.solana }, owner, address(deployment.risk.collateralToken));
  // A first allocation registers the owner in the next row; trader ids are rows + 1 (eros-engine vault.rs).
  const traderId = r.traderId > 0 ? r.traderId : Number((r.participants ?? 0n) + 1n);
  const free = r.free ?? 0n, deposit = addAtoms > free ? addAtoms - free : 0n;
  const ixs = [...(deposit > 0n ? [sdk.deposit(deposit)] : []), sdk.allocate(addAtoms),
    sdk.previewOrder(traderId, { isBuy: r.order.isBuy, tick: r.order.tick, size: r.order.lots, reduceOnly: false })];
  const { value } = await simulateView(rpc as never, owner.address, ixs, engine.getViewPreviewOrderReturnDecoder(), { minContextSlot: r.block });
  const p = asEvm("previewOrder", value);
  return { rejection: Number(p.rejection), acceptedCapLots: BigInt(p.acceptedCapLots), eMinQ: p.eMinQ, requiredImQ: p.requiredImQ };
}

export function useCollateralTopUp(r: TopUpRequest): TopUpState {
  const q = useQuery({
    queryKey: ["collateral-topup", r.engine, r.owner, r.traderId, r.order?.isBuy, r.order?.tick, r.order?.lots.toString(),
      r.fresh, r.leverage, r.marketCashAtoms.toString(), r.free?.toString(), r.wallet?.toString(), r.block?.toString()],
    enabled: r.enabled && !!r.owner && !!r.order && r.block !== undefined && r.free !== undefined && r.wallet !== undefined,
    queryFn: () => {
      const req = r as Parameters<typeof simulateTopUp>[0];
      return planTopUp({ ...req.order, fresh: r.fresh, leverage: r.leverage, markWad: r.markWad, marketCashAtoms: r.marketCashAtoms,
        budgetAtoms: r.free! + r.wallet! }, (x) => simulateTopUp(req, x));
    },
    staleTime: 3500, retry: 1,
  });
  return { supported: true, data: q.data, isError: q.isError };
}
