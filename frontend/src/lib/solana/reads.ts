"use client";
// CP12 task 3: the Solana build's `@/lib/reads` (selected by next.config when NEXT_PUBLIC_CHAIN=solana). Same hook
// names, query behaviour and snapshot shapes as `lib/reads.ts`; reads are pinned `getMultipleAccounts` batches plus
// simulated `view_*` instructions (see `market-snapshot.ts`). EVM-only concepts map as follows:
// - block → slot (`useHead` follows the finalized slot and rejects a stale or future block time, as on EVM);
// - token allowance → not needed on Solana (the deposit instruction moves tokens with the owner's signature), so
//   it is reported as the maximum and the approve step never shows.
import { useEffect, useRef, useState } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { address, getU256Decoder, getProgramDerivedAddress, getAddressEncoder, type Address } from "@solana/kit";
import { findAssociatedTokenPda, TOKEN_PROGRAM_ADDRESS } from "@solana-program/token";
import * as engine from "@eros/solana-clients/engine";
import { decodeTraderRowState } from "@eros/solana-clients/layouts";
import { solanaManifest } from "@/config/solana";
import { deployment, marketByEngine } from "@/config/deployment";
import { bookTicks } from "../book-depth";
import type { LiveSeries } from "../live-series";
const emptySeries = (): LiveSeries => ({ index: [], perp: [], trades: [] });
import { createSolanaPinnedReader, type SolanaAccount, type SolanaPinnedRead } from "./pinned-read";
import { asEvm, readSolanaMarket, type SolanaMarketSnapshot } from "./market-snapshot";
import { simulateView } from "./simulate";

import { rpc } from "./rpc";
import { readSolanaOracleSnapshot } from "./oracle-reads";
import { ensureDeployment } from "./deployment-check";
/** Shared code reads through the EVM-shaped client (`lib/reads` exports it on EVM too). */
export { client } from "./public-client";
const reader = createSolanaPinnedReader(rpc as never, {});
/** Accounts at one slot, never older than a slot already shown (the shared reader). */
export const readPinnedAccounts = (keys: Address[]) => reader.readAccounts(keys);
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
      const slot = await rpc.getSlot({ commitment: "finalized" }).send();
      const time = await rpc.getBlockTime(slot).send();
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
    queryFn: () => readSolanaMarket(rpc as never, (a) => reader.readAccounts(a), refFor(engineAddress), viewPayer()),
  };
}

