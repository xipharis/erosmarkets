import { createSolanaFaucet } from "@/server/solana-faucet";
import { solanaManifest } from "@/config/solana";

export const runtime = "nodejs";
export const dynamic = "force-dynamic";

let handler: ((request: Request) => Promise<Response>) | undefined;
export async function POST(request: Request) {
  handler ??= createSolanaFaucet({ cluster: solanaManifest().cluster, upstreamUrl: process.env.SOLANA_RPC_URL,
    controlUrl: process.env.SOLANA_DEV_CONTROL_URL });
  return handler(request);
}
