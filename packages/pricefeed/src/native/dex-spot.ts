import anchor from '@coral-xyz/anchor';
import { OpenBookV2Client, type EventHeapAccount, type FillEvent, type OutEvent } from '@openbook-dex/openbook-v2';
import { Keypair, PublicKey, type TransactionInstruction } from '@solana/web3.js';
import { createAssociatedTokenAccountIdempotentInstruction, getAssociatedTokenAddressSync } from '@solana/spl-token';
import { type DexChain, pda } from './dex-chain.js';
import { decodeDexMarket, decodeDexBook, checkNativeMarket, readDexSnapshot } from './dex.js';
import { arbitragePlan, WAD_PER_TICK, type ArbitrageSide } from './dex-plans.js';
import { WAD } from '../math.js';

const bn = (n: bigint) => new anchor.BN(n.toString());
const maxI64 = (1n << 63n) - 1n;

/** One book's quote shape around its centre: the best bid `bidTicks` below, the best ask `askTicks` above, then `levels`
 *  orders of `lots` per side, `levelTicks` apart. A seat holds 24 orders, so at most 12 levels per side. */
export type SpotShape = { bidTicks: bigint; askTicks: bigint; lots: bigint; levels: bigint; levelTicks: bigint };
/** Both books' ticks, best first: YES around `fair`, NO around 1000 − fair. */
export function spotLadder(fair: bigint, q: SpotShape) {
  if (q.bidTicks < 0n || q.askTicks < 0n || q.bidTicks + q.askTicks < 1n || q.lots <= 0n || q.lots * 1000n > maxI64 ||
    q.levels < 1n || q.levels > 12n || q.levelTicks < 1n) throw new Error('INVALID_SPOT_QUOTE');
  const span = (q.levels - 1n) * q.levelTicks;
  const book = (mid: bigint) => {
    if (mid - q.bidTicks - span < 1n || mid + q.askTicks + span > 999n) throw new Error('INVALID_SPOT_QUOTE');
    const side = (best: bigint, dir: bigint) => Array.from({ length: Number(q.levels) }, (_, i) => best + dir * BigInt(i) * q.levelTicks);
    return { bids: side(mid - q.bidTicks, -1n), asks: side(mid + q.askTicks, 1n) };
  };
  return { yes: book(fair), no: book(1000n - fair) };
}

export class SpotDesk {
  readonly sdk: OpenBookV2Client;
  constructor(readonly chain: DexChain, readonly owner: Keypair) {
    const provider = new anchor.AnchorProvider(chain.rpc, new anchor.Wallet(owner), { commitment: 'confirmed' });
    this.sdk = new OpenBookV2Client(provider);
  }

  async market(key: PublicKey, base: PublicKey, collateral: PublicKey) {
    const a = await this.chain.rpc.getAccountInfo(key, 'confirmed');
    if (!a || a.executable) throw new Error('MISSING_OPENBOOK_MARKET');
    const m = decodeDexMarket({ key, ...a });
    checkNativeMarket(m, base, collateral);
    return m;
  }

  async createMarkets(yes: Keypair, no: Keypair) {
    const c = this.chain, payer = this.owner.publicKey;
    const { collateral } = await c.vaultState(false);
    const config = await c.account(pda(c.nativeId, 'native_config'), 'native', 'NativeConfig');
    if (!config.subarray(8, 40).equals(payer.toBuffer()) || !config.subarray(72, 104).equals(collateral.toBuffer()))
      throw new Error('REGISTRATION_REQUIRES_CONFIGURED_GOVERNANCE');
    if (yes.publicKey.equals(no.publicKey)) throw new Error('DUPLICATE_MARKET_KEY');
    if (await c.rpc.getAccountInfo(c.registration)) {
      const registered = await c.registered(true);
      if (!registered.yes.equals(yes.publicKey) || !registered.no.equals(no.publicKey)) throw new Error('MARKETS_ALREADY_REGISTERED');
      return { yes: registered.yes.toBase58(), no: registered.no.toBase58() };
    }
    for (const [side, market, base] of [['YES', yes, c.yes], ['NO', no, c.no]] as const) {
      if (!await c.rpc.getAccountInfo(market.publicKey)) {
        const [ix, signers] = await this.sdk.createMarketIx(payer, side + '/USDC', collateral, base,
          bn(1n), bn(1000n), bn(0n), bn(0n), bn(0n), null, null, null, null, null,
          { confFilter: 0, maxStalenessSlots: null }, market);
        await c.send(this.owner, ix, signers);
      }
      await this.market(market.publicKey, base, collateral);
    }
    return { yes: yes.publicKey.toBase58(), no: no.publicKey.toBase58(), registrationTx: await c.send(this.owner,
      [c.ix('native', 'register_dex_markets', { payer, governance: payer, yes_market: yes.publicKey, no_market: no.publicKey })]) };
  }