const limbs = (xs: readonly bigint[]) => xs.reduce((acc, x, i) => acc | (BigInt(x) << BigInt(64 * i)), 0n);
async function traderKeys(engineAddress: string, owner: string) {
  const ref = refFor(engineAddress);
  const program = engine.EROS_ENGINE_PROGRAM_ADDRESS;
  const seed = (a: string) => getAddressEncoder().encode(address(a));
  const [traderIndex] = await getProgramDerivedAddress({ programAddress: program, seeds: ["trader", seed(ref.engine), seed(owner)] });
  const [vaultAccount] = await engine.findVaultAccountPda({ owner: address(owner) });
  const mint = address(solanaManifest().mints.collateral.address);
  const [ownerToken] = await findAssociatedTokenPda({ owner: address(owner), mint, tokenProgram: TOKEN_PROGRAM_ADDRESS });
  return [traderIndex, vaultAccount, ownerToken, address(ref.traders)];
}
async function readTrader(engineAddress: string, owner: string, minSlot: bigint) {
  const read = await reader.readAccounts(await traderKeys(engineAddress, owner));
  if (read.slot < minSlot) throw new Error("Account read is older than the market snapshot.");
  return decodeTrader(engineAddress, owner, read);
}
/** The trader snapshot from one account batch (`traderKeys` order); `block` is that batch's slot. */
async function decodeTrader(engineAddress: string, owner: string, read: { slot: bigint; value: readonly ({ owner: string; data: Uint8Array } | null)[] }) {
  const ref = refFor(engineAddress);
  const m = solanaManifest();
  const program = engine.EROS_ENGINE_PROGRAM_ADDRESS;
  const [idx, vault, token, table] = read.value;
  const assets = { vault: m.pdas.collateralVault, token: m.mints.collateral.address, decimals: deployment.risk.collateralDecimals,
    symbol: deployment.risk.collateralSymbol };
  const free = vault && vault.owner === program ? limbs(engine.getVaultAccountDecoder().decode(vault.data).freeAtoms) : 0n;
  // SPL token account: amount is the u64 at byte 64.
  const wallet = token && token.owner === TOKEN_PROGRAM_ADDRESS ? new DataView(token.data.buffer, token.data.byteOffset).getBigUint64(64, true) : 0n;
  const base = { block: read.slot, assets, free, wallet, allowance: MAX_U256 };
  if (!idx || idx.owner !== program) return { ...base, traderId: 0, account: null };
  const traderId = engine.getTraderIndexDecoder().decode(idx.data).id;
  if (!table || table.owner !== program) throw new Error("Trader table not found for this deployment.");
  const row = decodeTraderRowState(table.data, traderId);
  const core = { market: address(ref.engine), traders: address(ref.traders), observations: address(ref.observations), reserve: address(ref.reserve) };
  const opts = { minContextSlot: read.slot };
  const [preview, riskView, claimable] = await Promise.all([
    simulateView(rpc as never, viewPayer(), [engine.getViewPreviewAccountInstruction({ ...core, trader: traderId })], engine.getViewPreviewAccountReturnDecoder(), opts),
    simulateView(rpc as never, viewPayer(), [engine.getViewAccountRiskInstruction({ ...core, trader: traderId })], engine.getViewAccountRiskReturnDecoder(), opts),
    simulateView(rpc as never, viewPayer(), [engine.getViewClaimableAtomsInstruction({ ...core, owner: address(owner) })], engine.getViewClaimableAtomsReturnDecoder(), opts),
  ]);
  return { ...base, traderId, account: {
    preview: asEvm("previewAccount", preview.value), riskView: asEvm("accountRiskView", riskView.value),
    claimable: getU256Decoder().decode(Uint8Array.from(claimable.value as ArrayLike<number>)),
    // From the same pinned batch: the TraderTable row (compiler-derived offsets, `decodeTraderRowState`).
    claimed: row.claimed, positionVersion: row.positionVersion as bigint | undefined,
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
      if (!owner) return { market: await readPublicMarket(), trader: undefined, accountError: false };
      // EVM reads the market and the account at one block (the ticket and funding controls require equal blocks).
      // Solana cannot read a past slot, so both come from ONE getMultipleAccounts batch: the market snapshot's
      // accounts plus the trader's, at the same slot; their views are simulated at or after that slot.
      const keys = await traderKeys(engineAddress, owner);
      let mine: SolanaPinnedRead<(SolanaAccount | null)[]> | undefined;
      const market = await readSolanaMarket(rpc as never, async (a) => {
        const r = await reader.readAccounts([...a, ...keys]);
        mine = { ...r, value: r.value.slice(a.length) };
        return { ...r, value: r.value.slice(0, a.length) };
      }, refFor(engineAddress), viewPayer());
      try {
        return { market, trader: await decodeTrader(engineAddress, owner, mine!), accountError: false };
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
      const snap = await readSolanaMarket(rpc as never, (a) => reader.readAccounts(a), refFor(engineAddress), viewPayer());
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

export function useOracleMarket(id: `0x${string}`, engine?: string) {
  return useQuery({
    queryKey: ["oracle-market", id, engine],
    refetchInterval: 15000,
    queryFn: async () => {
      await ensureDeployment(engine ?? solanaManifest().pdas.registry);
      return readSolanaOracleSnapshot(id, engine, (keys) => reader.readAccounts(keys));
    },
  });
}
