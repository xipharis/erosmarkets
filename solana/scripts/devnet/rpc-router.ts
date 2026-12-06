// CP14: a local JSON-RPC router for running services on this machine against devnet.
//   node --import tsx rpc-router.ts [--port 18999]
// The private RPC (SOLANA_NATIVE_RPC in the root .env) serves current state but no transaction history; the public
// devnet RPC serves history but answers bursts with HTTP 429. The router sends history methods to the public RPC
// (queued, at most HISTORY_CONCURRENCY in flight, retrying 429 with backoff) and everything else to the private RPC.
// Both upstreams must report the devnet genesis hash at start. It listens on 127.0.0.1 only and never logs the
// private URL (it may carry an API key).
import { createServer } from 'node:http';
import { parseArgs } from 'node:util';
import { loadDotEnv } from './src/env.ts';

const DEVNET_GENESIS = 'EtWTRABZaYq6iMfeYKouRu166VU2xqa1wcaWoxPkrZBG';
const PUBLIC = 'https://api.devnet.solana.com';
const HISTORY = new Set(['getTransaction', 'getSignaturesForAddress', 'getBlock', 'getBlocks', 'getBlocksWithLimit',
  'getFirstAvailableBlock', 'getConfirmedTransaction', 'getConfirmedSignaturesForAddress2', 'getConfirmedBlock']);
const HISTORY_CONCURRENCY = 2;

const { values } = parseArgs({ options: { port: { type: 'string', default: '18999' } } });
const priv = process.env.SOLANA_NATIVE_RPC ?? loadDotEnv().SOLANA_NATIVE_RPC;
if (!priv) throw new Error('SOLANA_NATIVE_RPC is not set (root .env)');

type Call = { method?: string; params?: unknown[] };
/** getSignatureStatuses with searchTransactionHistory needs history too. */
const needsHistory = (c: Call) => HISTORY.has(c.method ?? '') ||
  (c.method === 'getSignatureStatuses' && (c.params?.[1] as { searchTransactionHistory?: boolean } | undefined)?.searchTransactionHistory === true);

const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));
let inFlight = 0; const waiting: (() => void)[] = [];
async function slot() { if (inFlight < HISTORY_CONCURRENCY) { inFlight++; return; } await new Promise<void>((r) => waiting.push(r)); inFlight++; }
function release() { inFlight--; waiting.shift()?.(); }

async function forward(url: string, body: string, history: boolean): Promise<{ status: number; text: string }> {
  if (history) await slot();
  try {
    for (let attempt = 0; ; attempt++) {
      // A hung upstream connection must not hold a history slot forever: 20 s per attempt, network errors retried.
      let res: Response, text: string;
      try {
        res = await fetch(url, { method: 'POST', headers: { 'content-type': 'application/json' }, body, signal: AbortSignal.timeout(20_000) });
        text = await res.text();
      } catch (e) {
        if (attempt < 4) { await sleep(500 * 2 ** attempt); continue; }
        throw e;
      }
      if (res.status === 429 && attempt < 8) { await sleep(Math.min(500 * 2 ** attempt, 15_000)); continue; }
      // The finalized slot comes from the private RPC; the public RPC can be a moment behind it ("Block not available",
      // -32004; "slot skipped or missing", -32007 is final and passed through).
      if (history && res.status === 200 && /"code":\s*-32004/.test(text) && attempt < 6) { await sleep(1_000); continue; }
      return { status: res.status, text };
    }
  } finally { if (history) release(); }
}

async function genesis(url: string) {
  const r = await forward(url, JSON.stringify({ jsonrpc: '2.0', id: 1, method: 'getGenesisHash' }), url === PUBLIC);
  return (JSON.parse(r.text) as { result?: string }).result;
}
for (const [name, url] of [['private', priv], ['public', PUBLIC]] as const)
  if (await genesis(url) !== DEVNET_GENESIS) throw new Error(`${name} RPC is not devnet; refusing`);

let counts = { private: 0, public: 0 };
createServer((req, res) => {
  if (req.method !== 'POST') { res.writeHead(405).end(); return; }
  const chunks: Buffer[] = [];
  req.on('data', (c: Buffer) => chunks.push(c));
  req.on('end', async () => {
    const body = Buffer.concat(chunks).toString();
    try {
      const parsed = JSON.parse(body) as Call | Call[];
      const history = (Array.isArray(parsed) ? parsed : [parsed]).some(needsHistory);
      counts[history ? 'public' : 'private']++;
      const r = await forward(history ? PUBLIC : priv, body, history);
      res.writeHead(r.status, { 'content-type': 'application/json' }).end(r.text);
    } catch (e) {
      // Upstream detail can name the private URL: return a generic error.
      res.writeHead(502, { 'content-type': 'application/json' }).end(JSON.stringify({ jsonrpc: '2.0', id: null,
        error: { code: -32603, message: `rpc-router: upstream failed (${e instanceof Error ? e.name : 'error'})` } }));
    }
  });
}).listen(Number(values.port), '127.0.0.1', () => console.log(`rpc-router on http://127.0.0.1:${values.port} (devnet; history → public, rest → private)`));
setInterval(() => { console.log(JSON.stringify({ at: new Date().toISOString(), ...counts })); counts = { private: 0, public: 0 }; }, 60_000);
