import { createHash } from 'node:crypto';

/** Shared with the read-only Next route. Only keys configured by the operator reach the RPC. */
export type DexBinding = { marketId: string; engine: string; vault: string; registration: string };
export type DexManifest = { genesisHash: string; markets: DexBinding[] };
const alphabet = '123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz';

export function base58(bytes: Buffer): string {
  let n = BigInt('0x' + bytes.toString('hex')), text = '';
  while (n) {
    text = alphabet[Number(n % 58n)]! + text;
    n /= 58n;
  }
  for (const b of bytes) { if (b) break; text = '1' + text; }
  return text;
}
function address(value: unknown): value is string {
  if (typeof value !== 'string' || !/^[1-9A-HJ-NP-Za-km-z]{32,44}$/.test(value)) return false;
  let n = 0n;
  for (const c of value) n = n * 58n + BigInt(alphabet.indexOf(c));
  const zeros = value.length - value.replace(/^1+/, '').length;
  return n > 0n && zeros + Math.ceil(n.toString(16).length / 2) === 32;
}

export function parseDexManifest(value: unknown): DexManifest {
  if (!value || typeof value !== 'object' || !('markets' in value) || !Array.isArray(value.markets) ||
      !('genesisHash' in value) || !address(value.genesisHash)) throw new Error('BAD_DEX_MANIFEST');
  const seen = new Set<string>(), ids = new Set<string>();
  const markets = value.markets.map((row: unknown) => {
    if (!row || typeof row !== 'object' || !('engine' in row) || !address(row.engine) ||
        !('marketId' in row) || typeof row.marketId !== 'string' || !/^[a-f0-9]{64}$/.test(row.marketId) || /^0+$/.test(row.marketId) ||
        !('vault' in row) || !address(row.vault) || !('registration' in row) || !address(row.registration)) throw new Error('BAD_DEX_BINDING');
    for (const key of [row.engine, row.vault, row.registration]) {
      if (seen.has(key)) throw new Error('DUPLICATE_DEX_BINDING');
      seen.add(key);
    }
    if (ids.has(row.marketId)) throw new Error('DUPLICATE_MARKET_ID');
    ids.add(row.marketId);
    return { marketId: row.marketId, engine: row.engine, vault: row.vault, registration: row.registration };
  });
  return { genesisHash: value.genesisHash, markets };
}

export type DexFill = { outcome: 'yes' | 'no'; timestamp: string; sequence: string;
  tick: string; lots: string; takerBuy: boolean; maker: string; taker: string };
type Books = { yes: string; no: string };
const eventDisc = (name: string) => createHash('sha256').update('event:' + name).digest().subarray(0, 8);
const fillDisc = eventDisc('FillLog'), matchDisc = eventDisc('TakerSignatureLog');

/** Commit a nested invocation's data only when it and its parents return successfully. */
function programLogs(logs: string[], program: string) {
  type Entry = { logIndex: number; data: Buffer };
  const frames: { program: string; entries: Entry[] }[] = [], result: Entry[] = [];
  for (const [logIndex, line] of logs.entries()) {
    const enter = /^Program (\w+) invoke \[(\d+)\]$/.exec(line);
    if (enter) {
      if (Number(enter[2]) !== frames.length + 1) throw new Error('INCOMPLETE_INVOCATION_LOG');
      frames.push({ program: enter[1]!, entries: [] });
      continue;
    }
    const exit = /^Program (\w+) (success|failed:.*)$/.exec(line);
    if (exit) {
      const frame = frames.pop();
      if (!frame || frame.program !== exit[1]) throw new Error('INCOMPLETE_INVOCATION_LOG');
      if (exit[2] === 'success') (frames.at(-1)?.entries ?? result).push(...frame.entries);
      continue;
    }
    const frame = frames.at(-1);
    if (frame?.program === program && line.startsWith('Program data: '))
      frame.entries.push({ logIndex, data: Buffer.from(line.slice('Program data: '.length), 'base64') });
  }
  if (frames.length || logs.includes('Log truncated')) throw new Error('INCOMPLETE_INVOCATION_LOG');
  return result;
}

