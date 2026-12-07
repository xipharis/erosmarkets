// The Privy delegated-signing worker (one-click trades and protection rules). A persistent process, run from frontend/
// so it shares that app's SQLite path and .env.local.
import { SolanaAutomation } from "../../frontend/src/server/solana-automation";

let stopped = false;
process.on("SIGTERM", () => { stopped = true; });
process.on("SIGINT", () => { stopped = true; });

async function main() {
  const service = await SolanaAutomation.open();
  try { if (!stopped) await service.run(); } finally { service.close(); }
}
void main();
