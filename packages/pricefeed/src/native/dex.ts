import { createHash } from 'node:crypto';
import anchor from '@coral-xyz/anchor';
import { BookSide, IDL, OPENBOOK_PROGRAM_ID, type InnerNode, type LeafNode, type MarketAccount } from '@openbook-dex/openbook-v2';
import { PublicKey, type Connection } from '@solana/web3.js';
import { summarizeBook, type Book, type Level, type Summary } from '../book.js';
import { WAD, UINT64_MAX } from '../math.js';
import { sourceTime } from '../time.js';
import { uintLE, word, type DexPrices } from './dex-observation.js';

const coder = new anchor.BorshCoder(IDL);
const bookDisc = createHash('sha256').update('account:BookSide').digest().subarray(0, 8);
const atomScaled = WAD / 1_000_000n;
type DexAccount = { key: PublicKey; owner: PublicKey; data: Buffer };
type DexSnapshot = { market: DexAccount; bids: DexAccount; asks: DexAccount; blockTime: bigint };
type DexPin = { market: PublicKey; baseMint: PublicKey; quoteMint: PublicKey;
  scheduledT: bigint; depthNLots: bigint; maxSpreadWad: bigint };

export function decodeDexMarket(market: DexAccount): MarketAccount {
  if (!market.owner.equals(OPENBOOK_PROGRAM_ID) || market.data.length !== 848) throw new Error('MARKET_IDENTITY_MISMATCH');
  return coder.accounts.decode<MarketAccount>('market', market.data);
}

/** Policy validated by register_dex_markets and rechecked before orders or trading scripts spend. */
export function checkNativeMarket(m: MarketAccount, base: PublicKey, collateral: PublicKey) {
  if (!m.baseMint.equals(base) || !m.quoteMint.equals(collateral) || m.baseDecimals !== 6 || m.quoteDecimals !== 6 ||
      m.baseLotSize.toString() !== '1000' || m.quoteLotSize.toString() !== '1' || !m.makerFee.isZero() || !m.takerFee.isZero() || !m.timeExpiry.isZero() ||
      ![m.oracleA, m.oracleB, m.openOrdersAdmin, m.consumeEventsAdmin, m.closeMarketAdmin].every(p => p.key.equals(PublicKey.default)))
    throw new Error('REGISTERED_MARKET_IDENTITY_MISMATCH');
}

