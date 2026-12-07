import path from "node:path";
import type { NextConfig } from "next";
import { readFileSync, realpathSync } from "node:fs";

const repoRoot = path.resolve(__dirname, "..");
// Test-only replacements are selected server-side and use a separate build directory. Public builds keep the
// committed, verified devnet manifest and the Privy provider unchanged.
const testAliases: Record<string, string> = {};

// The local Solana stack (scripts/solana-dev-stack.sh): its verified localnet manifest replaces the committed one for
// this build only. Repository tmp/ only, localnet, verified, public fields only.
const localManifest = process.env.EROS_E2E_SOLANA_MANIFEST;
if (localManifest) {
  const filename = realpathSync(localManifest);
  if (!filename.startsWith(realpathSync(path.join(repoRoot, "tmp")) + path.sep)) throw new Error("Local Solana manifests must be in this repository's ignored tmp directory");
  const manifest = JSON.parse(readFileSync(filename, "utf8"));
  if (manifest.chain !== "solana" || manifest.cluster !== "localnet" || !manifest.verifiedAt) throw new Error("A verified localnet Solana manifest is required");
  testAliases["@/config/public-manifest.solana.json"] = filename;
}
// Playwright build: the local test wallet replaces Privy (e2e/support/solana-local-providers.tsx). Only with the
// verified local manifest above, so it can never ship in a public build.
const e2e = process.env.EROS_E2E_SOLANA === "1";
if (e2e) {
  if (!localManifest) throw new Error("EROS_E2E_SOLANA needs EROS_E2E_SOLANA_MANIFEST");
  for (const name of ["@/components/providers", "@/components/solana/privy-provider"]) testAliases[name] = path.join(__dirname, "e2e/support/solana-local-providers.tsx");
}

const config: NextConfig = {
  ...(e2e ? { distDir: ".next-solana-e2e", env: { NEXT_PUBLIC_PRIVY_APP_ID: "" } } : localManifest ? { distDir: ".next-solana-dev" } : {}),
  transpilePackages: ["@eros-oracle/oracle-sdk"],
  // The risk SDK lives outside this app (packages/risk-sdk); allow compiling it in place.
  turbopack: {
    root: repoRoot,
    // Turbopack resolves "./" aliases relative to this app directory; webpack below takes absolute paths.
    resolveAlias: { "@eros/risk-sdk": "../packages/risk-sdk/src/index.ts", ...testAliases,
      ...Object.fromEntries(Object.entries(testAliases).filter(([name]) => name.startsWith("@/")).map(([name, file]) => [name, `./${path.relative(__dirname, file)}`])) },
  },
  outputFileTracingRoot: repoRoot,
  reactStrictMode: true,
  webpack(config, { webpack }) {
    // A new local deployment can reuse the same program addresses: never carry a previous manifest through the cache.
    if (localManifest) config.cache = false;
    config.resolve.alias = { ...config.resolve.alias, ...testAliases };
    // Next's tsconfig path plugin resolves @/* before ordinary webpack aliases, so replace these exact requests first.
    if (Object.keys(testAliases).length) config.plugins.push(new webpack.NormalModuleReplacementPlugin(
      new RegExp(`^(?:${Object.keys(testAliases).map((k) => k.replace(/[.*+?^${}()|[\]\\/]/g, "\\$&")).join("|")})$`),
      (resource: { request: string }) => { resource.request = testAliases[resource.request]; },
    ));
    return config;
  },
};

export default config;
