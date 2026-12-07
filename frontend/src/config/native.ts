// CP12 task 7: `@/config/native`. A market is native when the verified manifest lists its outcome
// vault (`outcomes`: vault, escrow, YES/NO mints). Its YES/NO OpenBook books are not in the manifest: they are read
// from the native program's registration account (`native_dex_markets`, see lib/solana/spot.ts). `yesBook` and
// `noBook` only exist for the shared type: they hold the vault address and nothing reads or sends to them on Solana.
import type { Address, Hex } from "viem";
import { solanaManifest } from "./solana";

/** A native market's binding: its outcome vault and YES/NO mints, verified on chain before any vault call. */
export type NativeBinding = {
  slug: string; marketId: Hex; vault: Address; vaultCodehash: Hex; yesToken: Address; noToken: Address;
  yesSymbol: string; noSymbol: string; yesBook: Address; noBook: Address; collateral: Address; scheduledT: number;
  /** A spot-only prediction market (no perp). */
  spotOnly?: boolean;
};
type Bound = NativeBinding & { engine: Address; escrow: Address };
let bindings: Map<string, Bound> | undefined;
function all() {
  if (bindings) return bindings;
  const m = solanaManifest();
  bindings = new Map(m.markets.flatMap((x) => x.outcomes ? [[x.engine as string, {
    slug: x.marketId, marketId: `0x${x.marketId}` as Hex, vault: x.outcomes.vault as Address, vaultCodehash: "0x" as Hex,
    yesToken: x.outcomes.yes.address as Address, noToken: x.outcomes.no.address as Address, yesSymbol: "YES", noSymbol: "NO",
    yesBook: x.outcomes.vault as Address, noBook: x.outcomes.vault as Address, collateral: m.mints.collateral.address as Address,
    scheduledT: Number(x.scheduledT), engine: x.engine as Address, escrow: x.outcomes.escrow as Address,
  } satisfies Bound] as const] : []));
  return bindings;
}
/** Kept for the shared imports; Solana has no spot-only market factory yet. */
export const SPOT_MARKET_FACTORY = "" as Address;
export const nativeBinding = (engine: string) => all().get(engine);
export const isSpotOnly = (_engine: string) => false;
export const nativeBindingForVault = (vault: string) => [...all().values()].find((b) => b.vault === vault);
export const nativeBindingForTarget = (target: string) => [...all().values()].find((b) => [b.vault, b.yesToken, b.noToken].includes(target as Address));
