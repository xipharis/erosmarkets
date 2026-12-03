// CP12: the browser's Solana RPC (through the same-origin proxy `/api/solana-rpc` unless overridden). Solana-only
// modules use `rpc`; shared code reads through the EVM-shaped `client` (`lib/solana/public-client.ts`).
//
// Load: both proxies (EVM `/api/rpc`, Solana `/api/solana-rpc`) cap themselves at 6 requests in flight and answer
// 429 "RPC busy; retry shortly" (Retry-After: 1) beyond that. The EVM client stays under it by batching; kit sends
// one request per call, so this transport keeps at most MAX_IN_FLIGHT requests open from one tab (FIFO) and retries
// a 429 up to RETRIES times after Retry-After. Every Solana JSON-RPC call the app makes is safe to repeat: reads are
// idempotent and a re-sent signed transaction is the same transaction (its signature is its id).
import { createDefaultRpcTransport, createSolanaRpcFromTransport, isSolanaError, SOLANA_ERROR__RPC__TRANSPORT_HTTP_ERROR, type RpcTransport } from "@solana/kit";
import { SOLANA_READ_RPC } from "@/config/solana";

const MAX_IN_FLIGHT = 4, RETRIES = 3;
const rpcUrl = SOLANA_READ_RPC.startsWith("/") && typeof window !== "undefined" ? new URL(SOLANA_READ_RPC, window.location.origin).toString() : SOLANA_READ_RPC;

export function limitedTransport(inner: RpcTransport, { maxInFlight = MAX_IN_FLIGHT, retries = RETRIES, sleep = (ms: number) => new Promise<void>((ok) => setTimeout(ok, ms)) } = {}): RpcTransport {
  let open = 0;
  const waiting: (() => void)[] = [];
  const acquire = () => (open < maxInFlight ? (open++, Promise.resolve()) : new Promise<void>((ok) => waiting.push(() => { open++; ok(); })));
  const release = () => { open--; waiting.shift()?.(); };
  return (async (config) => {
    for (let attempt = 0; ; attempt++) {
      await acquire();
      let error: unknown;
      try { return await inner(config); } catch (e) { error = e; } finally { release(); }
      if (attempt >= retries || !isSolanaError(error, SOLANA_ERROR__RPC__TRANSPORT_HTTP_ERROR) || error.context.statusCode !== 429) throw error;
      const after = Number(error.context.headers?.get?.("retry-after"));
      await sleep(Number.isFinite(after) && after > 0 ? Math.min(after, 5) * 1000 : 1000); // the slot is free while waiting
    }
  }) as RpcTransport;
}

export const rpc = createSolanaRpcFromTransport(limitedTransport(createDefaultRpcTransport({ url: rpcUrl })));
