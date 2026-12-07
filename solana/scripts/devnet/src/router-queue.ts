// CP14 devnet RPC router policy (used by rpc-router.ts; tested in test/router.test.ts).
// History calls go to the public devnet RPC, which rate-limits bursts, so they share a small gate. Three rules keep
// the app's short calls inside its 15 s proxy timeout while the indexer backfills history on the same router:
//   1. interactive calls (block headers, signature statuses) are served before bulk history (transactions, signature
//      pages);
//   2. a request holds a slot only while its HTTP call is open, never while it backs off after a 429 or network error;
//   3. finalized block headers are cached: a finalized block never changes. Confirmed reads are never cached, because
//      the app reads them twice to detect a fork.

export type Call = { jsonrpc?: string; id?: unknown; method?: string; params?: unknown[] };
export type Priority = 'interactive' | 'bulk';

const INTERACTIVE = new Set(['getBlock', 'getBlocks', 'getBlocksWithLimit', 'getFirstAvailableBlock', 'getSignatureStatuses']);

/** A batch is interactive only when every call in it is. */
export const priorityOf = (calls: Call[]): Priority =>
  calls.every((c) => INTERACTIVE.has(c.method ?? '')) ? 'interactive' : 'bulk';

/** At most `limit` requests in flight; waiting interactive requests go before waiting bulk ones (FIFO within each). */
export class HistoryGate {
  inFlight = 0;
  /** After a 429, bulk calls wait until this time (ms) so interactive calls get the public RPC's budget. */
  bulkCoolUntil = 0;
  private readonly waiting: Record<Priority, (() => void)[]> = { interactive: [], bulk: [] };
  constructor(readonly limit: number) {}

  /** Resolves once a slot is held; call the returned function exactly once to give it back. */
  async acquire(priority: Priority): Promise<() => void> {
    if (this.inFlight < this.limit && !this.waiting.interactive.length && !this.waiting.bulk.length) this.inFlight++;
    else await new Promise<void>((resolve) => this.waiting[priority].push(resolve)); // the slot is handed over in release()
    let released = false;
    return () => {
      if (released) return;
      released = true;
      const next = this.waiting.interactive.shift() ?? this.waiting.bulk.shift();
      if (next) next(); // the slot passes straight to the next waiter; inFlight is unchanged
      else this.inFlight--;
    };
  }
}

export type Upstream = (url: string, body: string) => Promise<{ status: number; text: string }>;

/** Forward one request. With a gate (history) the slot is held only for the HTTP call itself; retries wait without it. */
export async function forward(deps: { fetch: Upstream; sleep: (ms: number) => Promise<void>; gate: HistoryGate | undefined; now?: () => number },
  url: string, body: string, priority: Priority): Promise<{ status: number; text: string }> {
  for (let attempt = 0; ; attempt++) {
    if (deps.gate && priority === 'bulk' && attempt === 0) {
      const now = deps.now ?? Date.now;
      const wait = deps.gate.bulkCoolUntil - now();
      if (wait > 0) await deps.sleep(wait);
    }
    const release = deps.gate ? await deps.gate.acquire(priority) : () => {};
    let res: { status: number; text: string };
    try {
      res = await deps.fetch(url, body);
    } catch (e) {
      release();
      if (attempt < 4) { await deps.sleep(500 * 2 ** attempt); continue; }
      throw e;
    }
    release();
    if (res.status === 429 && deps.gate) deps.gate.bulkCoolUntil = Math.max(deps.gate.bulkCoolUntil, (deps.now ?? Date.now)() + 10_000);
    if (res.status === 429 && attempt < 8) {
      // One wait per retry: the backoff, or for bulk the rest of the cool-down if that is longer.
      const backoff = Math.min(500 * 2 ** attempt, 15_000), cool = deps.gate ? deps.gate.bulkCoolUntil - (deps.now ?? Date.now)() : 0;
      await deps.sleep(priority === 'bulk' && cool > backoff ? cool : backoff); continue;
    }
    // The finalized slot comes from the private RPC; the public RPC can be a moment behind it ("Block not available",
    // -32004; "slot skipped or missing", -32007, is final and passed through).
    if (deps.gate && res.status === 200 && /"code":\s*-32004/.test(res.text) && attempt < 6) { await deps.sleep(1_000); continue; }
    return res;
  }
}

/** Finalized `getBlock` answers, keyed by the call's params (slot and options), bounded, oldest evicted first. */
export class BlockCache {
  private readonly entries = new Map<string, unknown>();
  /** `finalizedSlot`: the latest finalized slot known (a confirmed block at or below it can no longer change). */
  constructor(readonly max: number, private readonly finalizedSlot: () => number | undefined = () => undefined) {}

  private key(call: Call): string | undefined {
    if (call.method !== 'getBlock') return undefined;
    const [slot, raw] = call.params ?? [];
    const options = (raw ?? {}) as { commitment?: string };
    const final = this.finalizedSlot();
    const settled = options.commitment === 'finalized'
      || (options.commitment === 'confirmed' && typeof slot === 'number' && final !== undefined && slot <= final);
    // One key per block and detail level: a confirmed read of a finalized slot is the finalized block.
    return settled ? JSON.stringify([slot, { ...options, commitment: 'finalized' }]) : undefined;
  }

  get(call: Call): string | undefined {
    const key = this.key(call);
    if (key === undefined || !this.entries.has(key)) return undefined;
    return JSON.stringify({ jsonrpc: '2.0', id: call.id, result: this.entries.get(key) });
  }

