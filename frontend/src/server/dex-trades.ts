import { createHash } from 'node:crypto';
import { readFile } from 'node:fs/promises';
import { base58, fillLogs, heapFills, parseDexManifest, type DexBinding, type DexFill } from '../../../packages/pricefeed/src/native/dex-history';
import engineIdl from '../../../solana/idl/eros_engine.json';
import nativeIdl from '../../../solana/idl/eros_native.json';
import pin from '../../../solana/tests/fixtures/openbook-pin.json';

export { dexTradeResponse } from '../../../packages/pricefeed/src/native/dex-history';

type Account = { owner: string; executable: boolean; data: [string, string] };
type Row = { signature: string; slot: number; blockTime: number | null; err: unknown };
type Receipt = { slot: number; signature: string };
type Logged = DexFill & { logIndex: number; recorded: Receipt };
type Trade = DexFill & { execution: Receipt | null; recorded: Receipt | null; logIndex?: number; heapSlot?: number };
type History = { engine: string; through: number; spanSeconds: number; trades: Trade[] };
type Cache = { history: History; logged: Logged[]; matches: Map<string, Row>; at: number; cutoff: bigint };
const prior = new Map<string, Cache>();
const inflight = new Map<string, Promise<History>>();
const finalized = { commitment: 'finalized' };

async function rpc<T>(method: string, params: unknown[]): Promise<T> {
  const url = process.env.SOLANA_NATIVE_RPC || 'http://127.0.0.1:8899';
  const response = await fetch(url, { method: 'POST', cache: 'no-store', redirect: 'error', signal: AbortSignal.timeout(15000),
    headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ jsonrpc: '2.0', id: 1, method, params }) });
  if (!response.ok) throw new Error('Solana RPC unavailable');
  const reply = await response.json() as { error?: unknown; result: T };
  if (reply.error || !('result' in reply)) throw new Error('Solana RPC failed');
  return reply.result;
}

async function accounts(keys: string[]) {
  const result = await rpc<{ context: { slot: number }; value: (Account | null)[] }>('getMultipleAccounts',
    [keys, { ...finalized, encoding: 'base64' }]);
  if (result.value.length !== keys.length || !Number.isSafeInteger(result.context.slot)) throw new Error('Incomplete native binding');
  return result;
}
function accountData(a: Account | null, program: string, name: string) {
  if (!a || a.executable || a.owner !== program || a.data[1] !== 'base64') throw new Error('Invalid account owner');
  const data = Buffer.from(a.data[0], 'base64');
  if (!data.subarray(0, 8).equals(createHash('sha256').update('account:' + name).digest().subarray(0, 8))) throw new Error('Invalid account type');
  return data;
}

async function boundBooks(b: DexBinding) {
  const { value: [va, ra, ea] } = await accounts([b.vault, b.registration, b.engine]);
  const v = accountData(va, nativeIdl.address, 'OutcomeVault'), r = accountData(ra, nativeIdl.address, 'NativeDexMarkets');
  const program = base58(v.subarray(272, 304));
  if (program !== engineIdl.address && program !== nativeIdl.address) throw new Error('Unknown engine');
  const e = accountData(ea, program, program === engineIdl.address ? 'MarketAccount' : 'SpotAnchor');
  const id = Buffer.from(b.marketId, 'hex');
  if (v.length !== 403 || r.length !== 105 || ![v, r, e].every(x => x.subarray(8, 40).equals(id)) ||
      base58(v.subarray(240, 272)) !== b.engine) throw new Error('Invalid vault binding');
  const keys = [base58(r.subarray(40, 72)), base58(r.subarray(72, 104))];
  if (keys[0] === keys[1]) throw new Error('Invalid market registration');
  const { value } = await accounts(keys);
  const heaps = value.map((raw, i) => {
    const m = accountData(raw, pin.program_id, 'Market');
    if (m.length !== 848 || m[9] !== 6 || m[10] !== 6 || m.readBigInt64LE(448) !== 1n || m.readBigInt64LE(456) !== 1000n ||
        !m.subarray(576, 608).equals(v.subarray(176 + i * 32, 208 + i * 32)) || !m.subarray(608, 640).equals(v.subarray(72, 104)))
      throw new Error('Invalid registered market');
    return base58(m.subarray(264, 296));
  });
  if (heaps[0] === heaps[1]) throw new Error('Invalid registered heaps');
  const snapshot = await accounts(heaps);
  const pending = snapshot.value.flatMap((heap, i) => heapFills(accountData(heap, pin.program_id, 'EventHeap'), i ? 'no' : 'yes'));
  return { books: { yes: keys[0], no: keys[1] }, through: snapshot.context.slot, pending };
}

