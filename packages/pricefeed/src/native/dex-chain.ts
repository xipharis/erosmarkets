import { assertLocalSolanaWrites } from '@eros/chain/solana';
import { createHash } from 'node:crypto';
import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { ComputeBudgetProgram, Connection, Keypair, PublicKey, SystemProgram, SYSVAR_INSTRUCTIONS_PUBKEY,
  TransactionInstruction, TransactionMessage, VersionedTransaction, type Signer } from '@solana/web3.js';
import { TOKEN_PROGRAM_ID, getAssociatedTokenAddressSync } from '@solana/spl-token';
import { parseDexManifest, type DexBinding } from './dex-history.js';
import { uintLE } from './dex-observation.js';

type IdlMeta = { name: string; writable?: boolean; signer?: boolean; accounts?: IdlMeta[] };
type IdlIx = { name: string; discriminator: number[]; accounts: IdlMeta[] };
type Idl = { address: string; instructions: IdlIx[]; accounts: { name: string; discriminator: number[] }[] };
type Keys = Record<string, PublicKey>;
export type DexSendPort = (payer: Keypair, instructions: TransactionInstruction[], extra: Signer[]) => Promise<string>;



export function readKeypair(path: string | undefined) {
  if (!path) throw new Error('A Solana keypair file is required');
  const bytes: unknown = JSON.parse(readFileSync(path, 'utf8'));
  if (!Array.isArray(bytes) || bytes.length !== 64 || !bytes.every(n => Number.isInteger(n) && n >= 0 && n <= 255))
    throw new Error('Invalid Solana keypair file');
  return Keypair.fromSecretKey(Uint8Array.from(bytes));
}
export function pda(program: PublicKey, seed: string, ...keys: Buffer[]) {
  return PublicKey.findProgramAddressSync([Buffer.from(seed), ...keys], program)[0];
}
export function largeLE(data: Buffer, offset: number): bigint {
  const bytes = data.subarray(offset, offset + 32);
  if (bytes.length !== 32) throw new Error('TRUNCATED_U256');
  return BigInt('0x' + Buffer.from(bytes).reverse().toString('hex'));
}

export class DexChain {
  private sendPort?: DexSendPort;
  readonly engineId: PublicKey;
  readonly nativeId: PublicKey;
  readonly engine: PublicKey;
  readonly vault: PublicKey;
  readonly registration: PublicKey;
  readonly marketId: Buffer;
  readonly yes: PublicKey;
  readonly no: PublicKey;

  private constructor(readonly rpc: Connection, readonly engineIdl: Idl, readonly nativeIdl: Idl, binding: DexBinding, private readonly writes: boolean) {
    this.engineId = new PublicKey(engineIdl.address);
    this.nativeId = new PublicKey(nativeIdl.address);
    this.marketId = Buffer.from(binding.marketId, 'hex');
    this.vault = pda(this.nativeId, 'outcome_vault', this.marketId);
    this.registration = pda(this.nativeId, 'native_dex_markets', this.marketId);
    this.engine = new PublicKey(binding.engine);
    if (this.vault.toBase58() !== binding.vault || this.registration.toBase58() !== binding.registration ||
        ![pda(this.engineId, 'market', this.marketId), pda(this.nativeId, 'spot_anchor', this.marketId)].some(k => k.equals(this.engine)))
      throw new Error('NATIVE_PDA_IDENTITY_MISMATCH');
    this.yes = pda(this.nativeId, 'yes', this.marketId);
    this.no = pda(this.nativeId, 'no', this.marketId);
  }

  static async connect(engine: string, writes: boolean, root: string) {
    const file = process.env.SOLANA_NATIVE_MANIFEST;
    if (!file) throw new Error('Set SOLANA_NATIVE_MANIFEST to the local deployment binding file');
    const m = parseDexManifest(JSON.parse(readFileSync(file, 'utf8')));
    const binding = m.markets.find(b => b.engine === engine);
    if (!binding) throw new Error('Unknown native Solana engine');
    const url = new URL(process.env.SOLANA_NATIVE_RPC || 'http://127.0.0.1:8899');
    // Devnet writes (CP14, owner 2026-12-06) need EROS_ALLOW_DEVNET_WRITES=1; the shared guard below then checks genesis.
    if (writes && !['localhost', '127.0.0.1', '[::1]'].includes(url.hostname) && process.env.EROS_ALLOW_DEVNET_WRITES !== '1')
      throw new Error('Public network spending requires separate owner approval; CP08 writes use a local validator');
    const rpc = new Connection(url.toString(), 'confirmed');
    const genesis = await rpc.getGenesisHash();
    if (genesis !== m.genesisHash) throw new Error('CLUSTER_IDENTITY_MISMATCH');
    if (writes) assertLocalSolanaWrites(url.toString(), genesis);
    const idl = (name: string): Idl => JSON.parse(readFileSync(resolve(root, 'solana/idl', name + '.json'), 'utf8'));
    return new DexChain(rpc, idl('eros_engine'), idl('eros_native'), binding, writes);
  }

