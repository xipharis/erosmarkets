import { processProtectionBlock } from "../../frontend/src/server/automation";
// A persistent process, run from frontend/ so it shares that app's SQLite path and .env.local.
let stopped = false;
process.on("SIGTERM", () => { stopped = true; });
process.on("SIGINT", () => { stopped = true; });
async function main() {
  if (process.env.EROS_AUTOMATION_CHAIN === "solana") {
    const { SolanaAutomation } = await import("../../frontend/src/server/solana-automation");
    const service = await SolanaAutomation.open();
    try {
      while (!stopped) {
        try { await service.process(); }
        catch { console.error("Solana protection unavailable: check private credentials, policies, journals and RPC."); }
        await new Promise((resolve) => setTimeout(resolve, 1500));
      }
    } finally { service.close(); }
    return;
  }
  if (process.env.EROS_AUTOMATION_CHAIN && process.env.EROS_AUTOMATION_CHAIN !== "evm") throw new Error("Unknown automation chain.");
  while (!stopped) {
    try { await processProtectionBlock(); }
    catch { console.error("Protection worker unavailable: check local credentials, policies, database and RPC."); }
    await new Promise((resolve) => setTimeout(resolve, 1500));
  }
}
void main();
