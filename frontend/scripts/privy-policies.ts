import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { expectedPolicy, expectedSolanaPolicy } from "../src/server/policy";
import { parseSolanaManifest } from "@eros/solana-clients/manifest";

mkdirSync("privy-policies", { recursive: true });
const args = process.argv.slice(2);
if (!args.length) {
  for (const mode of ["trade", "protect"] as const) writeFileSync(`privy-policies/eros-${mode}.json`, `${JSON.stringify(expectedPolicy(mode), null, 2)}\n`);
} else if (args[0] === "--solana" && args[1] && args[2] && args.length === 3) {
  const manifest = parseSolanaManifest(JSON.parse(readFileSync(args[1], "utf8")));
  const config = JSON.parse(readFileSync(args[2], "utf8"));
  for (const mode of ["trade", "protect"] as const) {
    const maximum = config.budgets?.[mode]?.maxPriorityFeeMicroLamports;
    const policy = expectedSolanaPolicy(mode, manifest, maximum);
    writeFileSync(`privy-policies/eros-solana-${mode}.json`, `${JSON.stringify(policy, null, 2)}\n`);
  }
} else throw new Error("Usage: privy-policies.ts [--solana MANIFEST PRIVATE_AUTOMATION_CONFIG]");
console.log("Wrote reviewable Privy policy definitions in frontend/privy-policies/. No API changes were made.");
