// CP12: on the Solana build, API routes that only exist for the EVM deployment answer plainly instead of running
// EVM code against Solana configuration. The EVM build passes every request through unchanged (NEXT_PUBLIC_CHAIN is
// fixed at build time), and the matcher limits this to these routes.
// - kuru-trades: the Kuru spot venue (Solana's spot trades are /api/dex-trades, the CP08 route, CP12 task 7).
// (trade / permissions / protection are served on Solana by server/solana-delegation.ts, CP12 task 8.)
// - resolution-events: resolution history from EVM logs (Solana resolution reads are an open CP12 item).
// - rpc: the Monad JSON-RPC proxy (Solana uses /api/solana-rpc).
import { NextResponse } from "next/server";

export function proxy() {
  if (process.env.NEXT_PUBLIC_CHAIN !== "solana") return NextResponse.next();
  return NextResponse.json({ error: "Not available on Solana yet." }, { status: 404, headers: { "Cache-Control": "no-store" } });
}

export const config = {
  matcher: ["/api/kuru-trades/:path*", "/api/resolution-events/:path*", "/api/rpc"],
};
