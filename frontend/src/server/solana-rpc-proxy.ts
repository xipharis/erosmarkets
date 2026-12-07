// CP12 task 3: the Solana JSON-RPC boundary (the counterpart of `/api/rpc`, which is unchanged). The provider URL
// (SOLANA_RPC_URL, may carry an API key) stays server-side. Only the methods the app uses are served; a signed
// transaction is relayed only if every instruction targets the deployment's programs; the upstream must be on the
// deployment's cluster; upstream errors are reduced to a code plus program error/logs.
import { getBase64Encoder } from "@solana/kit";
import { isSameOriginRpcRequest, readRpcBody, RpcBodyError } from "../lib/rpc-proxy";
import { allowedSolanaPrograms, assertAllowedPrograms } from "../lib/solana/wallet-safety";

type Manifest = { cluster: string; genesisHash: string; programs: Record<string, { address: string }> };
type RpcRequest = { jsonrpc: "2.0"; id: number | string; method: string; params: unknown[] };

const READS = new Set([
  "getAccountInfo", "getMultipleAccounts", "getBalance", "getTokenAccountBalance", "getTokenSupply", "getSlot", "getBlockHeight", "getBlockTime",
  "getLatestBlockhash", "isBlockhashValid", "getSignatureStatuses", "getTransaction", "getGenesisHash", "getEpochInfo",
  "getRecentPrioritizationFees", "getFeeForMessage", "getMinimumBalanceForRentExemption", "simulateTransaction",
]);
const MAX_BATCH = 32, MAX_IN_FLIGHT = 6, UPSTREAM_TIMEOUT_MS = 15_000;
const headers = { "Cache-Control": "no-store" };
const fail = (error: string, status: number) => Response.json({ error }, { status, headers });

export function parseSolanaRpcRequests(body: unknown, allowed: ReadonlySet<string>): RpcRequest[] {
  const batch = Array.isArray(body) ? body : [body];
  if (!batch.length || batch.length > MAX_BATCH) throw new Error("Invalid RPC batch");
  return batch.map((value) => {
    const r = (value ?? {}) as Record<string, unknown>;
    if (r.jsonrpc !== "2.0" || (typeof r.id !== "string" && !(typeof r.id === "number" && Number.isSafeInteger(r.id)))
      || typeof r.method !== "string" || (r.params !== undefined && !Array.isArray(r.params))) throw new Error("Invalid RPC request");
    const params = (r.params ?? []) as unknown[];
    if (r.method === "sendTransaction") {
      const [wire, config] = params as [unknown, { encoding?: unknown } | undefined];
      if (typeof wire !== "string" || config?.encoding !== "base64") throw new Error("Send a base64-encoded signed transaction");
      assertAllowedPrograms(new Uint8Array(getBase64Encoder().encode(wire)), allowed);
    } else if (r.method === "getBlock") {
      // Header only (blockhash, parent, time): the frontend's deployment check and canonical reads. Full blocks with
      // transactions or rewards are heavy and refused.
      const [slot, config] = params as [unknown, { transactionDetails?: unknown; rewards?: unknown } | undefined];
      if (typeof slot !== "number" && typeof slot !== "bigint" || config?.transactionDetails !== "none" || config?.rewards !== false)
        throw new Error("Only block headers can be read");
    } else if (!READS.has(r.method)) throw new Error("Unsupported RPC request");
    return { jsonrpc: "2.0", id: r.id as number | string, method: r.method, params };
  });
}

/** Keeps the error code and, for program failures, the on-chain error and logs; drops messages and URLs. */
function cleanError(error: unknown) {
  const e = (error ?? {}) as { code?: unknown; data?: { err?: unknown; logs?: unknown } };
  const data = e.data && typeof e.data === "object" ? e.data : undefined;
  return {
    code: typeof e.code === "number" ? e.code : -32603,
    message: "Upstream RPC request failed",
    ...(data && "err" in data ? { data: { err: data.err, logs: Array.isArray(data.logs) ? data.logs.filter((l) => typeof l === "string") : [] } } : {}),
  };
}

