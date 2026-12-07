import anchor from '@coral-xyz/anchor';
import { Keypair, PublicKey } from '@solana/web3.js';
import { largeLE, pda, type DexChain, type EngineState } from './dex-chain.js';
import { uintLE } from './dex-observation.js';
import { breakerReady, quoteTicks } from './dex-plans.js';
import { createHash } from 'node:crypto';
import { join } from 'node:path';
import { setTimeout as sleep } from 'node:timers/promises';
import { address, createKeyPairSignerFromBytes, createSolanaRpc, type Instruction, type TransactionSigner } from '@solana/kit';
import { assertLocalSolanaWrites, createSolanaChain } from '@eros/chain/solana';
import { SolanaTxJournal, SolanaTxService, type SolanaFeeBudget, type TxRecord } from '@eros/solana-tx';

class NativeOperationStopped extends Error {
  constructor(readonly record: TxRecord) { super('NATIVE_OPERATION_' + (record.outcome ?? record.status) + ':' + record.signature); }
}

/** CP10 installs this once before invoking the existing native policy loops. */
export async function durableNativeTransport(c: DexChain, stateDirectory: string,
  roles: { name: string; keypair: Keypair; budget: SolanaFeeBudget }[]) {
  c.assertWritable();
  const genesisHash = await c.rpc.getGenesisHash();
  assertLocalSolanaWrites(c.rpc.rpcEndpoint, genesisHash);
  if (new Set(roles.map(role => role.keypair.publicKey.toBase58())).size !== roles.length) throw new Error('SOLANA_ROLE_KEYS_MUST_BE_DISTINCT');
  const services = new Map<string, { journal: SolanaTxJournal; service: SolanaTxService; signer: TransactionSigner }>();
  const settle = async (service: SolanaTxService, initial: TxRecord) => {
    let record = initial;
    while (record.status === 'pending' || record.status === 'confirmed') {
      record = await service.resume(record.id, { rebuild: false });
      if (record.status !== 'pending' && record.status !== 'confirmed') break;
      // A missing receipt after expiry is still unresolved, never permission to
      // rebuild. Retain it for the next pass without holding startup indefinitely.
      if (BigInt(await c.rpc.getBlockHeight('finalized')) > record.lastValidBlockHeight) break;
      await sleep(200);
    }
    return record;
  };
  try {
    for (const role of roles) {
      const signer = await createKeyPairSignerFromBytes(role.keypair.secretKey);
      const journal = new SolanaTxJournal({ path: join(stateDirectory, role.name + '.sqlite'), budget: role.budget,
        identity: { genesisHash, role: 'native-' + role.name, payer: signer.address } });
      const service = new SolanaTxService({ chain: createSolanaChain({ rpcUrl: c.rpc.rpcEndpoint, signer, commitment: 'finalized' }),
        rpc: createSolanaRpc(c.rpc.rpcEndpoint), signer, journal });
      services.set(signer.address, { journal, service, signer });
      // Reconcile unfinished sends before the restarted policy loop reads a new plan.
      // Terminal outcomes are already durable in the journal; no separate work
      // queue or notification needs an acknowledgement on this state-driven path.
      for (const record of journal.pending()) await settle(service, record);
    }
    c.setSendPort(async (payer, instructions, extra) => {
      const runtime = services.get(payer.publicKey.toBase58());
      if (!runtime || extra.length) throw new Error('NATIVE_UNCONFIGURED_SIGNER_ROLE');
      for (const pending of runtime.journal.pending()) {
        const record = await settle(runtime.service, pending);
        if (record.status === 'pending' || record.status === 'confirmed') throw new NativeOperationStopped(record);
      }
      const { signer } = runtime;
      const converted: Instruction[] = instructions.map(ix => ({ programAddress: address(ix.programId.toBase58()), data: ix.data,
        accounts: ix.keys.map(meta => {
          if (meta.isSigner && !meta.pubkey.equals(payer.publicKey)) throw new Error('NATIVE_UNCONFIGURED_SIGNER_ROLE');
          return { address: address(meta.pubkey.toBase58()), role: (Number(meta.isWritable) | Number(meta.isSigner) << 1) as 0 | 1 | 2 | 3,
            ...(meta.isSigner ? { signer } : {}) };
        }) }));
      // A replayable state/cursor identity, including the genuine sample slot for
      // recurring captures. No random operation id or new native retry transport.
      const keys = [...new Map(instructions.flatMap(ix => ix.keys.filter(meta => meta.isWritable))
        .map(meta => [meta.pubkey.toBase58(), meta.pubkey])).values()];
      const accounts = await c.rpc.getMultipleAccountsInfo(keys, 'finalized');
      const hash = createHash('sha256').update(genesisHash).update(c.marketId);
      for (const [i, key] of keys.entries()) hash.update(key.toBuffer()).update(accounts[i]?.data ?? Buffer.alloc(0));
      for (const ix of instructions) hash.update(ix.programId.toBuffer()).update(ix.data);
      const sample = c.engineIdl.instructions.find(ix => ix.name === 'sample_perp')!.discriminator;
      if (instructions.some(ix => ix.programId.equals(c.engineId) && ix.data.subarray(0, 8).equals(Buffer.from(sample))))
        hash.update(String(await c.rpc.getSlot('finalized')));
      const id = 'native:' + hash.digest('hex');
      const record = await settle(runtime.service, runtime.journal.get(id) ?? await runtime.service.submit({ id, instructions: converted }));
      if (record.outcome !== 'succeeded' || !record.receipt) throw new NativeOperationStopped(record);
      return record.signature;
    });
    return { close() { for (const { journal } of services.values()) journal.close(); } };
  } catch (error) { for (const { journal } of services.values()) journal.close(); throw error; }
}