  async account(key: PublicKey, program: 'native' | 'engine', name: string, confirmed = false) {
    const idl = program === 'native' ? this.nativeIdl : this.engineIdl;
    const a = await this.rpc.getAccountInfo(key, confirmed ? 'confirmed' : 'finalized');
    const disc = idl.accounts.find(row => row.name === name)?.discriminator;
    if (!a || a.executable || a.owner.toBase58() !== idl.address || !disc || !a.data.subarray(0, 8).equals(Buffer.from(disc)))
      throw new Error('ACCOUNT_IDENTITY_MISMATCH_' + name);
    return a.data;
  }

  async vaultState(requireBound = true) {
    const v = await this.account(this.vault, 'native', 'OutcomeVault');
    if (v.length !== 403 || !v.subarray(8, 40).equals(this.marketId) || !this.yes.toBuffer().equals(v.subarray(176, 208)) ||
        !this.no.toBuffer().equals(v.subarray(208, 240))) throw new Error('VAULT_IDENTITY_MISMATCH');
    if (requireBound && (!this.engine.toBuffer().equals(v.subarray(240, 272)) ||
        ![this.engineId, this.nativeId].some(id => id.toBuffer().equals(v.subarray(272, 304))))) throw new Error('VAULT_ENGINE_IDENTITY_MISMATCH');
    return { collateral: new PublicKey(v.subarray(72, 104)), rules: v.subarray(104, 136), scheduledT: v.readBigUInt64LE(136) };
  }

  async registered(confirmed = false) {
    const d = await this.account(this.registration, 'native', 'NativeDexMarkets', confirmed);
    if (d.length !== 105 || !d.subarray(8, 40).equals(this.marketId) || d.subarray(40, 72).equals(d.subarray(72, 104)))
      throw new Error('REGISTRATION_IDENTITY_MISMATCH');
    return { yes: new PublicKey(d.subarray(40, 72)), no: new PublicKey(d.subarray(72, 104)) };
  }

  async clusterTag() {
    const g = await this.account(pda(this.engineId, 'global'), 'engine', 'Global');
    // Six public keys and two u8s precede cluster_tag in the Global IDL.
    if (g.length !== 241) throw new Error('BAD_GLOBAL_LENGTH');
    return g.subarray(202, 234);
  }

  async engineState(finalized = false) {
    // The CP05 IDL exposes the frozen repr(C) eros_risk::Market as 9248 bytes. The byte
    // offsets below are from eros-risk/state.rs (AcctState, PriceState, RiskState, ConfigState).
    const d = await this.account(this.engine, 'engine', 'MarketAccount', !finalized);
    if (d.length !== 240 + 9248 || !d.subarray(8, 40).equals(this.marketId) || d[236] !== 1)
      throw new Error('ENGINE_IDENTITY_MISMATCH');
    const m = d.subarray(240), price = m.subarray(1368, 1600), risk = m.subarray(1600, 1832);
    const listing = m.subarray(1832, 1832 + 576);
    const domain = Buffer.from('eros.risk.listing.v1');
    const listingHash = createHash('sha256').update(uintLE(BigInt(domain.length), 8)).update(domain)
      .update(uintLE(BigInt(listing.length), 8)).update(listing).digest();
    if (!listingHash.equals(d.subarray(40, 72)) ||
        !listing.subarray(0, 32).equals(this.marketId) || !price.subarray(0, 32).equals(this.marketId) ||
        !price.subarray(32, 64).equals(listing.subarray(256, 288)) || !price.subarray(128, 192).equals(listing.subarray(288, 352)) ||
        !price.subarray(64, 128).equals(listing.subarray(472, 536)) || price[224] !== 1 || listing[574] !== 0)
      throw new Error('LISTING_IDENTITY_MISMATCH');
    return { keys: { market: this.engine, book: new PublicKey(d.subarray(72, 104)), traders: new PublicKey(d.subarray(104, 136)),
        observations: new PublicKey(d.subarray(136, 168)), reserve: new PublicKey(d.subarray(168, 200)) },
      token: new PublicKey(listing.subarray(32, 64)), monitor: new PublicKey(listing.subarray(128, 160)),
      eventRulesHash: listing.subarray(224, 256), sourceId: price.subarray(32, 64), signer: new PublicKey(price.subarray(128, 160)),
      rulesHash: price.subarray(160, 192), depthNLots: largeLE(price, 64), maxSpreadWad: largeLE(price, 96),
      sequence: price.readBigUInt64LE(192), observedAt: price.readBigUInt64LE(200), scheduledT: listing.readBigUInt64LE(352),
      participants: m.readBigUInt64LE(8), orderEpoch: m.readBigUInt64LE(24), cursor: m.readBigUInt64LE(32),
      epoch: m.readBigUInt64LE(616), epochEnd: m.readBigUInt64LE(632), work: m[792]!, halted: m[794] === 1,
      pricingMode: risk[224]!, movementAt: risk.readBigUInt64LE(40), movementRestricted: risk[226] === 1, monitorRestricted: risk[227] === 1 };
  }