  async ensureTokenAccounts(collateral: PublicKey) {
    const owner = this.owner.publicKey;
    const mints = [this.chain.yes, this.chain.no, collateral], keys = mints.map(m => getAssociatedTokenAddressSync(m, owner));
    const existing = await this.chain.rpc.getMultipleAccountsInfo(keys, 'confirmed');
    const missing = mints.flatMap((m, i) => existing[i] ? [] : [createAssociatedTokenAccountIdempotentInstruction(owner, keys[i]!, owner, m)]);
    if (missing.length) await this.chain.send(this.owner, missing);
  }

  async arbitrage(side: ArbitrageSide, claims: bigint) {
    const c = this.chain, owner = this.owner.publicKey, { collateral } = await c.vaultState();
    const registered = await c.registered();
    const legs = await Promise.all((['yes', 'no'] as const).map(async outcome => {
      const key = registered[outcome], snap = await readDexSnapshot(c.rpc, key), m = decodeDexMarket(snap.market);
      checkNativeMarket(m, c[outcome], collateral);
      if (!m.timeExpiry.isZero() && BigInt(m.timeExpiry.toString()) < snap.blockTime) throw new Error('EXPIRED_DEX_MARKET');
      const book = decodeDexBook(m, snap.bids.data, snap.asks.data, snap.blockTime, claims * 1000n);
      const level = (side === 'split-sell' ? book.bids : book.asks)[0];
      if (!level) throw new Error('EMPTY_EXECUTABLE_TOP');
      return { key, m, top: { tick: level.priceWad / WAD_PER_TICK, lots: level.quantityScaled * 1000n / WAD } };
    }));
    const [yes, no] = [legs[0]!, legs[1]!];
    const plan = arbitragePlan(side, claims, yes.top, no.top);
    if (plan.atoms > maxI64) throw new Error('OPENBOOK_ORDER_LOTS_OVERFLOW');
    await this.ensureTokenAccounts(collateral);
    const userQuoteAccount = getAssociatedTokenAddressSync(collateral, owner);
    const take = async (leg: typeof yes) => {
      const { key, m, top } = leg;
      // SDK 0.2.10's wrapper types this as PlaceOrderArgs. The pinned IDL accurately describes PlaceTakeOrderArgs.
      return this.sdk.program.methods.placeTakeOrder({ side: side === 'split-sell' ? { ask: {} } : { bid: {} },
        priceLots: bn(top.tick), maxBaseLots: bn(plan.lots), maxQuoteLotsIncludingFees: bn(side === 'split-sell' ? maxI64 : top.tick * plan.lots),
        orderType: { fillOrKill: {} }, limit: 255 }).accounts({ signer: owner, penaltyPayer: owner, market: key,
        marketAuthority: m.marketAuthority, bids: m.bids, asks: m.asks, eventHeap: m.eventHeap, marketBaseVault: m.marketBaseVault,
        marketQuoteVault: m.marketQuoteVault, userBaseAccount: getAssociatedTokenAddressSync(m.baseMint, owner), userQuoteAccount,
        oracleA: null, oracleB: null, openOrdersAdmin: null }).instruction();
    };
    const legsIx = await Promise.all([take(yes), take(no)]);
    const set = c.setIx(side === 'split-sell' ? 'split' : 'merge', owner, collateral, plan.atoms);
    const tx = await c.send(this.owner, side === 'split-sell' ? [set, ...legsIx] : [...legsIx, set]);
    const confirmed = await c.rpc.getTransaction(tx, { commitment: 'confirmed', maxSupportedTransactionVersion: 0 });
    const index = confirmed?.transaction.message.staticAccountKeys.findIndex(k => k.equals(userQuoteAccount));
    const before = confirmed?.meta?.preTokenBalances?.find(b => b.accountIndex === index)?.uiTokenAmount.amount;
    const after = confirmed?.meta?.postTokenBalances?.find(b => b.accountIndex === index)?.uiTokenAmount.amount;
    // A confirmed transaction may briefly precede its RPC metadata. Always return its signature.
    return { ...plan, tx, collateralBalanceChangeAtoms: before !== undefined && after !== undefined ? BigInt(after) - BigInt(before) : null };
  }

