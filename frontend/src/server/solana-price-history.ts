// CP12: the Solana build's `@/server/price-history`. On EVM this route scans contract logs into a stored 24 h span so the
// chart opens populated without an indexer; on Solana the CP11 indexer is the history source, so the same span is read
// from it server-side (SOLANA_INDEXER_URL, https or loopback) with the frontend's own `readHistory` and validation.
import { chain } from "@/config/chain";
import { readHistory, type HistoryEvent } from "@/lib/history";

export type StoredPrices = { engine: string; from: number; through: number; spanSeconds: number; prices: HistoryEvent[] };
const SPAN_SECONDS = Math.max(3600, Math.min(7 * 86400, Math.round(Number(process.env.PRICE_HISTORY_HOURS || 24) * 3600))); // as on EVM
const MIN_REFRESH_MS = 10_000;
const cache = new Map<string, { at: number; value: StoredPrices }>();

function upstream() {
  const url = new URL(process.env.SOLANA_INDEXER_URL || "");
  if (url.protocol !== "https:" && !(url.protocol === "http:" && url.hostname === "127.0.0.1")) throw new Error("Indexer URL must be https or loopback");
  return url;
}
async function query<T>(q: string, variables: Record<string, unknown>, signal?: AbortSignal): Promise<T> {
  const r = await fetch(upstream(), { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ query: q, variables }),
    signal: signal ? AbortSignal.any([signal, AbortSignal.timeout(15000)]) : AbortSignal.timeout(15000) });
  if (!r.ok) throw new Error("History service unavailable.");
  const body = await r.json();
  if (body.errors?.length || !body.data) throw new Error("History query failed.");
  return body.data as T;
}

export async function storedPrices(engine: string): Promise<StoredPrices> {
  const key = engine.toLowerCase(), hit = cache.get(key);
  if (hit && Date.now() - hit.at < MIN_REFRESH_MS) return hit.value;
  const h = await readHistory(chain.id, engine, undefined, undefined, BigInt(Number.MAX_SAFE_INTEGER), undefined, undefined, query);
  const since = Math.floor(Date.now() / 1000) - SPAN_SECONDS;
  const prices = h.prices.filter((e) => Number(e.timestamp) >= since);
  const value = { engine: key, from: prices[0]?.block ?? h.progress, through: h.progress, spanSeconds: SPAN_SECONDS, prices };
  cache.set(key, { at: Date.now(), value });
  return value;
}