  ix(program: 'native' | 'engine', name: string, supplied: Keys, args: Buffer = Buffer.alloc(0)) {
    const idl = program === 'native' ? this.nativeIdl : this.engineIdl;
    const programId = new PublicKey(idl.address);
    const def = idl.instructions.find(inst => inst.name === name);
    if (!def) throw new Error('Instruction absent from built IDL: ' + name);
    const keys: Keys = { program: programId, event_authority: pda(programId, '__event_authority'),
      system_program: SystemProgram.programId, token_program: TOKEN_PROGRAM_ID, instructions: SYSVAR_INSTRUCTIONS_PUBKEY,
      config: pda(this.nativeId, 'native_config'), vault: this.vault, markets: this.registration, yes: this.yes, no: this.no, ...supplied };
    const flatten = (metas: IdlMeta[]): IdlMeta[] => metas.flatMap(row => row.accounts ? flatten(row.accounts) : [row]);
    return new TransactionInstruction({ programId, keys: flatten(def.accounts).map(row => {
      const pubkey = keys[row.name];
      if (!pubkey) throw new Error('Missing ' + name + ' account ' + row.name);
      return { pubkey, isSigner: !!row.signer, isWritable: !!row.writable };
    }), data: Buffer.concat([Buffer.from(def.discriminator), args]) });
  }

  setIx(action: 'split' | 'merge' | 'redeem', owner: PublicKey, collateral: PublicKey, atoms: bigint, noAtoms?: bigint) {
    const ata = (mint: PublicKey) => getAssociatedTokenAddressSync(mint, owner);
    return this.ix('native', action, { owner, collateral, escrow: pda(this.nativeId, 'outcome_escrow', this.marketId), market: this.engine,
      collateral_from: ata(collateral), collateral_to: ata(collateral), yes_to: ata(this.yes), yes_from: ata(this.yes),
      no_to: ata(this.no), no_from: ata(this.no) }, action === 'redeem' ?
      Buffer.concat([uintLE(atoms, 8), uintLE(noAtoms!, 8)]) : uintLE(atoms, 8));
  }

  async now() {
    const slot = await this.rpc.getSlot('confirmed'), t = await this.rpc.getBlockTime(slot);
    if (t === null || !Number.isSafeInteger(t) || t <= 0) throw new Error('Missing chain clock');
    return BigInt(t);
  }

  private async transaction(payer: PublicKey, instructions: TransactionInstruction[]) {
    const block = await this.rpc.getLatestBlockhash('confirmed');
    const message = new TransactionMessage({ payerKey: payer, recentBlockhash: block.blockhash,
      instructions: [ComputeBudgetProgram.setComputeUnitLimit({ units: 1400000 }), ...instructions] }).compileToV0Message();
    return { tx: new VersionedTransaction(message), block };
  }

  async simulate(payer: PublicKey, ix: TransactionInstruction) {
    const { tx } = await this.transaction(payer, [ix]);
    return (await this.rpc.simulateTransaction(tx, { commitment: 'confirmed', sigVerify: false })).value;
  }

  /** CP10 service loops install their durable sender; explicit CP08 CLI calls keep their transport. */
  setSendPort(port: DexSendPort): void { this.sendPort = port; }

  assertWritable(): void { if (!this.writes) throw new Error('Read-only Solana client'); }

  async send(payer: Keypair, instructions: TransactionInstruction[], extra: Signer[] = []) {
    this.assertWritable();
    if (this.sendPort) return this.sendPort(payer, instructions, extra);
    const { tx, block } = await this.transaction(payer.publicKey, instructions);
    tx.sign([payer, ...extra]);
    const signature = await this.rpc.sendTransaction(tx, { preflightCommitment: 'confirmed' });
    return confirmByPolling(this.rpc, signature, block.lastValidBlockHeight);
  }
}

type StatusRpc = {
  getSignatureStatuses(signatures: string[]): Promise<{ value: ({ err: unknown; confirmationStatus?: string } | null)[] }>;
  getBlockHeight(commitment?: 'confirmed'): Promise<number>;
};

/** Confirm over HTTP only (CP14): web3.js `confirmTransaction` waits on a websocket at the RPC port + 1, which an
 *  HTTP-only endpoint (the devnet RPC router) never serves, so landed transactions were reported expired. Polls the
 *  signature status until confirmed or until the blockhash's last valid height passes, then reads the status once more. */
export async function confirmByPolling(rpc: StatusRpc, signature: string, lastValidBlockHeight: number,
  sleep: (ms: number) => Promise<void> = ms => new Promise(r => setTimeout(r, ms))): Promise<string> {
  const settled = async () => {
    const [status] = (await rpc.getSignatureStatuses([signature])).value;
    if (status?.err) throw new Error('Transaction failed ' + signature + ' ' + JSON.stringify(status.err));
    return status?.confirmationStatus === 'confirmed' || status?.confirmationStatus === 'finalized';
  };
  for (;;) {
    if (await settled()) return signature;
    if (await rpc.getBlockHeight('confirmed') > lastValidBlockHeight) {
      if (await settled()) return signature;
      throw new Error(`Signature ${signature} has expired: block height exceeded.`);
    }
    await sleep(500);
  }
}
export type EngineState = Awaited<ReturnType<DexChain['engineState']>>;
