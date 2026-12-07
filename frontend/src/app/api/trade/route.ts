// One-click trades signed by the wallet's delegated trade signer (server/solana-delegation.ts).
export const runtime = "nodejs";
export { solanaTradePOST as POST } from "@/server/solana-delegation";
