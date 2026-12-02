import { createSolanaRpcProxy } from "@/server/solana-rpc-proxy";
import { solanaManifest } from "@/config/solana";

export const runtime = "nodejs";
export const dynamic = "force-dynamic";

let handler: ((request: Request) => Promise<Response>) | undefined;
export async function POST(request: Request) {
  const upstreamUrl = process.env.SOLANA_RPC_URL;
  if (!upstreamUrl) return Response.json({ error: "RPC configuration unavailable" }, { status: 503, headers: { "Cache-Control": "no-store" } });
  handler ??= createSolanaRpcProxy({ upstreamUrl, manifest: solanaManifest() });
  return handler(request);
}
