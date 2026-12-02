import { readFileSync } from "node:fs";
import { pathToFileURL } from "node:url";
import { SolanaAutomation } from "../../frontend/src/server/solana-automation";
export { SolanaAutomation, validateSolanaIntent, solanaRequestState } from "../../frontend/src/server/solana-automation";

/** Private operator CLI; input files contain user/wallet ids, never wallet keys. */
async function main() {
  const [command, config, inputFile] = process.argv.slice(2);
  if (!config || !["run", "once", "trade", "create-rule", "reconcile", "cancel-rule"].includes(command)) {
    throw new Error("Usage: solana.ts run|once|trade|create-rule|reconcile|cancel-rule CONFIG [INPUT_JSON]");
  }
  const service = await SolanaAutomation.open(config);
  const input = inputFile ? JSON.parse(readFileSync(inputFile, "utf8")) : undefined;
  try {
    if (command === "trade") console.log(await service.trade(input.user, input.intent, input.mode));
    else if (command === "create-rule") console.log({ id: await service.addRule(input.user, input.wallet, input.engine, input.rule) });
    else if (command === "reconcile") console.log(await service.reconcile(input.id));
    else if (command === "cancel-rule") console.log({ cancelled: service.store.prepare("UPDATE rules SET status='cancelled',message='Cancelled by owner' WHERE id=? AND user=? AND status='active'").run(input.id, input.user).changes });
    else {
      let stopped = false;
      process.on("SIGINT", () => { stopped = true; }); process.on("SIGTERM", () => { stopped = true; });
      do {
        await service.process();
        if (command === "once") break;
        await new Promise(resolve => setTimeout(resolve, 1500));
      } while (!stopped);
    }
  } finally { service.close(); }
}
if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  main().catch(() => { console.error("Solana automation unavailable: check private configuration, policies, journals and RPC."); process.exitCode = 1; });
}
