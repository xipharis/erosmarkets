// CP12: the Solana build's `@/lib/market-discovery`. Same exports as `lib/market-discovery.ts`.
// - `resolveMarket`: only a base58 market account listed in the verified manifest opens a terminal.
// - `readAssets`: the collateral vault PDA and mint from the verified manifest; the mint's decimals are checked
//   on chain against the manifest (a mismatch is refused, as the EVM reader refuses an unexpected configuration).
// - `discoverMarkets`: the verified manifest's markets plus any market ids the CP11 indexer has seen; on Solana a
//   market opens only from the manifest (it carries the market's account set), so indexed-only ids are listed as ids.
import { address, isAddress } from "@solana/kit";
import { deployment, marketByEngine, markets, oracleMarkets, type MarketManifest } from "@/config/deployment";
import { INDEXER_URL, indexerQuery } from "../history";
import { rpc as client } from "./rpc";

export async function resolveMarket(engine: string): Promise<MarketManifest | undefined> {
  return isAddress(engine) ? marketByEngine(engine) : undefined;
}

let verifiedMint: Promise<void> | undefined;
export async function readAssets(engine: string, _block: bigint) {
  if (!marketByEngine(engine)) throw new Error("Market is not in a verified deployment.");
  verifiedMint ??= (async () => {
    const supply = await client.getTokenSupply(address(deployment.risk.collateralToken), { commitment: "confirmed" }).send();
    if (supply.value.decimals !== deployment.risk.collateralDecimals) throw new Error("Unsupported collateral configuration.");
  })().catch((e) => { verifiedMint = undefined; throw e; });
  await verifiedMint;
  return { vault: deployment.risk.collateralVault, token: deployment.risk.collateralToken, decimals: deployment.risk.collateralDecimals,
    symbol: deployment.risk.collateralSymbol } as const;
}

export async function readIndexedMarketIds(query: typeof indexerQuery = indexerQuery): Promise<`0x${string}`[]> {
  const ids = new Set<`0x${string}`>();
  for (let offset = 0; offset < 100000;) {
    const limit = Math.min(1000, 100000 - offset);
    const r = await query<{ Market: { id: `0x${string}` }[] }>("query($offset:Int!,$limit:Int!){Market(order_by:{id:asc},limit:$limit,offset:$offset){id}}", { offset, limit });
    if (r.Market.length > limit) throw new Error("Market discovery exceeded the requested page size.");
    if (r.Market.length === 0) return [...ids];
    r.Market.forEach((m) => ids.add(m.id));
    offset += r.Market.length;
  }
  throw new Error("Market discovery exceeded the pagination limit.");
}

export async function discoverMarkets() {
  const ids = new Set(oracleMarkets.map((m) => m.id));
  let indexed = false;
  if (INDEXER_URL) { (await readIndexedMarketIds()).forEach((id) => ids.add(id)); indexed = true; }
  const block = BigInt(await client.getSlot({ commitment: "finalized" }).send());
  return { markets, oracleIds: [...ids], indexed, block };
}