async function refresh(binding: DexBinding, genesis: string, spanSeconds: number, key: string): Promise<History> {
  if (await rpc<string>('getGenesisHash', []) !== genesis) throw new Error('Wrong Solana cluster');
  const { books, through, pending } = await boundBooks(binding);
  const time = await rpc<number | null>('getBlockTime', [through]);
  if (time === null || !Number.isSafeInteger(time)) throw new Error('Unavailable finalized time');
  const cutoff = BigInt(time) - BigInt(spanSeconds), last = prior.get(key);
  const previous = last && last.history.through <= through && last.cutoff <= cutoff ? last : undefined;
  const txs = new Map<string, Row>();
  for (const market of [books.yes, books.no]) {
    let before: string | undefined, finished = false;
    while (!finished) {
      const page = await rpc<Row[]>('getSignaturesForAddress', [market, { ...finalized, before }]);
      for (const row of page) {
        if (row.slot > through) continue;
        if ((previous && row.slot <= previous.history.through) || (row.blockTime !== null && BigInt(row.blockTime) < cutoff)) { finished = true; break; }
        if (!row.err) txs.set(row.signature, row);
      }
      const next = page.at(-1)?.signature;
      if (!next || page.length < 1000) break; // default RPC page size
      if (before === next) throw new Error('Signature cursor did not advance');
      before = next;
    }
  }
  const logged = previous?.logged.filter(t => BigInt(t.timestamp) >= cutoff) ?? [];
  const matches = new Map([...previous?.matches ?? []].filter(([, row]) => row.blockTime === null || BigInt(row.blockTime) >= cutoff));
  for (const [signature, row] of txs) {
    const tx = await rpc<{ slot: number; meta: { err: unknown; logMessages: string[] | null } | null } | null>(
      'getTransaction', [signature, { ...finalized, encoding: 'json', maxSupportedTransactionVersion: 0 }]);
    if (!tx?.meta || tx.slot !== row.slot || !tx.meta.logMessages) throw new Error('Transaction history unavailable');
    if (tx.meta.err) continue;
    const events = fillLogs(tx.meta.logMessages, pin.program_id, books);
    for (const id of events.matches) matches.set(id, row);
    for (const fill of events.fills) if (BigInt(fill.timestamp) >= cutoff) logged.push({ ...fill, recorded: { signature, slot: row.slot } });
  }
  const trades: Trade[] = [...logged, ...pending.filter(f => BigInt(f.timestamp) >= cutoff).map(f => ({ ...f, recorded: null }))].map(fill => {
    const row = matches.get(fill.outcome + '/' + fill.sequence);
    return { ...fill, execution: row ? { signature: row.signature, slot: row.slot } : null };
  });
  trades.sort((a, b) => BigInt(a.timestamp) < BigInt(b.timestamp) ? -1 : BigInt(a.timestamp) > BigInt(b.timestamp) ? 1 :
    (a.execution?.slot ?? through) - (b.execution?.slot ?? through) || (a.logIndex ?? 0) - (b.logIndex ?? 0));
  const history = { engine: binding.engine, through, spanSeconds, trades };
  prior.set(key, { at: Date.now(), history, logged, matches, cutoff });
  return history;
}

export async function dexTrades(engine: string): Promise<History | null> {
  const path = process.env.SOLANA_NATIVE_MANIFEST;
  if (!path) return null;
  const manifest = parseDexManifest(JSON.parse(await readFile(/* turbopackIgnore: true */ path, 'utf8')));
  const binding = manifest.markets.find(m => m.engine === engine);
  if (!binding) return null;
  const hours = Number(process.env.PRICE_HISTORY_HOURS || 24);
  if (!Number.isFinite(hours)) throw new Error('Invalid history interval');
  const spanSeconds = Math.max(3600, Math.min(7 * 86400, Math.round(hours * 3600)));
  const key = JSON.stringify([process.env.SOLANA_NATIVE_RPC, manifest.genesisHash, binding, spanSeconds]);
  const cached = prior.get(key);
  if (cached && Date.now() - cached.at < 5000) return cached.history;
  let job = inflight.get(key);
  if (!job) {
    job = refresh(binding, manifest.genesisHash, spanSeconds, key).finally(() => inflight.delete(key));
    inflight.set(key, job);
  }
  return job;
}
