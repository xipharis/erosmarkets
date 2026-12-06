// CP14: a local JSON-RPC router for running services on this machine against devnet.
//   node --import tsx rpc-router.ts [--port 18999]
// The private RPC (SOLANA_NATIVE_RPC in the root .env) serves current state but no transaction history; the public
// devnet RPC serves history but answers bursts with HTTP 429. The router sends history methods to the public RPC
// (queued, at most HISTORY_CONCURRENCY in flight, retrying 429 with backoff) and everything else to the private RPC.
// Queue, retry and cache policy: src/router-queue.ts (interactive calls first, no slot held while backing off,
// finalized block headers cached).
// Both upstreams must report the devnet genesis hash at start. It listens on 127.0.0.1 only and never logs the
// private URL (it may carry an API key).
import { createServer } from 'node:http';
import { parseArgs } from 'node:util';
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { address, getAddressEncoder, getProgramDerivedAddress } from '@solana/kit';
import { REPO, loadDotEnv } from './src/env.ts';
import { BlockCache, HistoryGate, ProgramDataCache, answer, forward, priorityOf, type Call, type Priority } from './src/router-queue.ts';

const DEVNET_GENESIS = 'EtWTRABZaYq6iMfeYKouRu166VU2xqa1wcaWoxPkrZBG';
const PUBLIC = 'https://api.devnet.solana.com';
const HISTORY = new Set(['getTransaction', 'getSignaturesForAddress', 'getBlock', 'getBlocks', 'getBlocksWithLimit',
  'getFirstAvailableBlock', 'getConfirmedTransaction', 'getConfirmedSignaturesForAddress2', 'getConfirmedBlock']);
// History calls in flight upstream. 4 at ~0.35 s each is about a free-tier key's rate; a paid plan can raise it.
const HISTORY_CONCURRENCY = (() => {
  const n = Number(process.env.ROUTER_HISTORY_CONCURRENCY ?? 4);
  if (!Number.isSafeInteger(n) || n < 1 || n > 32) throw new Error('ROUTER_HISTORY_CONCURRENCY must be 1..32');
  return n;
})();

const { values } = parseArgs({ options: { port: { type: 'string', default: '18999' },
  manifest: { type: 'string', default: join(REPO, 'tmp/devnet/devnet/public-manifest.solana.json') } } });
const priv = process.env.SOLANA_NATIVE_RPC ?? loadDotEnv().SOLANA_NATIVE_RPC;
// History-capable devnet RPC (SOLANA_HISTORY_RPC in the root .env, e.g. Helius; never logged). The private RPC serves no
// history on devnet. Without it, history goes to the public devnet RPC, which rate-limits our IP (HTTP 429).
const historyRpc = process.env.SOLANA_HISTORY_RPC ?? loadDotEnv().SOLANA_HISTORY_RPC;
if (!priv) throw new Error('SOLANA_NATIVE_RPC is not set (root .env)');

/** getSignatureStatuses with searchTransactionHistory needs history too. */
const needsHistory = (c: Call) => HISTORY.has(c.method ?? '') ||
  (c.method === 'getSignatureStatuses' && (c.params?.[1] as { searchTransactionHistory?: boolean } | undefined)?.searchTransactionHistory === true);

// The latest finalized slot, from the private RPC every 2 s: confirmed blocks at or below it are cached as final.
let finalizedSlot: number | undefined;
const gate = new HistoryGate(HISTORY_CONCURRENCY), blocks = new BlockCache(4_096, () => finalizedSlot);
const sleep = (ms: number) => new Promise<void>((r) => setTimeout(r, ms));
// A hung upstream connection must not hold a history slot forever: 20 s per attempt.
const upstream = async (url: string, body: string) => {
  const res = await fetch(url, { method: 'POST', headers: { 'content-type': 'application/json' }, body, signal: AbortSignal.timeout(20_000) });
  return { status: res.status, text: await res.text() };
};
const send = (url: string, body: string, history: boolean, priority: Priority) =>
  forward({ fetch: upstream, sleep, gate: history ? gate : undefined }, url, body, priority);

// Program data of the manifest's programs (see ProgramDataCache): probe on the private RPC, full reads from the public
// RPC with a long timeout (a 2.3 MB read takes ~17 s there and never finishes on the private RPC).
const LOADER = address('BPFLoaderUpgradeab1e11111111111111111111111');
const programs = Object.values((JSON.parse(readFileSync(values.manifest!, 'utf8')) as { programs: Record<string, { address: string }> }).programs);
const programData = new ProgramDataCache(
  await Promise.all(programs.map(async (p) => (await getProgramDerivedAddress({ programAddress: LOADER, seeds: [getAddressEncoder().encode(address(p.address))] }))[0] as string)),
  async (body) => { const r = await send(priv, body, false, 'interactive'); if (r.status !== 200) throw new Error(`HTTP ${r.status}`); return r.text; },
  async (body) => {
    const r = await forward({ fetch: async (url, b) => { const res = await fetch(url, { method: 'POST', headers: { 'content-type': 'application/json' }, body: b, signal: AbortSignal.timeout(90_000) }); return { status: res.status, text: await res.text() }; },
      sleep, gate: undefined }, PUBLIC, body, 'interactive');
    if (r.status !== 200) throw new Error(`HTTP ${r.status}`);
    return r.text;
  });

