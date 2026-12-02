// CP12 task 6: test funds on Solana, for localnet and devnet only (mainnet is not authorized and has no faucet).
// - "sol": the cluster's own airdrop (`requestAirdrop`) through the server's SOLANA_RPC_URL, 1 SOL per call,
//   at most one call per address per minute.
// - "usdc": on the local stack, the dev stack's loopback control endpoint mints test USDC
//   (SOLANA_DEV_CONTROL_URL). The CP07 `faucet` instruction exists only in the oracle's testnet build, which this
//   deployment does not run, so on devnet test USDC is reported unavailable rather than faked.
import { address, createSolanaRpc, isAddress, lamports } from "@solana/kit";
import { isSameOriginRpcRequest } from "@/lib/rpc-proxy";

const recent = new Map<string, number>();
const json = (body: unknown, status = 200) => Response.json(body, { status, headers: { "Cache-Control": "no-store" } });

export function createSolanaFaucet({ cluster, upstreamUrl, controlUrl, now = Date.now }: {
  cluster: string; upstreamUrl?: string; controlUrl?: string; now?: () => number;
}) {
  return async function POST(request: Request): Promise<Response> {
    if (!isSameOriginRpcRequest(request)) return json({ error: "Origin not allowed" }, 403);
    if (cluster !== "localnet" && cluster !== "devnet") return json({ error: "Test funds are not available on this network." }, 403);
    let body: { address?: unknown; kind?: unknown };
    try { body = await request.json(); } catch { return json({ error: "Invalid request" }, 400); }
    if (typeof body.address !== "string" || !isAddress(body.address)) return json({ error: "Enter a Solana address." }, 400);
    const key = `${body.kind}:${body.address}`;
    if ((recent.get(key) ?? 0) > now() - 60_000) return json({ error: "Wait a minute before requesting again." }, 429);
    if (body.kind === "sol") {
      if (!upstreamUrl) return json({ error: "RPC configuration unavailable" }, 503);
      try {
        const signature = await createSolanaRpc(upstreamUrl).requestAirdrop(address(body.address), lamports(1_000_000_000n), { commitment: "confirmed" }).send();
        recent.set(key, now());
        return json({ signature });
      } catch { return json({ error: "The network's airdrop refused this request. Try again later." }, 502); }
    }
    if (body.kind === "usdc") {
      if (cluster !== "localnet" || !controlUrl) return json({ error: "Test USDC is not available on this deployment yet." }, 503);
      const url = new URL(controlUrl);
      if (url.protocol !== "http:" || url.hostname !== "127.0.0.1") return json({ error: "Faucet configuration unavailable" }, 503);
      const r = await fetch(new URL("/fund", url), { method: "POST", body: JSON.stringify({ address: body.address }) }).catch(() => undefined);
      if (!r?.ok) return json({ error: "The local faucet did not respond. Is the dev stack running?" }, 502);
      recent.set(key, now());
      return json({ ok: true });
    }
    return json({ error: "Unknown request" }, 400);
  };
}