  put(call: Call, upstreamText: string): void {
    const key = this.key(call);
    if (key === undefined) return;
    let parsed: { result?: unknown; error?: unknown };
    try { parsed = JSON.parse(upstreamText); } catch { return; }
    if (parsed.error !== undefined || parsed.result === undefined || parsed.result === null) return;
    this.entries.set(key, parsed.result);
    if (this.entries.size > this.max) this.entries.delete(this.entries.keys().next().value!);
  }
}

type AccountValue = { data: [string, string]; executable: boolean; lamports: number; owner: string; space?: number };
type AccountReply = { result?: { context: unknown; value: AccountValue | null }; error?: unknown };
const HEADER_BYTES = 45; // UpgradeableLoaderState::ProgramData: tag (4), deploy slot (8), Option<authority> (1 + 32)

/**
 * Program data (the deployed executables) for the manifest's programs. The private RPC streams large accounts at a few
 * KB/s, so a full 2.3 MB read never finished inside the router's or the app's timeouts. Each account is read once in
 * full (`fetchFull`, the public RPC, long timeout) and then answered from memory after a 45-byte probe at the caller's
 * commitment and minimum slot shows the same owner, length, lamports and header. Only the upgradeable loader changes
 * program data, and each of its changes (upgrade: deploy slot; extend: length and lamports; set or remove authority:
 * header; close: account gone) shows in the probe; any difference means a fresh full read. A cached answer carries the
 * probe's context slot, the slot at which the account was shown to be unchanged.
 */
export class ProgramDataCache {
  private readonly cached = new Map<string, AccountValue>();
  constructor(readonly addresses: readonly string[], private readonly probe: (body: string) => Promise<string>,
    private readonly fetchFull: (body: string) => Promise<string>) {}

  private async load(address: string, options: Record<string, unknown>): Promise<AccountReply | undefined> {
    try {
      const reply = JSON.parse(await this.fetchFull(JSON.stringify({ jsonrpc: '2.0', id: 1, method: 'getAccountInfo', params: [address, options] }))) as AccountReply;
      if (reply.result?.value) this.cached.set(address, reply.result.value); else this.cached.delete(address);
      return reply;
    } catch { return undefined; }
  }

  /** Full reads of every address; a failure leaves that address uncached (its requests take the normal path). */
  async warm(): Promise<void> {
    await Promise.all(this.addresses.map((a) => this.load(a, { encoding: 'base64', commitment: 'finalized' })));
  }

  /** The reply for a full base64 read of a program-data account, or undefined to forward the call as usual. */
  async serve(call: Call): Promise<string | undefined> {
    const [address, raw] = call.params ?? [];
    const options = (raw ?? {}) as Record<string, unknown>;
    if (call.method !== 'getAccountInfo' || typeof address !== 'string' || !this.addresses.includes(address)
      || options.encoding !== 'base64' || options.dataSlice !== undefined) return undefined;
    const cached = this.cached.get(address);
    if (!cached) return undefined;
    let probe: AccountReply;
    try {
      probe = JSON.parse(await this.probe(JSON.stringify({ jsonrpc: '2.0', id: 1, method: 'getAccountInfo',
        params: [address, { ...options, dataSlice: { offset: 0, length: HEADER_BYTES } }] }))) as AccountReply;
    } catch { return undefined; }
    const live = probe.result?.value;
    if (probe.error !== undefined || !probe.result || !live) return undefined;
    const bytes = Buffer.from(cached.data[0], 'base64');
    const same = live.owner === cached.owner && live.lamports === cached.lamports && live.executable === cached.executable
      && live.space === bytes.length && Buffer.from(live.data[0], 'base64').equals(bytes.subarray(0, HEADER_BYTES));
    if (same) return JSON.stringify({ jsonrpc: '2.0', id: call.id, result: { context: probe.result.context, value: cached } });
    const fresh = await this.load(address, options);
    return fresh?.result ? JSON.stringify({ jsonrpc: '2.0', id: call.id, result: fresh.result }) : undefined;
  }
}

/**
 * Answers a request (one call or a JSON-RPC batch) from `local` where it can and forwards only the remaining calls,
 * in the same shape (batch or single). The app's RPC proxy always sends batches, so caches must work per call.
 * Replies come back in request order; an upstream failure for the forwarded part is passed through unchanged.
 */
export async function answer(request: Call | Call[], local: (call: Call) => Promise<string | undefined>,
  upstream: (body: string) => Promise<{ status: number; text: string }>): Promise<{ status: number; text: string }> {
  const batch = Array.isArray(request), calls = batch ? request : [request];
  const hits = await Promise.all(calls.map((c) => local(c)));
  const rest = calls.filter((_, i) => hits[i] === undefined);
  if (!rest.length) return { status: 200, text: batch ? `[${hits.join(',')}]` : hits[0]! };
  if (!batch) return upstream(JSON.stringify(request));
  if (rest.length === calls.length) return upstream(JSON.stringify(request));
  const r = await upstream(JSON.stringify(rest));
  if (r.status !== 200) return r;
  let replies: { id?: unknown }[];
  try { replies = JSON.parse(r.text); } catch { return r; }
  if (!Array.isArray(replies)) return r;
  const merged = calls.map((c, i) => hits[i] !== undefined ? JSON.parse(hits[i]!) : replies.find((x) => x?.id === c.id)
    ?? { jsonrpc: '2.0', id: c.id, error: { code: -32603, message: 'rpc-router: no reply for this call' } });
  return { status: 200, text: JSON.stringify(merged) };
}
