// CP12: same-origin access to the CP11 Solana indexer's read-only GraphQL API (`solana/indexer`, POST /v1/graphql),
// which serves no CORS headers. The upstream URL stays server-side (SOLANA_INDEXER_URL); only POST of a JSON
// {query, variables} body is forwarded, mutations are refused, and upstream details are never echoed.
import { isSameOriginRpcRequest, readRpcBody, RpcBodyError } from "@/lib/rpc-proxy";

const MAX_BODY = 64 * 1024;
const json = (body: unknown, status: number) => Response.json(body, { status, headers: { "Cache-Control": "no-store" } });

export function createSolanaIndexerProxy({ upstreamUrl, fetcher = fetch }: { upstreamUrl: string; fetcher?: typeof fetch }) {
  const upstream = new URL(upstreamUrl);
  if (upstream.protocol !== "https:" && !(upstream.protocol === "http:" && upstream.hostname === "127.0.0.1")) throw new Error("Indexer URL must be https or loopback");
  return async function POST(request: Request): Promise<Response> {
    if (!isSameOriginRpcRequest(request)) return json({ error: "Origin not allowed" }, 403);
    // Bounded in size and time while streaming, as the RPC proxies (EVM audit PA-05, DA-05).
    let body: { query?: unknown; variables?: unknown };
    try { body = (await readRpcBody(request, { maxBytes: MAX_BODY })) as typeof body ?? {}; }
    catch (e) { return e instanceof RpcBodyError && e.status !== 400 ? json({ error: e.message }, e.status) : json({ error: "Invalid request" }, 400); }
    if (typeof body.query !== "string" || /^\s*mutation\b/i.test(body.query) || /\bmutation\s*[({]/i.test(body.query)) return json({ error: "Only queries are served" }, 400);
    try {
      const r = await fetcher(upstream, { method: "POST", headers: { "content-type": "application/json" },
        body: JSON.stringify({ query: body.query, variables: body.variables ?? {} }), signal: AbortSignal.timeout(15000) });
      return new Response(await r.text(), { status: r.ok ? 200 : 502, headers: { "content-type": "application/json", "Cache-Control": "no-store" } });
    } catch { return json({ error: "History service unavailable." }, 502); }
  };
}
