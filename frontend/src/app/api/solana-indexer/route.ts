import { createSolanaIndexerProxy } from "@/server/solana-indexer-proxy";

export const runtime = "nodejs";
export const dynamic = "force-dynamic";

let handler: ((request: Request) => Promise<Response>) | undefined;
export async function POST(request: Request) {
  const upstreamUrl = process.env.SOLANA_INDEXER_URL;
  if (!upstreamUrl) return Response.json({ error: "History service not configured" }, { status: 503, headers: { "Cache-Control": "no-store" } });
  handler ??= createSolanaIndexerProxy({ upstreamUrl });
  return handler(request);
}