function levels(data: Buffer, ask: boolean, now: bigint, baseAtoms: bigint, tickWad: bigint, target: bigint): Level[] {
  if (data.length !== 90952 || !data.subarray(0, 8).equals(bookDisc)) throw new Error('BAD_BOOK_ACCOUNT');
  const { roots, nodes } = BookSide.decodeAccountfromBuffer(data);
  const root = roots[0]!, pegged = roots[1]!;
  if (nodes.orderTreeType !== (ask ? 1 : 0) || pegged.leafCount !== 0 || nodes.bumpIndex > nodes.nodes.length ||
      nodes.bumpIndex - nodes.freeListLen !== Math.max(0, 2 * root.leafCount - 1)) throw new Error('BAD_BOOK_HEADER');
  const stack = root.leafCount ? [root.maybeNode] : [];
  const visited = new Set<number>();
  const result: Level[] = [];
  let leafCount = 0, previous: bigint | undefined;
  let total = 0n;
  while (stack.length) {
    const index = stack.pop()!;
    if (index >= nodes.bumpIndex || visited.has(index)) throw new Error('BAD_BOOK_HANDLE');
    visited.add(index);
    // SDK 0.2.10's fast decoder exposes the complete 88-byte node in nodeData. Its declaration
    // instead describes the slower Anchor account decoder, which materializes an array per node.
    const node = nodes.nodes[index]! as unknown as { tag: number; nodeData: Buffer };
    if (node.tag === 1) {
      const inner = coder.types.decode<InnerNode>('InnerNode', node.nodeData);
      const [left, right] = inner.children;
      stack.push(...(ask ? [right!, left!] : [left!, right!]));
      continue;
    }
    if (node.tag !== 2) throw new Error('BAD_BOOK_TAG');
    leafCount++;
    const leaf = coder.types.decode<LeafNode>('LeafNode', node.nodeData);
    const key = BigInt(leaf.key.toString());
    if (previous !== undefined && (ask ? key <= previous : key >= previous)) throw new Error('BAD_BOOK_ORDER');
    previous = key;
    if (leaf.timeInForce) {
      const expiry = BigInt(leaf.timestamp.toString()) + BigInt(leaf.timeInForce);
      if (expiry > UINT64_MAX) throw new Error('BAD_BOOK_EXPIRY');
      if (now >= expiry) continue; // OpenBook LeafNode::is_expired includes the expiry second.
    }
    const priceLots = key >> 64n, lots = BigInt(leaf.quantity.toString());
    const priceWad = priceLots * tickWad;
    if (lots <= 0n) throw new Error('BAD_BOOK_QUANTITY');
    if (priceWad <= 0n || priceWad >= WAD || priceLots >= 1n << 63n) {
      if (total >= target) continue; // SD-32: exclude out-of-domain liquidity beyond impact depth.
      throw new Error('PRICE_OUT_OF_DOMAIN');
    }
    const quantityScaled = lots * baseAtoms * atomScaled;
    total += quantityScaled;
    const last = result.at(-1);
    if (last?.priceWad === priceWad) last.quantityScaled += quantityScaled;
    else result.push({ priceWad, quantityScaled });
  }
  if (leafCount !== root.leafCount) throw new Error('BAD_BOOK_LEAF_COUNT');
  return result;
}

export function decodeDexBook(m: MarketAccount, bids: Buffer, asks: Buffer, now: bigint, depthNLots: bigint): Book {
  const base = BigInt(m.baseLotSize.toString()), quote = BigInt(m.quoteLotSize.toString());
  if (m.baseDecimals !== 6 || m.quoteDecimals !== 6 || base <= 0n || quote <= 0n || quote * WAD % base !== 0n)
    throw new Error('BAD_BOOK_UNITS');
  const tickWad = quote * WAD / base;
  if (depthNLots <= 0n) throw new Error('BAD_DEPTH_RULE');
  const target = depthNLots * WAD / 1000n;
  return { bids: levels(bids, false, now, base, tickWad, target), asks: levels(asks, true, now, base, tickWad, target),
    tickWad, minimumQuantityScaled: base * atomScaled };
}

export async function readDexSnapshot(connection: Connection, marketKey: PublicKey): Promise<DexSnapshot> {
  const first = await connection.getAccountInfoAndContext(marketKey, 'finalized');
  if (!first.value) throw new Error('MISSING_MARKET');
  const header = decodeDexMarket({ key: marketKey, ...first.value });
  const keys = [marketKey, header.bids, header.asks];
  const snapshot = await connection.getMultipleAccountsInfoAndContext(keys, { commitment: 'finalized', minContextSlot: first.context.slot });
  const [market, bids, asks] = snapshot.value.map((a, i) => {
    if (!a || a.executable || !a.owner.equals(OPENBOOK_PROGRAM_ID)) throw new Error('DEX_IDENTITY_MISMATCH');
    return { key: keys[i]!, owner: a.owner, data: a.data };
  });
  if (!market || !bids || !asks) throw new Error('INCOMPLETE_DEX_SNAPSHOT');
  const m = decodeDexMarket(market);
  if (!m.bids.equals(bids.key) || !m.asks.equals(asks.key) || bids.key.equals(asks.key)) throw new Error('BOOK_IDENTITY_MISMATCH');
  const blockTime = await connection.getBlockTime(snapshot.context.slot);
  if (blockTime === null || !Number.isSafeInteger(blockTime) || blockTime <= 0) throw new Error('MISSING_BLOCK_TIME');
  return { market, bids, asks, blockTime: BigInt(blockTime) };
}

