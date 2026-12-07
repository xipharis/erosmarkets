// CP12 task 6: test funds on Solana, for localnet and devnet only (mainnet is not authorized and has no faucet).
// - "sol": the cluster's own airdrop (`requestAirdrop`) through the server's SOLANA_RPC_URL, 1 SOL per call,
//   at most one call per address per minute.
// - "usdc": on the local stack, the dev stack's loopback control endpoint mints test USDC
//   (SOLANA_DEV_CONTROL_URL).
// - "usdc" on devnet (CP14, owner 2026-12-06): the devnet oracle is the testnet build with CP07's permissionless
//   `faucet` instruction. The server pays (a dedicated devnet faucet key, see `route.ts`) and sends create-ATA plus
//   `faucet` for 1,000 tUSDC into the user's token account: one call per address per minute and at most
//   `maxPerHour` calls in all. Without a configured payer, test USDC stays reported unavailable.
import { AccountRole, address, createNoopSigner, createSolanaRpc, getAddressEncoder, getProgramDerivedAddress, isAddress, lamports, type Address, type Instruction } from "@solana/kit";
import { findConfigPda } from "@eros/solana-clients/oracle";
import { findAssociatedTokenPda, getCreateAssociatedTokenIdempotentInstruction, TOKEN_PROGRAM_ADDRESS } from "@solana-program/token";
import { isSameOriginRpcRequest } from "@/lib/rpc-proxy";

/** Units per devnet faucet call. */
const DEVNET_USDC_UNITS = 1_000n;
/** sha256("global:faucet")[..8]: the oracle's Anchor discriminator for `faucet`. */
const FAUCET_DISCRIMINATOR = Uint8Array.from([0x00, 0x62, 0x3b, 0x1e, 0x90, 0x8e, 0x71, 0x0c]);

export type DevnetUsdc = { oracleProgram: string; mint: string; decimals: number; payer: string;
  send: (instructions: Instruction[]) => Promise<string>; maxPerHour: number };

/** create-ATA (idempotent, payer funds it) and the oracle `faucet` into the owner's associated token account. */
export async function devnetFaucetInstructions(d: Omit<DevnetUsdc, "send" | "maxPerHour">, owner: string): Promise<Instruction[]> {
  const mint = address(d.mint), program = address(d.oracleProgram), user = address(owner);
  const [ata] = await findAssociatedTokenPda({ owner: user, mint, tokenProgram: TOKEN_PROGRAM_ADDRESS });
  const seeds = async (seed: string) => (await getProgramDerivedAddress({ programAddress: program, seeds: [seed] }))[0];
  const data = new Uint8Array(16);
  data.set(FAUCET_DISCRIMINATOR, 0);
  new DataView(data.buffer).setBigUint64(8, DEVNET_USDC_UNITS * 10n ** BigInt(d.decimals), true);
  // The payer signs when the transaction is sent (`send`); here it only fills the account slot.
  const payer = createNoopSigner(address(d.payer));
  return [getCreateAssociatedTokenIdempotentInstruction({ payer, ata, owner: user, mint }), { programAddress: program, data, accounts: [
    { address: (await findConfigPda())[0], role: AccountRole.READONLY },
    { address: mint, role: AccountRole.WRITABLE },
    { address: ata, role: AccountRole.WRITABLE },
    { address: await seeds("faucet"), role: AccountRole.READONLY },
    { address: TOKEN_PROGRAM_ADDRESS, role: AccountRole.READONLY },
  ] }];
}
const json = (body: unknown, status = 200) => Response.json(body, { status, headers: { "Cache-Control": "no-store" } });

export function createSolanaFaucet({ cluster, upstreamUrl, controlUrl, devnetUsdc, now = Date.now }: {
  cluster: string; upstreamUrl?: string; controlUrl?: string; devnetUsdc?: DevnetUsdc; now?: () => number;
}) {
  const recent = new Map<string, number>(), hourly: number[] = [];
  return async function POST(request: Request): Promise<Response> {
    if (!isSameOriginRpcRequest(request)) return json({ error: "Origin not allowed" }, 403);
    if (cluster !== "localnet" && cluster !== "devnet") return json({ error: "Test funds are not available on this network." }, 403);
    let body: { address?: unknown; kind?: unknown };
    try { body = await request.json(); } catch { return json({ error: "Invalid request" }, 400); }
    if (typeof body.address !== "string" || !isAddress(body.address)) return json({ error: "Enter a Solana address." }, 400);
    const key = `${body.kind}:${body.address}`;
    const last = recent.get(key);
    if (last !== undefined && last > now() - 60_000) return json({ error: "Wait a minute before requesting again." }, 429);
    if (body.kind === "sol") {
      if (!upstreamUrl) return json({ error: "RPC configuration unavailable" }, 503);
      try {
        const signature = await createSolanaRpc(upstreamUrl).requestAirdrop(address(body.address), lamports(1_000_000_000n), { commitment: "confirmed" }).send();
        recent.set(key, now());
        return json({ signature });
      } catch { return json({ error: "The network's airdrop refused this request. Try again later." }, 502); }
    }
    if (body.kind === "usdc" && cluster === "devnet") {
      if (!devnetUsdc) return json({ error: "Test USDC is not available on this deployment yet." }, 503);
      while (hourly.length && hourly[0]! <= now() - 3_600_000) hourly.shift();
      if (hourly.length >= devnetUsdc.maxPerHour) return json({ error: "The test faucet is busy. Try again later." }, 429);
      try {
        const signature = await devnetUsdc.send(await devnetFaucetInstructions(devnetUsdc, body.address));
        recent.set(key, now()); hourly.push(now());
        return json({ signature, atoms: String(DEVNET_USDC_UNITS * 10n ** BigInt(devnetUsdc.decimals)) });
      } catch (e) {
        // Server log only (URLs removed); the browser gets a generic message.
        const logs = ((e as { context?: { logs?: string[] } })?.context?.logs ?? []).slice(-6).join(" | ");
        console.error("solana-faucet: devnet send failed:", String(e instanceof Error ? e.message : e).replace(/https?:\/\/\S+/g, "<url>").slice(0, 500), logs);
        return json({ error: "The test faucet could not send. Try again in a minute." }, 502);
      }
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
