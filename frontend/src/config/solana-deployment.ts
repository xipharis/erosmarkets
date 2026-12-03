// CP12: the Solana build's `@/config/deployment` (selected by next.config when NEXT_PUBLIC_CHAIN=solana).
// Same exports and shapes as `config/deployment.ts`; values come from the verified Solana manifest. Market titles
// come from `market-metadata.solana.json`, keyed by market id (a market without metadata is not shown).
import { solanaManifest } from "./solana";
import metadata from "./market-metadata.solana.json";

const parsed = solanaManifest();
/** `chainId` is the indexer label (see `solana-chain.ts`), so `lib/history`'s deployment binding works unchanged. */
export const publicManifest = { ...parsed, chainId: Number(process.env.NEXT_PUBLIC_SOLANA_CHAIN_ID || 0),
  /** The EVM manifest's `contracts`, for the roles that exist on Solana: the engine program holds collateral in its
   * vault PDA (SD-09), the oracle program and its registry PDA replace ResolutionOracle and MarketRegistry. */
  contracts: {
    CollateralVault: { address: parsed.pdas.collateralVault },
    CollateralToken: { address: parsed.mints.collateral.address },
    MarketRegistry: { address: parsed.pdas.registry },
    ResolutionOracle: { address: parsed.programs.oracle.address },
  } };
export const deploymentManifests = [publicManifest];
export function manifestForEngine(engine: string) {
  return deploymentManifests.find((m) => m.markets.some((x) => x.engine === engine));
}
export const deployment = {
  chainId: publicManifest.chainId,
  risk: {
    collateralVault: parsed.pdas.collateralVault,
    collateralToken: parsed.mints.collateral.address,
    collateralDecimals: parsed.mints.collateral.decimals,
    collateralSymbol: "tUSDC",
  },
  oracle: {
    resolutionOracle: parsed.programs.oracle.address,
    marketRegistry: parsed.pdas.registry,
    umaAdapter: parsed.programs.venue.address,
    bondToken: parsed.mints.collateral.address,
    deployBlock: BigInt(parsed.deploySlot),
  },
} as const;

type Meta = { title: string; short: string; source?: string; category?: string; archived?: boolean };
export type MarketManifest = {
  engine: string; marketId: `0x${string}`; listingHash: `0x${string}`; deployBlock: bigint;
  title: string; short: string; oracleMarketId: `0x${string}` | null;
  resolution: "MANUAL_TEST_AUTHORITY" | "ORACLE"; fixture: boolean; role: "demo" | "terminal-test";
  archived?: boolean; category?: string; source?: string;
  /** Solana accounts the engine instructions need. */
  solana: { book: string; traders: string; observations: string; reserve: string; marketCore: string; resolution: string };
};
const hex = (s: string) => `0x${s.replace(/^0x/, "")}` as `0x${string}`;
export const markets: MarketManifest[] = parsed.markets.flatMap((m) => {
  const meta = (metadata as Record<string, Meta>)[m.marketId.replace(/^0x/, "")];
  if (!meta) return [];
  return [{
    engine: m.engine, marketId: hex(m.marketId), listingHash: hex(m.listingHash), deployBlock: BigInt(parsed.deploySlot),
    title: meta.title, short: meta.short, category: meta.category, source: meta.source, archived: meta.archived ?? false,
    oracleMarketId: hex(m.marketId), resolution: "ORACLE" as const, fixture: parsed.cluster === "localnet", role: "demo" as const,
    solana: { book: m.book, traders: m.traders, observations: m.observations, reserve: m.reserve, marketCore: m.marketCore, resolution: m.resolution },
  }];
});
if (new Set(markets.map((m) => m.engine)).size !== markets.length) throw new Error("Duplicate market deployment.");
/** On Solana the native outcome market trades on the CP08 order-book DEX. */
export const isNativeMarket = (m: Pick<MarketManifest, "source">) => m.source?.startsWith("Eros native") ?? false;
export const oracleMarkets = markets.map((m) => ({ id: m.marketId,
  note: parsed.cluster === "localnet" ? "Local validator fixture market. Test collateral; nothing here has real value." : "Solana devnet market. Test collateral." }));
export const marketByEngine = (engine: string) => markets.find((m) => m.engine === engine);