async function genesis(url: string) {
  const r = await send(url, JSON.stringify({ jsonrpc: '2.0', id: 1, method: 'getGenesisHash' }), url === PUBLIC, 'interactive');
  return (JSON.parse(r.text) as { result?: string }).result;
}
for (const [name, url] of [['private', priv], ['public', PUBLIC], ...(historyRpc ? [['history', historyRpc]] : [])] as const)
  if (await genesis(url!) !== DEVNET_GENESIS) throw new Error(`${name} RPC is not devnet; refusing`);

let counts = { private: 0, public: 0, history: 0, cached: 0 };
/** One line per failed request: which upstream, which methods, what failed and after how long. Never the URL. */
const failure = (upstream: string, methods: string, what: string, started: number) =>
  console.log(JSON.stringify({ at: new Date().toISOString(), failed: upstream, methods, what, ms: Date.now() - started }));
createServer((req, res) => {
  if (req.method !== 'POST') { res.writeHead(405).end(); return; }
  const chunks: Buffer[] = [];
  req.on('data', (c: Buffer) => chunks.push(c));
  req.on('end', async () => {
    const body = Buffer.concat(chunks).toString();
    try {
      const parsed = JSON.parse(body) as Call | Call[];
      // Per call, also inside batches (the app's proxy always sends batches): cached block headers and program data.
      const local = async (c: Call) => { const hit = blocks.get(c) ?? await programData.serve(c); if (hit !== undefined) counts.cached++; return hit; };
      const r = await answer(parsed, local, async (rest) => {
        const calls = JSON.parse(rest) as Call | Call[], list = Array.isArray(calls) ? calls : [calls];
        const history = list.some(needsHistory), upstreamName = history ? (historyRpc ? 'history' : 'public') : 'private';
        counts[upstreamName]++;
        const started = Date.now(), methods = [...new Set(list.map((c) => c.method ?? '?'))].join(',');
        let out: { status: number; text: string };
        try {
          // History: the history RPC first; on a network error or non-200 answer, the public devnet RPC.
          if (history && historyRpc) {
            try { out = await send(historyRpc, rest, false, priorityOf(list)); if (out.status !== 200) throw new Error(`HTTP ${out.status}`); }
            catch (e) { failure('history', methods, e instanceof Error ? e.message.replace(/https?:\/\/\S+/g, '<url>') : 'error', started); out = await send(PUBLIC, rest, true, priorityOf(list)); }
          } else out = await send(history ? PUBLIC : priv, rest, history, priorityOf(list));
        }
        catch (e) { failure(upstreamName, methods, e instanceof Error ? e.name : 'error', started); throw e; }
        if (Date.now() - started > 5_000) console.log(JSON.stringify({ at: new Date().toISOString(), slow: upstreamName, methods, calls: list.length, bytes: out.text.length, ms: Date.now() - started }));
        if (out.status !== 200) failure(upstreamName, methods, `HTTP ${out.status}`, started);
        else {
          let replies: unknown;
          try { replies = JSON.parse(out.text); } catch { replies = undefined; }
          const byId = new Map((Array.isArray(replies) ? replies : [replies]).map((x) => [(x as { id?: unknown })?.id, x]));
          for (const c of list) if (byId.has(c.id)) blocks.put(c, JSON.stringify(byId.get(c.id)));
        }
        return out;
      });
      res.writeHead(r.status, { 'content-type': 'application/json' }).end(r.text);
    } catch (e) {
      // Upstream detail can name the private URL: return a generic error.
      res.writeHead(502, { 'content-type': 'application/json' }).end(JSON.stringify({ jsonrpc: '2.0', id: null,
        error: { code: -32603, message: `rpc-router: upstream failed (${e instanceof Error ? e.name : 'error'})` } }));
    }
  });
}).listen(Number(values.port), '127.0.0.1', () => console.log(`rpc-router on http://127.0.0.1:${values.port} (devnet; history → public, rest → private)`));
const warmStart = Date.now();
void programData.warm().then(() => console.log(JSON.stringify({ at: new Date().toISOString(), programData: 'warm', programs: programData.addresses.length, ms: Date.now() - warmStart })));
setInterval(() => { console.log(JSON.stringify({ at: new Date().toISOString(), ...counts })); counts = { private: 0, public: 0, history: 0, cached: 0 }; }, 60_000);
const pollFinalized = async () => {
  try {
    const r = await upstream(priv!, JSON.stringify({ jsonrpc: '2.0', id: 1, method: 'getSlot', params: [{ commitment: 'finalized' }] }));
    const slot = (JSON.parse(r.text) as { result?: unknown }).result;
    if (typeof slot === 'number' && (finalizedSlot === undefined || slot > finalizedSlot)) finalizedSlot = slot;
  } catch { /* keep the last known slot */ }
};
void pollFinalized(); setInterval(() => void pollFinalized(), 2_000).unref();