function trade(outcome: 'yes' | 'no', side: number, price: bigint, lots: bigint, timestamp: bigint,
  sequence: bigint, maker: Buffer, taker: Buffer): DexFill | null {
  if (side > 1) throw new Error('BAD_FILL_SIDE');
  // SD-37 registered markets have price lots in 0.001 ticks and base lots in 0.001 claims.
  if (price <= 0n || price >= 1000n || lots <= 0n) return null;
  return { outcome, timestamp: timestamp.toString(), sequence: sequence.toString(), tick: price.toString(),
    lots: lots.toString(), takerBuy: side === 0, maker: base58(maker), taker: base58(taker) };
}

/** TakerSignatureLog identifies the matching transaction even when FillLog is emitted by a later crank. */
export function fillLogs(logs: string[], program: string, books: Books) {
  const fills: (DexFill & { logIndex: number })[] = [], matches: string[] = [];
  for (const { data, logIndex } of programLogs(logs, program)) {
    const matched = data.subarray(0, 8).equals(matchDisc);
    if (!matched && !data.subarray(0, 8).equals(fillDisc)) continue;
    if (data.length !== (matched ? 48 : 179)) throw new Error('BAD_FILL_LOG');
    const key = base58(data.subarray(8, 40));
    const outcome = key === books.yes ? 'yes' : key === books.no ? 'no' : undefined;
    if (!outcome) continue;
    if (matched) { matches.push(outcome + '/' + data.readBigUInt64LE(40)); continue; }
    const fill = trade(outcome, data[40]!, data.readBigInt64LE(163), data.readBigInt64LE(171), data.readBigUInt64LE(43),
      data.readBigUInt64LE(51), data.subarray(59, 91), data.subarray(115, 147));
    if (fill) fills.push({ ...fill, logIndex });
  }
  return { fills, matches };
}

/** Include matched trades still awaiting maker accounting. Only nodes on the used circular list are events. */
export function heapFills(data: Buffer, outcome: 'yes' | 'no') {
  const result: (DexFill & { heapSlot: number })[] = [];
  if (data.length !== 91288) throw new Error('BAD_HEAP_LENGTH');
  const count = data.readUInt16LE(12), head = data.readUInt16LE(10), visited = new Set<number>();
  let slot = head;
  for (let i = 0; i < count; i++) {
    if (slot >= 600 || visited.has(slot)) throw new Error('BAD_HEAP_CHAIN');
    visited.add(slot);
    const node = 24 + slot * 152, event = node + 8;
    if (data.readUInt16LE(node + 2) === 65535 || data[event]! > 1) throw new Error('BAD_HEAP_NODE');
    if (data[event] === 0) {
      const fill = trade(outcome, data[event + 1]!, data.readBigInt64LE(event + 104), data.readBigInt64LE(event + 120),
        data.readBigUInt64LE(event + 8), data.readBigUInt64LE(event + 16), data.subarray(event + 24, event + 56),
        data.subarray(event + 64, event + 96));
      if (fill) result.push({ ...fill, heapSlot: slot });
    }
    slot = data.readUInt16LE(node);
  }
  if (slot !== head || (!count && head !== 65535)) throw new Error('BAD_HEAP_HEAD');
  return result;
}

export async function dexTradeResponse<T>(engine: string, lookup: (engine: string) => Promise<T | null>) {
  const headers = { 'Cache-Control': 'no-store' };
  try {
    const result = address(engine) ? await lookup(engine) : null;
    return result === null ? Response.json({ error: 'Unknown native market' }, { status: 404, headers }) : Response.json(result, { headers });
  } catch {
    return Response.json({ error: 'OpenBook trades unavailable' }, { status: 503, headers });
  }
}