type Inspection = { status: 'COLLECTING' | 'INVALID_DEPTH' | 'DEGRADED' | 'QUARANTINED';
  reason: string | null; summary?: Summary; prices?: DexPrices };
export function inspectDexSnapshot(s: DexSnapshot, pin: DexPin, receivedMs: bigint, last: bigint | null, headroom: bigint): Inspection {
  if (headroom <= 0n || headroom > 30000n) throw new Error('BAD_PUBLICATION_HEADROOM');
  try {
    const m = decodeDexMarket(s.market);
    if (!s.market.key.equals(pin.market) || !m.baseMint.equals(pin.baseMint) || !m.quoteMint.equals(pin.quoteMint) ||
        !s.bids.key.equals(m.bids) || !s.asks.key.equals(m.asks) || s.bids.key.equals(s.asks.key) ||
        !s.bids.owner.equals(OPENBOOK_PROGRAM_ID) || !s.asks.owner.equals(OPENBOOK_PROGRAM_ID) ||
        m.baseDecimals !== 6 || m.quoteDecimals !== 6 || !m.oracleA.key.equals(PublicKey.default) || !m.oracleB.key.equals(PublicKey.default))
      throw new Error('DEX_IDENTITY_MISMATCH');
    const time = sourceTime((s.blockTime * 1000n).toString(), receivedMs, last === null ? null : last * 1000n, headroom);
    if (!time.monotone) throw new Error('BACKWARDS_SOURCE_TIME');
    const summary = summarizeBook(decodeDexBook(m, s.bids.data, s.asks.data, s.blockTime, pin.depthNLots), pin.depthNLots, pin.maxSpreadWad, 'vwap');
    if (s.blockTime >= pin.scheduledT || (!m.timeExpiry.isZero() && BigInt(m.timeExpiry.toString()) < s.blockTime))
      return { status: 'DEGRADED', reason: 'MARKET_EXPIRED', summary };
    if (!time.advanced || !time.hasHeadroom) return { status: 'DEGRADED', reason: 'SOURCE_TIME_UNAVAILABLE', summary };
    return { status: summary.valid ? 'COLLECTING' : 'INVALID_DEPTH', reason: summary.reason, summary,
      prices: { priceWad: summary.priceWad ?? 0n, impactBidWad: summary.valid ? summary.impactBidWad! : 0n,
        impactAskWad: summary.valid ? summary.impactAskWad! : 0n, bidDepthLots: summary.bidDepthLots, askDepthLots: summary.askDepthLots } };
  } catch (error) {
    const reason = error instanceof Error ? error.message : String(error);
    return { status: /IDENTITY|BACKWARDS/.test(reason) ? 'QUARANTINED' : 'DEGRADED', reason };
  }
}

type DexRules = { clusterTag: Buffer; marketId: Buffer; sourceId: Buffer; market: PublicKey; bids: PublicKey;
  asks: PublicKey; yes: PublicKey; no: PublicKey; collateral: PublicKey; vault: PublicKey; eventRulesHash: Buffer;
  scheduledT: bigint; depthNLots: bigint; maxSpreadWad: bigint };

/** SD-32 version 2 fixes the YES orientation, fixed orders, finalized time, VWAP and invalid-depth policies. */
export function dexRulesHash(r: DexRules): Buffer {
  const h = createHash('sha256').update('eros.openbook.native-index.v2');
  for (const b of [r.clusterTag, r.marketId, r.sourceId, ...[OPENBOOK_PROGRAM_ID, r.market, r.bids, r.asks, r.yes,
    r.no, r.collateral, r.vault].map(k => k.toBuffer()), r.eventRulesHash]) h.update(word(b));
  return h.update(uintLE(r.scheduledT, 8)).update(uintLE(r.depthNLots, 32)).update(uintLE(r.maxSpreadWad, 32)).digest();
}
