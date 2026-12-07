// Protection rules run by the automation worker with the delegated protect signer (server/solana-delegation.ts).
export const runtime = "nodejs";
export { solanaProtectionGET as GET, solanaProtectionPOST as POST } from "@/server/solana-delegation";
