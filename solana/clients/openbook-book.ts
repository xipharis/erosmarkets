// CP12 task 7: an OpenBook v2 book side as price levels, for the browser (no web3.js/anchor). It walks the fixed
// order tree in price order (asks ascending, bids descending), skips expired orders (OpenBook `LeafNode::is_expired`
// counts the expiry second) and merges equal prices. Checked against packages/pricefeed's `decodeDexBook` (the
// official SDK decoder) on the archived devnet book in test/openbook.test.ts.
import * as ob from './openbook/index.js';

export type BookLevel = { priceLots: bigint; lots: bigint };
const anyNode = ob.getAnyNodeEncoder(), inner = ob.getInnerNodeDecoder(), leaf = ob.getLeafNodeDecoder();

export type BookOrder = { key: bigint; owner: string; priceLots: bigint; lots: bigint };

/** Price levels, best first. */
export function bookLevels(data: Uint8Array, ask: boolean, now: bigint): BookLevel[] {
  const out: BookLevel[] = [];
  for (const o of bookOrders(data, ask, now)) {
    const last = out.at(-1);
    if (last?.priceLots === o.priceLots) last.lots += o.lots;
    else out.push({ priceLots: o.priceLots, lots: o.lots });
  }
  return out;
}

/** Live orders, best first: the order id (tree key; its top 64 bits are the price), the owner's open-orders account. */
export function bookOrders(data: Uint8Array, ask: boolean, now: bigint): BookOrder[] {
  if (data.length !== ob.getBookSideSize()) throw new Error('This is not an OpenBook book side.');
  const side = ob.getBookSideDecoder().decode(data);
  if (![...side.discriminator].every((b, i) => b === ob.BOOK_SIDE_DISCRIMINATOR[i])) throw new Error('This is not an OpenBook book side.');
  const [root, pegged] = side.roots, nodes = side.nodes;
  if (nodes.orderTreeType !== (ask ? 1 : 0) || pegged!.leafCount !== 0 || nodes.bumpIndex > nodes.nodes.length) throw new Error('Unexpected OpenBook book.');
  const stack = root!.leafCount ? [root!.maybeNode] : [], seen = new Set<number>(), out: BookOrder[] = [];
  let leaves = 0;
  while (stack.length) {
    const index = stack.pop()!;
    if (index >= nodes.bumpIndex || seen.has(index)) throw new Error('Corrupt OpenBook book.');
    seen.add(index);
    const node = nodes.nodes[index]!, bytes = anyNode.encode(node);
    if (node.tag === 1) {
      const [left, right] = inner.decode(bytes).children;
      stack.push(...(ask ? [right!, left!] : [left!, right!]));
      continue;
    }
    if (node.tag !== 2) throw new Error('Corrupt OpenBook book.');
    leaves++;
    const l = leaf.decode(bytes);
    if (l.timeInForce && now >= l.timestamp + BigInt(l.timeInForce)) continue;
    out.push({ key: l.key, owner: l.owner, priceLots: l.key >> 64n, lots: l.quantity });
  }
  if (leaves !== root!.leafCount) throw new Error('Corrupt OpenBook book.');
  return out;
}
