import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { expectedSolanaPolicy } from "../src/server/policy";
import { parseSolanaManifest } from "@eros/solana-clients/manifest";

// Writes the Privy policy definitions for review: npm run privy:policies -- MANIFEST PRIVATE_AUTOMATION_CONFIG
const [manifestFile, configFile, ...rest] = process.argv.slice(2);
if (!manifestFile || !configFile || rest.length) throw new Error("Usage: privy-policies.ts MANIFEST PRIVATE_AUTOMATION_CONFIG");
mkdirSync("privy-policies", { recursive: true });
const manifest = parseSolanaManifest(JSON.parse(readFileSync(manifestFile, "utf8")));
const config = JSON.parse(readFileSync(configFile, "utf8"));
for (const mode of ["trade", "protect"] as const) {
  const policy = expectedSolanaPolicy(mode, manifest, config.budgets?.[mode]?.maxPriorityFeeMicroLamports);
  writeFileSync(`privy-policies/eros-solana-${mode}.json`, `${JSON.stringify(policy, null, 2)}\n`);
}
console.log("Wrote reviewable Privy policy definitions in frontend/privy-policies/. No API changes were made.");
