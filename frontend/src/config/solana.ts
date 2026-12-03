// CP12: the Solana deployment the frontend serves, from the verified manifest (`public-manifest.solana.json`),
// and its display helpers. The EVM `config/chain.ts` and `config/deployment.ts` are unchanged.
import { parseSolanaManifest } from "@eros/solana-clients/manifest";
import verified from "@/config/public-manifest.solana.json";

/** Clusters this app may serve. Mainnet is not authorized (CLAUDE.md), so it has no explorer mapping. */
export type SolanaCluster = "localnet" | "devnet";

export function solanaExplorer(cluster: string, localRpcUrl?: string) {
  const base = "https://explorer.solana.com";
  let query: string;
  if (cluster === "devnet") query = "cluster=devnet";
  else if (cluster === "localnet") query = `cluster=custom&customUrl=${encodeURIComponent(localRpcUrl ?? "http://127.0.0.1:8899")}`;
  else throw new Error(`Unsupported Solana cluster: ${cluster}`);
  return {
    address: (a: string) => `${base}/address/${a}?${query}`,
    tx: (signature: string) => `${base}/tx/${signature}?${query}`,
  };
}

/** Parsed lazily: an EVM build never evaluates the Solana manifest. */
let parsed: ReturnType<typeof parseSolanaManifest> | undefined;
export function solanaManifest() {
  parsed ??= parseSolanaManifest(verified);
  if (!parsed.verifiedAt) throw new Error("Verified Solana deployment required.");
  return parsed;
}

/** Browser reads go through the server's RPC proxy (the provider key stays server-side, `SOLANA_RPC_URL`). */
/** Highest compute-unit price (micro-lamports) the app will add to a user transaction; the CP10 quote rule picks the
 * largest recent fee up to this cap. An operator setting, never a built-in guess: 0 (no priority fee) unless set. */
export const SOLANA_MAX_PRIORITY_FEE_MICROLAMPORTS = (() => {
  const v = process.env.NEXT_PUBLIC_SOLANA_MAX_PRIORITY_FEE_MICROLAMPORTS ?? "0";
  if (!/^\d{1,12}$/.test(v)) throw new Error("NEXT_PUBLIC_SOLANA_MAX_PRIORITY_FEE_MICROLAMPORTS must be a whole number.");
  return BigInt(v);
})();
export const SOLANA_READ_RPC = process.env.NEXT_PUBLIC_SOLANA_READ_RPC_URL || "/api/solana-rpc";
export const solanaLinks = () => solanaExplorer(solanaManifest().cluster, process.env.NEXT_PUBLIC_SOLANA_EXPLORER_RPC_URL);