export function envUint(name: string, fallback: string): bigint {
  const v = process.env[name] ?? fallback;
  if (!/^(0|[1-9]\d*)$/.test(v)) throw new Error('Invalid unsigned integer: ' + name);
  return BigInt(v);
}

async function view(c: DexChain, payer: PublicKey, state: EngineState, name: string, args: Buffer = Buffer.alloc(0)) {
  const result = await c.simulate(payer, c.ix('engine', name, state.keys, args));
  if (result.err || result.returnData?.programId !== c.engineId.toBase58() || result.returnData.data[1] !== 'base64')
    throw new Error('ENGINE_VIEW_FAILED_' + name);
  return Buffer.from(result.returnData.data[0], 'base64');
}
async function twap(c: DexChain, payer: PublicKey, state: EngineState, end: bigint) {
  const result = await view(c, payer, state, 'view_index_twap', uintLE(end, 8));
  if (result.length !== 97) throw new Error('BAD_TWAP_VIEW');
  return result[0] === 1 ? largeLE(result, 1) : null;
}

async function recentMonitorRequest(c: DexChain, lookback: bigint) {
  const disc = c.engineIdl.instructions.find(i => i.name === 'request_reduce_only')!.discriminator;
  const since = BigInt(await c.rpc.getSlot('confirmed')) - lookback;
  let before: string | undefined;
  for (;;) {
    const page = await c.rpc.getSignaturesForAddress(c.engine, before ? { before } : {}, 'confirmed');
    for (const row of page) {
      if (BigInt(row.slot) < since) return false;
      if (row.err) continue;
      const tx = await c.rpc.getParsedTransaction(row.signature, { commitment: 'confirmed', maxSupportedTransactionVersion: 0 });
      if (!tx?.meta || !tx.meta.innerInstructions) throw new Error('Monitor request history unavailable');
      const instructions = [...tx.transaction.message.instructions, ...tx.meta.innerInstructions.flatMap(i => i.instructions)];
      if (instructions.some(ix => ix.programId.equals(c.engineId) && 'data' in ix &&
          ix.accounts[1]?.equals(c.engine) && Buffer.from(anchor.utils.bytes.bs58.decode(ix.data)).subarray(0, 8).equals(Buffer.from(disc)))) return true;
    }
    if (page.length !== 1000) return false;
    const next = page.at(-1)!.signature;
    if (next === before) throw new Error('Monitor history did not advance');
    before = next;
  }
}

export async function breaker(c: DexChain, reporter: Keypair, monitor?: Keypair) {
  const s = await c.engineState();
  if (!s.movementRestricted) return 'unrestricted';
  if (!monitor || s.monitorRestricted) return 'restricted; operator review';
  const now = await c.now(), stable = envUint('STABLE_SECS', '300');
  if (!stable || now < s.movementAt + stable) return 'awaiting stable index';
  const [a,b] = await Promise.all([twap(c, reporter.publicKey, s, now), twap(c, reporter.publicKey, s, now - stable)]);
  if (!breakerReady(now, s.movementAt, stable, s.monitorRestricted, a, b) ||
      await recentMonitorRequest(c, envUint('BREAKER_LOOKBACK', '3000'))) return 'restriction retained';
  const fresh = await c.engineState();
  if (!fresh.movementRestricted || fresh.monitorRestricted || fresh.movementAt !== s.movementAt) return 'restriction changed';
  const reason = Buffer.alloc(32); reason.write('keeper-index-stable');
  return c.send(monitor, [c.ix('engine', 'clear_reduce_only', { ...s.keys, caller: monitor.publicKey }, reason)]);
}

