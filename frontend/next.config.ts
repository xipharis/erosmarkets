import path from "node:path";
import type { NextConfig } from "next";
import { readFileSync, realpathSync } from "node:fs";
// The Solana module swaps (one table, also used by `npm run typecheck:solana`).
import solanaAliases from "./solana-aliases.json";

const repoRoot = path.resolve(__dirname, "..");
// Test-only replacements are selected server-side and use a separate build directory.
// Public builds keep their verified testnet manifest and Privy provider unchanged.
const e2eManifest = process.env.EROS_E2E_MANIFEST;
const e2eAliases: Record<string, string> = {};
let e2eRpc: string | undefined;
if (e2eManifest) {
  const filename = realpathSync(e2eManifest);
  if (!filename.startsWith(realpathSync(path.join(repoRoot, "tmp")) + path.sep)) throw new Error("E2E manifests must be in this repository's ignored tmp directory");
  const manifest = JSON.parse(readFileSync(filename, "utf8"));
  const publicFields = new Set(["manifestVersion", "scope", "chainId", "sourceCommit", "riskScenario", "sourceMode", "calibrationEvidence", "provenance", "verifiedAt", "contracts", "markets", "accounts"]);
  if (Object.keys(manifest).some(key => !publicFields.has(key))) throw new Error("Use the sanitized public-manifest.json; private/runtime manifests must not enter a browser build");
  const rpc = new URL(process.env.EROS_E2E_RPC_URL || "");
  if (manifest.scope !== "local-only" || manifest.chainId !== 31337 || !manifest.verifiedAt
    || rpc.protocol !== "http:" || rpc.hostname !== "127.0.0.1" || rpc.username || rpc.password || rpc.search || rpc.hash || rpc.pathname !== "/") throw new Error("E2E requires a verified local manifest and loopback RPC");
  e2eRpc = rpc.toString();
  for (const [name, file] of Object.entries({ "@/config/deployment": "local-deployment.ts", "@/config/chain": "local-chain.ts", "@/components/providers": "local-providers.tsx" })) e2eAliases[name] = path.join(__dirname, "e2e/support", file);
  e2eAliases["@eros-e2e/manifest"] = filename;
}

// CP12 local Solana stack (frontend/scripts/solana-dev-stack.sh): its verified localnet manifest replaces the committed
// example for this build only. Same rules as above: repository tmp/ only, localnet, verified, public fields only.
const solanaDevManifest = process.env.EROS_E2E_SOLANA_MANIFEST;
if (solanaDevManifest) {
  if (e2eManifest) throw new Error("Choose one local manifest: EVM or Solana");
  const filename = realpathSync(solanaDevManifest);
  if (!filename.startsWith(realpathSync(path.join(repoRoot, "tmp")) + path.sep)) throw new Error("Local Solana manifests must be in this repository's ignored tmp directory");
  const manifest = JSON.parse(readFileSync(filename, "utf8"));
  if (manifest.chain !== "solana" || manifest.cluster !== "localnet" || !manifest.verifiedAt) throw new Error("A verified localnet Solana manifest is required");
  e2eAliases["@/config/public-manifest.solana.json"] = filename;
}

// CP12 chain selection (task 1): NEXT_PUBLIC_CHAIN=solana swaps the chain-specific modules for their Solana
// versions at build time (table: solana-aliases.json). Components import the same names, and an EVM build never
// includes the Solana modules. Default (unset or "evm") changes nothing.
if (!["", "evm", "solana"].includes(process.env.NEXT_PUBLIC_CHAIN ?? "")) throw new Error("NEXT_PUBLIC_CHAIN must be evm or solana");
if (process.env.NEXT_PUBLIC_CHAIN === "solana") {
  if (e2eManifest) throw new Error("The EVM e2e manifest cannot be used with NEXT_PUBLIC_CHAIN=solana");
  for (const [name, file] of Object.entries(solanaAliases as Record<string, string>)) e2eAliases[name] = path.join(__dirname, file);
}
// CP12 Solana Playwright build: the local test wallet replaces Privy (e2e/support/solana-local-providers.tsx). Only
// with the verified local dev-stack manifest above, so it can never ship in a public build.
const solanaE2e = process.env.EROS_E2E_SOLANA === "1";
if (solanaE2e) {
  if (process.env.NEXT_PUBLIC_CHAIN !== "solana" || !solanaDevManifest) throw new Error("EROS_E2E_SOLANA needs NEXT_PUBLIC_CHAIN=solana and EROS_E2E_SOLANA_MANIFEST");
  for (const name of ["@/components/providers", "@/components/solana/privy-provider"]) e2eAliases[name] = path.join(__dirname, "e2e/support/solana-local-providers.tsx");
}

