// Resolution history (oracle, engine and vault events over a market's life) is not indexed on Solana yet; the
// resolution story shows the current state from the programs instead.
export const runtime = "nodejs";
export async function GET() {
  return Response.json({ error: "Resolution history is not available on Solana yet." }, { status: 404, headers: { "Cache-Control": "no-store" } });
}