/** Recover live maker order ids from the engine's actual slab, including after a process restart. */
export async function quotes(c: DexChain, maker: Keypair, force = false) {
  const s = await c.engineState(), now = await c.now();
  const index = await twap(c, maker.publicKey, s, now);
  if (index === null || s.halted || now >= s.scheduledT) return 'index unavailable or market closed';
  const half = envUint('HALF', '10'), lots = envUint('LOTS', '150000'), follow = envUint('FOLLOW', '8');
  const target = quoteTicks(index, half), targetMid = (target.bid + target.ask) / 2n;
  if (!lots) throw new Error('ZERO_QUOTE_SIZE');
  const trader = pda(c.engineId, 'trader', c.engine.toBuffer(), maker.publicKey.toBuffer());
  const [id, book] = await Promise.all([c.account(trader, 'engine', 'TraderIndex', true), c.account(s.keys.book, 'engine', 'BookAccount', true)]);
  if (!id.subarray(8, 40).equals(c.engine.toBuffer()) || !id.subarray(40, 72).equals(maker.publicKey.toBuffer()) ||
      !book.subarray(8, 40).equals(c.engine.toBuffer())) throw new Error('BOOK_TRADER_IDENTITY_MISMATCH');
  const owner = id.readUInt32LE(72), capacity = book.readUInt32LE(40);
  // BookAccount header, 272-byte BookHeader, then the 1000 pairs of 24-byte levels.
  const start = 48 + 272 + 1000 * 2 * 24;
  if (book.length !== start + 88 * capacity || !owner) throw new Error('BAD_ENGINE_BOOK');
  const cancels: bigint[] = [];
  let bid = 0n, ask = 0n, ownBid = false, ownAsk = false;
  const slot = BigInt(await c.rpc.getSlot('confirmed'));
  for (let i = 1; i < capacity; i++) {
    const at = start + i * 88, flags = book[at + 14]!;
    if (!(flags & 4)) continue;
    const mine = book.readUInt32LE(at) === owner;
    if (mine) cancels.push((BigInt(book[at + 15]!) << 24n) | BigInt(i));
    const expiry = book.readBigUInt64LE(at + 48);
    if (book.readBigUInt64LE(at + 32) !== s.orderEpoch || (expiry !== 0n && slot > expiry)) continue;
    const tick = BigInt(book.readUInt16LE(at + 12));
    if (flags & 1) { if (tick > bid) bid = tick; ownBid ||= mine; }
    else { if (!ask || tick < ask) ask = tick; ownAsk ||= mine; }
  }
  const mid = (bid + ask) / 2n;
  if (!force && ownBid && ownAsk && bid && ask && (mid > targetMid ? mid - targetMid : targetMid - mid) < follow) return 'quotes in range';
  const actions = Math.min(book[49]!, 32); // eros_book::Book::max_batch_actions
  if (actions < 2) throw new Error('BOOK_BATCH_CANNOT_QUOTE_BOTH_SIDES');
  const place = (isBid: boolean, tick: bigint) => Buffer.concat([Buffer.from([2, Number(isBid), 0]), uintLE(tick, 2),
    uintLE(lots, 8), Buffer.from([book[49]!]), uintLE(0n, 8)]);
  const sendBatch = (ids: bigint[], places: Buffer[]) => c.send(maker, [c.ix('engine', 'batch',
    { ...s.keys, owner: maker.publicKey, trader_index: trader }, Buffer.concat([uintLE(BigInt(ids.length), 4),
      ...ids.map(id => uintLE(id, 4)), uintLE(BigInt(places.length), 4), ...places]))]);
  while (cancels.length + 2 > actions) await sendBatch(cancels.splice(0, actions), []);
  return sendBatch(cancels, [place(true, target.bid), place(false, target.ask)]);
}

export class NativeKeeper {
  private nextTrader = 1n;
  private quotedEpoch: bigint | undefined;
  constructor(readonly chain: DexChain, readonly keeper: Keypair, readonly maker: Keypair, readonly monitor?: Keypair) {}