/** Methods that read transaction history. CP14: some providers (OrbitFlare on devnet) serve no history; with
 * `historyUrl` (SOLANA_HISTORY_RPC_URL) these calls go there and every other call to `upstreamUrl`. */
const HISTORY = new Set(["getBlock", "getTransaction"]);

export function createSolanaRpcProxy({ upstreamUrl, historyUrl, manifest }: { upstreamUrl: string; historyUrl?: string; manifest: Manifest }) {
  const allowed = allowedSolanaPrograms(manifest);
  let inFlight = 0;
  let cluster: Promise<boolean> | undefined;
  const post = async (url: string, body: unknown) => {
    const r = await fetch(url, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify(body),
      signal: AbortSignal.timeout(UPSTREAM_TIMEOUT_MS) });
    if (!r.ok) throw new Error("upstream status");
    return r.json() as Promise<unknown>;
  };
  // A batch is split by method: history calls to the history RPC, the rest to the main RPC; replies are joined by id.
  const upstream = async (requests: RpcRequest[]) => {
    const history = historyUrl ? requests.filter((r) => HISTORY.has(r.method)) : [];
    const rest = requests.filter((r) => !history.includes(r));
    const parts = await Promise.all([rest.length ? post(upstreamUrl, rest) : [], history.length ? post(historyUrl!, history) : []]);
    return parts.flatMap((p) => (Array.isArray(p) ? p : []));
  };
  const genesis = (url: string) => post(url, { jsonrpc: "2.0", id: 0, method: "getGenesisHash", params: [] })
    .then((r) => (r as { result?: unknown }).result === manifest.genesisHash);
  const onCluster = () => (cluster ??= Promise.all([upstreamUrl, ...(historyUrl ? [historyUrl] : [])].map(genesis))
    .then((all) => all.every(Boolean))
    .catch(() => { cluster = undefined; throw new Error("upstream unavailable"); }));

  return async function POST(request: Request): Promise<Response> {
    if (!isSameOriginRpcRequest(request)) return fail("Origin not allowed", 403);
    if (inFlight >= MAX_IN_FLIGHT) return new Response(JSON.stringify({ error: "RPC busy; retry shortly" }), { status: 429, headers: { ...headers, "Retry-After": "1" } });
    inFlight++;
    try {
      let body: unknown, requests: RpcRequest[];
      try { body = await readRpcBody(request); requests = parseSolanaRpcRequests(body, allowed); }
      catch (error) {
        if (error instanceof RpcBodyError) return fail(error.message, error.status);
        return fail(error instanceof Error && /unexpected program|base64|Unsupported transaction/i.test(error.message) ? error.message : "Invalid or unsupported read request", 400);
      }
      try { if (!(await onCluster())) return fail("RPC is on another cluster than this deployment", 503); }
      catch { return fail("RPC temporarily unavailable", 502); }
      let rows: unknown;
      try { rows = await upstream(requests); } catch { return fail("RPC temporarily unavailable", 502); }
      const list = Array.isArray(rows) ? rows : [];
      if (list.length !== requests.length) return fail("RPC temporarily unavailable", 502);
      const cleaned = requests.map((q) => {
        const r = list.find((x) => (x as { id?: unknown })?.id === q.id) as { result?: unknown; error?: unknown } | undefined;
        if (!r) return { jsonrpc: "2.0", id: q.id, error: cleanError(undefined) };
        return r.error !== undefined ? { jsonrpc: "2.0", id: q.id, error: cleanError(r.error) } : { jsonrpc: "2.0", id: q.id, result: r.result };
      });
      return Response.json(Array.isArray(body) ? cleaned : cleaned[0], { headers });
    } finally { inFlight--; }
  };
}