  /** Replace both books' quotes with `shape` around `fair`, or cancel them all when `shape` is undefined. */
  async quoteSpot(fair: bigint, shape: SpotShape | undefined) {
    const c = this.chain, owner = this.owner.publicKey, cancel = !shape, ladder = shape && spotLadder(fair, shape);
    const vault = await c.vaultState(), registered = await c.registered();
    if (!cancel && await c.now() >= vault.scheduledT) throw new Error('MARKET_EXPIRED');
    if (!cancel) await this.ensureTokenAccounts(vault.collateral);
    const transactions: string[] = [];
    for (const outcome of ['yes', 'no'] as const) {
      const key = registered[outcome], m = await this.market(key, c[outcome], vault.collateral);
      const indexer = await this.sdk.program.account.openOrdersIndexer.fetchNullable(this.sdk.findOpenOrdersIndexer(owner));
      const addresses = indexer?.addresses ?? [];
      const rows = addresses.length ? await this.sdk.program.account.openOrdersAccount.fetchMultiple(addresses) : [];
      const seats = addresses.filter((_key, i) => {
        const row = rows[i];
        if (!row || !row.owner.equals(owner)) throw new Error('OPEN_ORDERS_IDENTITY_MISMATCH');
        return row.market.equals(key);
      });
      if (!seats.length) {
        if (cancel) continue;
        const [ix, address] = await this.sdk.createOpenOrdersIx(key, outcome + '-quotes', owner, null);
        transactions.push(await c.send(this.owner, ix)); seats.push(address);
      }
      // This maker may have multiple seats. Cancel the older quotes across all of them
      // before replacing the pair on one seat, so a previous seat cannot cross the new maker.
      if (cancel) await this.ensureTokenAccounts(vault.collateral);
      const primary = seats[0]!;
      for (const seat of [...seats.slice(1), primary]) {
        const orders = await this.sdk.program.account.openOrdersAccount.fetch(seat);
        if (!orders.owner.equals(owner) || !orders.market.equals(key)) throw new Error('OPEN_ORDERS_IDENTITY_MISMATCH');
        const userBase = getAssociatedTokenAddressSync(m.baseMint, owner), userQuote = getAssociatedTokenAddressSync(vault.collateral, owner);
        let ix: TransactionInstruction;
        if (cancel || !seat.equals(primary)) {
          [ix] = await this.sdk.cancelAllOrdersIx(seat, orders, m, 255, null);
        } else {
          const { bids, asks } = ladder![outcome];
          const order = (tick: bigint) => ({ priceLots: bn(tick), maxQuoteLotsIncludingFees: bn(shape!.lots * tick), expiryTimestamp: bn(0n) });
          [ix] = await this.sdk.cancelAllAndPlaceOrdersIx(seat, key, m, userBase, userQuote, null, { postOnly: {} },
            bids.map(order), asks.map(order));
        }
        const [settle] = await this.sdk.settleFundsIx(seat, orders, key, m, userBase, userQuote, null, owner);
        transactions.push(await c.send(this.owner, [ix, settle]));
      }
    }
    return transactions;
  }

  /** YES minus NO this maker holds (lots): wallet, free on its seats and locked in its asks (CP14 spot-follow). */
  async heldNetLots() {
    const c = this.chain, owner = this.owner.publicKey, vault = await c.vaultState(), registered = await c.registered();
    const indexer = await this.sdk.program.account.openOrdersIndexer.fetchNullable(this.sdk.findOpenOrdersIndexer(owner));
    const addresses = indexer?.addresses ?? [];
    const rows = addresses.length ? await this.sdk.program.account.openOrdersAccount.fetchMultiple(addresses) : [];
    const held: Record<'yes' | 'no', bigint> = { yes: 0n, no: 0n };
    for (const outcome of ['yes', 'no'] as const) {
      const key = registered[outcome], m = await this.market(key, c[outcome], vault.collateral);
      const wallet = await c.rpc.getTokenAccountBalance(getAssociatedTokenAddressSync(m.baseMint, owner), 'confirmed')
        .then(r => BigInt(r.value.amount)).catch(() => 0n);
      let native = wallet;
      rows.forEach(row => {
        if (!row || !row.owner.equals(owner)) throw new Error('OPEN_ORDERS_IDENTITY_MISMATCH');
        if (row.market.equals(key)) native += BigInt(row.position.baseFreeNative.toString())
          + BigInt(row.position.asksBaseLots.toString()) * BigInt(m.baseLotSize.toString());
      });
      held[outcome] = native / BigInt(m.baseLotSize.toString()); // base lot = 0.001 claim (checkNativeMarket)
    }
    return held.yes - held.no;
  }

  async crank() {
    const c = this.chain, vault = await c.vaultState(), registered = await c.registered();
    const signatures: string[] = [];
    for (const outcome of ['yes', 'no'] as const) {
      const key = registered[outcome], m = await this.market(key, c[outcome], vault.collateral);
      const heap = await this.sdk.program.account.eventHeap.fetch(m.eventHeap) as EventHeapAccount;
      // The deployed consume_events instruction takes the first eight used nodes. SDK's
      // getAccountsToConsume scans unused slots too, so follow the heap's own used list.
      const accounts = new Map<string, PublicKey>();
      const count = Math.min(heap.header.count, 8);
      let slot = heap.header.usedHead;
      for (let i = 0; i < count; i++) {
        const node = heap.nodes[slot];
        if (!node || node.event.eventType > 1) throw new Error('BAD_DEX_EVENT_HEAP');
        const data = Buffer.from([node.event.eventType, ...node.event.padding]);
        const coder = this.sdk.program.coder.types;
        const account = node.event.eventType === 0 ? coder.decode<FillEvent>('FillEvent', data).maker : coder.decode<OutEvent>('OutEvent', data).owner;
        accounts.set(account.toBase58(), account); slot = node.next;
      }
      if (count) signatures.push(await c.send(this.owner, [await this.sdk.consumeEventsIx(key, m, bn(BigInt(count)), [...accounts.values()])]));
    }
    return signatures;
  }
}
