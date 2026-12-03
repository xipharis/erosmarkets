"use client";
// CP12 task 3: the Solana build's `@/lib/reads` (selected by next.config when NEXT_PUBLIC_CHAIN=solana). Same hook
// names, query behaviour and snapshot shapes as `lib/reads.ts`; reads are pinned `getMultipleAccounts` batches plus
// simulated `view_*` instructions (see `market-snapshot.ts`). EVM-only concepts map as follows:
// - block → slot (`useHead` follows the finalized slot and rejects a stale or future block time, as on EVM);
// - token allowance → not needed on Solana (the deposit instruction moves tokens with the owner's signature), so
//   it is reported as the maximum and the approve step never shows.
import { useEffect, useRef, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { address, createSolanaRpc, getU256Decoder, getProgramDerivedAddress, getAddressEncoder, type Address } from "@solana/kit";
import { findAssociatedTokenPda, TOKEN_PROGRAM_ADDRESS } from "@solana-program/token";
import * as engine from "@eros/solana-clients/engine";
import { SOLANA_READ_RPC, solanaManifest } from "@/config/solana";
import { marketByEngine } from "@/config/deployment";
import { bookTicks } from "../book-depth";
import type { LiveSeries } from "../live-series";
const emptySeries = (): LiveSeries => ({ index: [], perp: [], trades: [] });
import { createSolanaPinnedReader } from "./pinned-read";
import { readSolanaMarket, toEvmValue, type SolanaMarketSnapshot } from "./market-snapshot";
import { simulateView } from "./simulate";
import { engineAbi } from "@/abi/engine";

const rpcUrl = SOLANA_READ_RPC.startsWith("/") && typeof window !== "undefined" ? new URL(SOLANA_READ_RPC, window.location.origin).toString() : SOLANA_READ_RPC;
export const client = createSolanaRpc(rpcUrl);
const reader = createSolanaPinnedReader(client as never, {});
/** Views are simulations; any existing account can pay. The deployment's upgrade authority is a funded, public one. */
const viewPayer = () => {
  const m = solanaManifest();
  const payer = m.programs.engine.upgradeAuthority ?? m.configuration.governance;
  if (!payer) throw new Error("The deployment names no funded account to simulate reads.");
  return address(payer);
};
export const erc20Abi = [] as const;
const MAX_U256 = (1n << 256n) - 1n;

function refFor(engineAddress: string) {
  const m = marketByEngine(engineAddress) as unknown as { engine: string; solana: { book: string; traders: string; observations: string; reserve: string } } | undefined;
  if (!m) throw new Error("This market is not part of the verified deployment.");
  return { engine: m.engine, ...m.solana };
}

/** Finalized slot, polled. Every snapshot pins to one slot from here (frontend.md R3). */
export function useHead() {
  return useSticky(useQuery({
    queryKey: ["head"],
    queryFn: async () => {
      const slot = await client.getSlot({ commitment: "finalized" }).send();
      const time = await client.getBlockTime(slot).send();
      if (time === null) throw new Error("RPC finalized slot has no block time.");
      const age = Date.now() - Number(time) * 1000;
      if (age < -5000 || age > 30000) throw new Error("RPC finalized head is stale or has an invalid timestamp.");
      return { number: BigInt(slot), timestamp: BigInt(time), at: Date.now() };
    },
    refetchInterval: 4000,
    staleTime: 3500,
  }));
}

function useSticky<T extends { data: unknown }>(q: T, scope = "public"): T {
  const last = useRef<{ scope: string; data: T["data"] }>({ scope, data: undefined });
  if (last.current.scope !== scope) last.current = { scope, data: undefined };
  if (q.data !== undefined) last.current.data = q.data;
  return { ...q, data: q.data ?? last.current.data };
}

export type MarketSnapshot = SolanaMarketSnapshot;
export function useMarket(engineAddress: string, block: bigint | undefined) {
  return useSticky(useQuery(marketOptions(engineAddress, block)), engineAddress);
}
export function marketOptions(engineAddress: string, block: bigint | undefined) {
  return {
    queryKey: ["market", engineAddress],
    enabled: block !== undefined,
    refetchInterval: 4000,
    staleTime: 3500,
    queryFn: () => readSolanaMarket(client as never, (a) => reader.readAccounts(a), refFor(engineAddress), viewPayer()),
  };
}

const limbs = (xs: readonly bigint[]) => xs.reduce((acc, x, i) => acc | (BigInt(x) << BigInt(64 * i)), 0n);
const evm = (fn: string, v: unknown) => {
  const f = (engineAbi as readonly { type: string; name?: string; outputs?: readonly { type: string; components?: never }[] }[])
    .find((x) => x.type === "function" && x.name === fn)!;
  return toEvmValue(v, f.outputs![0] as never);
};

async function readTrader(engineAddress: string, owner: string, minSlot: bigint) {
  const ref = refFor(engineAddress);
  const m = solanaManifest();
  const program = engine.EROS_ENGINE_PROGRAM_ADDRESS;
  const seed = (a: string) => getAddressEncoder().encode(address(a));
  const [traderIndex] = await getProgramDerivedAddress({ programAddress: program, seeds: ["trader", seed(ref.engine), seed(owner)] });
  const [vaultAccount] = await engine.findVaultAccountPda({ owner: address(owner) });
  const mint = address(m.mints.collateral.address);
  const [ownerToken] = await findAssociatedTokenPda({ owner: address(owner), mint, tokenProgram: TOKEN_PROGRAM_ADDRESS });
  const read = await reader.readAccounts([traderIndex, vaultAccount, ownerToken]);
  if (read.slot < minSlot) throw new Error("Account read is older than the market snapshot.");
  const [idx, vault, token] = read.value;
  const assets = { vault: m.pdas.collateralVault, token: m.mints.collateral.address };
  const free = vault && vault.owner === program ? limbs(engine.getVaultAccountDecoder().decode(vault.data).freeAtoms) : 0n;
  // SPL token account: amount is the u64 at byte 64.
  const wallet = token && token.owner === TOKEN_PROGRAM_ADDRESS ? new DataView(token.data.buffer, token.data.byteOffset).getBigUint64(64, true) : 0n;
  const base = { block: read.slot, assets, free, wallet, allowance: MAX_U256 };
  if (!idx || idx.owner !== program) return { ...base, traderId: 0, account: null };
  const traderId = engine.getTraderIndexDecoder().decode(idx.data).id;
  const core = { market: address(ref.engine), traders: address(ref.traders), observations: address(ref.observations), reserve: address(ref.reserve) };
  const opts = { minContextSlot: read.slot };
  const [preview, riskView, claimable] = await Promise.all([
    simulateView(client as never, viewPayer(), [engine.getViewPreviewAccountInstruction({ ...core, trader: traderId })], engine.getViewPreviewAccountReturnDecoder(), opts),
    simulateView(client as never, viewPayer(), [engine.getViewAccountRiskInstruction({ ...core, trader: traderId })], engine.getViewAccountRiskReturnDecoder(), opts),
    simulateView(client as never, viewPayer(), [engine.getViewClaimableAtomsInstruction({ ...core, owner: address(owner) })], engine.getViewClaimableAtomsReturnDecoder(), opts),
  ]);
  return { ...base, traderId, account: {
    preview: evm("previewAccount", preview.value) as never, riskView: evm("accountRiskView", riskView.value) as never,
    claimable: getU256Decoder().decode(Uint8Array.from(claimable.value as ArrayLike<number>)),
    // Not yet read on Solana (TraderTable row bridge): reported as not claimed and no position version, which
    // disables only the position-basis estimate. Recorded in STATUS as an open CP12 item.
    claimed: false, positionVersion: undefined as bigint | undefined,
  } };
}
export type TraderSnapshot = Awaited<ReturnType<typeof readTrader>>;

export function useTrader(engineAddress: string, owner: string | undefined, block: bigint | undefined) {
  return useSticky(useQuery({
    queryKey: ["trader", engineAddress, owner],
    enabled: !!owner && block !== undefined,
    refetchInterval: 4000,
    staleTime: 3500,
    queryFn: () => readTrader(engineAddress, owner!, 0n),
  }), `${engineAddress}:${owner ?? "disconnected"}`);
}

export function tradingSnapshotOptions(engineAddress: string, owner: string | undefined, block: bigint | undefined,
  readPublicMarket: () => Promise<MarketSnapshot> = marketOptions(engineAddress, block).queryFn) {
  return {
    queryKey: ["trading-snapshot", engineAddress, owner],
    enabled: block !== undefined,
    refetchInterval: 4000,
    staleTime: 3500,
    queryFn: async () => {
      const market = await readPublicMarket();
      if (!owner) return { market, trader: undefined, accountError: false };
      try {
        return { market, trader: await readTrader(engineAddress, owner, market.block), accountError: false };
      } catch {
        return { market, trader: undefined, accountError: true };
      }
    },
  };
}
export function useTradingSnapshot(engineAddress: string, owner: string | undefined, block: bigint | undefined) {
  const qc = useQueryClient();
  return useSticky(useQuery(tradingSnapshotOptions(engineAddress, owner, block, () => qc.fetchQuery(marketOptions(engineAddress, block)))),
    `${engineAddress}:${owner ?? "disconnected"}`);
}

export type Level = { tick: number; bidLots: bigint; askLots: bigint };
export function useLadder(engineAddress: string, block: bigint | undefined, bestBid: number, bestAsk: number, span = 30) {
  return useQuery(ladderOptions(engineAddress, block, bestBid, bestAsk, span));
}
/** Gross resting size per tick around the touch, from the same book account the snapshot reads. */
export function ladderOptions(engineAddress: string, block: bigint | undefined, bestBid: number, bestAsk: number, span = 30) {
  return {
    queryKey: ["ladder", engineAddress, bestBid, bestAsk, span],
    enabled: block !== undefined,
    refetchInterval: 4000,
    staleTime: 3500,
    queryFn: async (): Promise<Level[]> => {
      if (bestBid === 0 && bestAsk === 0) return [];
      const snap = await readSolanaMarket(client as never, (a) => reader.readAccounts(a), refFor(engineAddress), viewPayer());
      const epoch = snap.orders.length ? undefined : undefined;
      void epoch;
      return bookTicks(bestBid, bestAsk, span).map((tick) => ({ tick,
        bidLots: snap.orders.filter((o) => o.isBuy && o.tick === tick).reduce((s, o) => s + o.size, 0n),
        askLots: snap.orders.filter((o) => !o.isBuy && o.tick === tick).reduce((s, o) => s + o.size, 0n) }));
    },
  };
}

export type { Point, Trade } from "../live-series";
/** Price history comes from the CP11 indexer on Solana; until it is wired the chart shows no points (not invented ones). */
export function useLiveSeries(_engine: string, _head: bigint | undefined): LiveSeries {
  const [series] = useState(emptySeries);
  useEffect(() => {}, []);
  return series;
}

export function useOracleMarket(_id: string, _engine?: string) {
  return useQuery({
    queryKey: ["oracle-market", _id],
    queryFn: async (): Promise<never> => { throw new Error("Resolution status is not available on Solana yet."); },
    retry: false,
  });
}