  private async liquidation(s: EngineState) {
    const c = this.chain, owner = this.keeper.publicKey, slot = await view(c, owner, s, 'view_liquidation_slot_budget');
    const cap = slot.readBigUInt64LE(0), remaining = slot.readBigUInt64LE(8);
    if (s.work !== 0 || cap === 0n || remaining === 0n || !s.participants) return null;
    const scan = envUint('LIQ_SCAN', '32');
    if (this.nextTrader > s.participants) this.nextTrader = 1n;
    for (let n = 0n; n < scan && n < s.participants; n++) {
      const id = this.nextTrader;
      const ix = c.ix('engine', 'liquidate', { ...s.keys, keeper: owner,
        keeper_ledger: pda(c.engineId, 'keeper', c.engine.toBuffer(), owner.toBuffer()) },
      Buffer.concat([uintLE(id, 4), uintLE(cap, 8), uintLE(3n, 2), uintLE(0n, 4)])); // approved CP06 max_examinations
      const sim = await c.simulate(owner, ix);
      if (!sim.err && sim.returnData?.programId === c.engineId.toBase58()) {
        const data = Buffer.from(sim.returnData.data[0], 'base64');
        if (data.length === 18 && ((data[0] === 3 && data[1] === 2) || data.readBigUInt64LE(2) > 0n || data.readBigUInt64LE(10) > 0n))
          return c.send(this.keeper, [ix]);
      }
      this.nextTrader = id === s.participants ? 1n : id + 1n;
    }
    return null;
  }

  async pass(crank: () => Promise<string[]>) {
    try { return await this.runPass(crank); }
    catch (error) {
      if (!(error instanceof NativeOperationStopped)) throw error;
      const { id, signature, status, outcome } = error.record;
      return { operation: { id, signature, status, outcome } };
    }
  }

  private async runPass(crank: () => Promise<string[]>) {
    const c = this.chain, owner = this.keeper.publicKey;
    // getBalance returns a JSON u64. Node 24 exposes the original integer token to the
    // reviver even above 2^53, where web3's legacy numeric balance can lose lamports.
    const response = await fetch(c.rpc.rpcEndpoint, { method: 'POST', headers: { 'Content-Type': 'application/json' },
      signal: AbortSignal.timeout(15000), body: JSON.stringify({ jsonrpc: '2.0', id: 1, method: 'getBalance', params: [owner.toBase58(), { commitment: 'confirmed' }] }) });
    if (!response.ok) throw new Error('Keeper balance unavailable');
    const rpc = JSON.parse(await response.text(), (key: string, value: unknown, context?: { source?: string }) =>
      key === 'value' && context?.source && /^\d+$/.test(context.source) ? BigInt(context.source) : value);
    const balance: unknown = rpc.result?.value;
    if (typeof balance !== 'bigint') throw new Error('Keeper balance unavailable');
    if (!balance || balance < envUint('MIN_KEEPER_LAMPORTS', '0')) throw new Error('KEEPER_BALANCE_TOO_LOW');
    let s = await c.engineState();
    const now = await c.now(), progress: Record<string, unknown> = {};
    const attempt = async (name: string, action: () => Promise<unknown>) => {
      try { progress[name] = await action(); }
      catch (error) {
        if (error instanceof Error && /IDENTITY/.test(error.message)) throw error;
        progress[name] = { error: error instanceof Error ? error.message : String(error) };
      }
    };
    await attempt('crank', crank);
    if (s.halted || now >= s.scheduledT) return { ...progress, marketClosed: true };
    if ((s.work === 0 && now >= s.epochEnd) || s.work === 1) {
      const txs: string[] = [];
      do {
        const ix = c.ix('engine', 'roll_pages', s.keys, Buffer.concat([uintLE(s.epoch, 8), uintLE(BigInt(s.work), 1),
          uintLE(s.cursor, 8), uintLE(1n, 1)]));
        txs.push(await c.send(this.keeper, [ix]));
        s = await c.engineState();
      } while (s.work === 1);
      progress.rollover = txs;
    }
    if (s.pricingMode === 0) {
      const activate = c.ix('engine', 'activate_pricing', s.keys);
      if (!(await c.simulate(owner, activate)).err) progress.activate = await c.send(this.keeper, [activate]);
    }
    if (process.env.LIQUIDATE !== '0') await attempt('liquidation', () => this.liquidation(s));
    await attempt('breaker', () => breaker(c, this.keeper, this.monitor));
    await attempt('quotes', async () => {
      const result = await quotes(c, this.maker, this.quotedEpoch !== s.orderEpoch);
      if (result !== 'index unavailable or market closed') this.quotedEpoch = s.orderEpoch;
      return result;
    });
    progress.sample = await c.send(this.keeper, [c.ix('engine', 'sample_perp', s.keys)]);
    return progress;
  }
}