const config: NextConfig = {
  ...(process.env.NEXT_PUBLIC_CHAIN === "solana" ? { distDir: solanaE2e ? ".next-solana-e2e" : solanaDevManifest ? ".next-solana-dev" : ".next-solana",
    ...(solanaE2e ? { env: { NEXT_PUBLIC_PRIVY_APP_ID: "" } } : {}) } : {}),
  ...(e2eManifest ? { distDir: ".next-e2e", env: { NEXT_PUBLIC_RPC_URL: e2eRpc!, NEXT_PUBLIC_READ_RPC_URL: "", NEXT_PUBLIC_INDEXER_URL: "", NEXT_PUBLIC_INDEXER_DEPLOYMENT: "", NEXT_PUBLIC_PRIVY_APP_ID: "" } } : {}),
  transpilePackages: ["@eros-oracle/oracle-sdk"],
  // The risk SDK lives outside this app (packages/risk-sdk); allow compiling it in place.
  turbopack: {
    root: repoRoot,
    // Turbopack resolves "./" aliases relative to this app directory; webpack below takes absolute paths.
    resolveAlias: { "@eros/risk-sdk": "../packages/risk-sdk/src/index.ts", ...e2eAliases,
      ...Object.fromEntries(Object.entries(e2eAliases).filter(([name]) => name.startsWith("@/")).map(([name, file]) => [name, `./${path.relative(__dirname, file)}`])) },
  },
  outputFileTracingRoot: repoRoot,
  reactStrictMode: true,
  webpack(config, { webpack }) {
    // A new disposable deployment can reuse the same contract addresses. Avoid
    // carrying a previous fixture's manifest through webpack's filesystem cache.
    if (e2eManifest || solanaDevManifest) config.cache = false;
    config.resolve.alias = { ...config.resolve.alias, ...e2eAliases };
    // Next's tsconfig path plugin resolves @/* before ordinary webpack aliases.
    // Replace these exact requests before resolution so the test build cannot
    // silently connect the production provider or deployment to a local RPC.
    if (process.env.NEXT_PUBLIC_CHAIN === "solana") config.plugins.push(new webpack.NormalModuleReplacementPlugin(
      new RegExp(`^(?:${Object.keys(solanaAliases).map((k) => k.replace(/[.*+?^${}()|[\]\\/]/g, "\\$&")).join("|")})$`),
      (resource: { request: string }) => { resource.request = e2eAliases[resource.request]; },
    ));
    if (e2eManifest) config.plugins.push(new webpack.NormalModuleReplacementPlugin(
      /^@\/(?:config\/(?:deployment|chain)|components\/providers)$/,
      (resource: { request: string }) => { resource.request = e2eAliases[resource.request]; },
    ));
    if (solanaE2e) config.plugins.push(new webpack.NormalModuleReplacementPlugin(
      /^@\/components\/solana\/privy-provider$/,
      (resource: { request: string }) => { resource.request = e2eAliases[resource.request]; },
    ));
    if (solanaDevManifest) config.plugins.push(new webpack.NormalModuleReplacementPlugin(
      /^@\/config\/public-manifest\.solana\.json$/,
      (resource: { request: string }) => { resource.request = e2eAliases["@/config/public-manifest.solana.json"]; },
    ));
    return config;
  },
};

export default config;
