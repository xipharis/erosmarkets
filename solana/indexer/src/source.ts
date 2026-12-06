// The indexer's chain source (CP11 task 1 "using ProgramEventScanner", task 3, task 4). Every round:
//  - reads the finalized and confirmed slots, finalized first;
//  - runs CP10's ProgramEventScanner over eros-engine, eros-oracle and eros-venue (finalized pages, durable cursors
//    from the manifest's deploy slots); each delivered transaction is staged durably before the scanner may advance;
//  - finds the confirmed tail after the finalized slot with getSignaturesForAddress at `confirmed`;
//  - positions every transaction in its block with getBlock (signature order) and decodes it.
// The manifest is parsed and verified against chain state before anything is read (as CP10's services do).
import { address, createNoopSigner, createSolanaRpc, getAddressEncoder, getProgramDerivedAddress, type Address, type Signature } from '@solana/kit'
import { createSolanaChain } from '@eros/chain/solana'
import { ProgramEventScanner, SolanaTxJournal } from '@eros/solana-tx'
import { parseSolanaManifest, verifySolanaManifest, type ManifestTrust, type SolanaManifest } from '@eros/solana-clients/manifest'
import { EROS_ENGINE_PROGRAM_ADDRESS, getGlobalDecoder } from '@eros/solana-clients/engine'
import { EROS_ORACLE_PROGRAM_ADDRESS } from '@eros/solana-clients/oracle'
import { EROS_VENUE_PROGRAM_ADDRESS, getVenueConfigDecoder } from '@eros/solana-clients/venue'
import { decodeTransaction, type DecodedTransaction, type RawTransaction } from './decode.ts'
import type { Env } from './handlers/util.ts'
import type { Projector, Round } from './projector.ts'

/** The scanner journal needs a payer identity and a positive budget; the indexer never signs, so neither is usable. */
const READ_ONLY = address('11111111111111111111111111111111')
const READ_ONLY_BUDGET = { computeUnitMarginBps: 0n, maxPriorityFeeMicroLamports: 0n, maxFeeLamports: 1n, totalFeeLamports: 1n, maxTransactions: 1n, minBalanceLamports: 0n }
export const CONSUMER = 'cp11-indexer'
/** How long a restarted indexer waits for a crashed worker's journal lease (CP10: 30 s) to expire, and how often it checks. */
const LEASE_WAIT_MS = 45_000, LEASE_POLL_MS = 1_000
/** History reads in flight during a back-fill (receipts ahead of delivery, blocks per round). The RPC router's own gate
 * (ROUTER_HISTORY_CONCURRENCY) bounds what reaches the provider. */
const FETCH_CONCURRENCY = (() => {
  const n = Number(process.env.INDEXER_FETCH_CONCURRENCY ?? 8)
  if (!Number.isSafeInteger(n) || n < 1 || n > 64) throw new Error('INDEXER_FETCH_CONCURRENCY must be 1..64')
  return n
})()

const json = (v: unknown) => JSON.stringify(v, (_, x) => (typeof x === 'bigint' ? x.toString() : x))

/** `startSlot`: as in `ChainOnlyConfig`, only for a private validator that no longer has the history before it;
 *  it must be at or after the deployment and is refused while older history is still available. */
export type SourceConfig = { rpcUrl: string; manifest: unknown; trusted: ManifestTrust; journalPath: string; chainId: number; startSlot?: number }

/**
 * An engine-only deployment (no oracle, so no CP09 manifest), as the CP06 scenarios deploy: every value still comes
 * from chain state — the collateral mint from the engine's Global, the vault from its PDA, the start slot from the
 * engine's ProgramData deployment slot — or, after a private validator's clock warp discarded older history, from
 * the first available block (`startSlot`), with every earlier transaction already applied.
 */
export type ChainOnlyConfig = { rpcUrl: string; journalPath: string; chainId: number; startSlot?: number }

async function pdaOf(program: string, ...seeds: string[]): Promise<Address> {
  const [key] = await getProgramDerivedAddress({ programAddress: address(program), seeds })
  return key
}

export class ChainSource {
  private constructor(
    readonly rpc: ReturnType<typeof createSolanaRpc>,
    readonly manifest: SolanaManifest,
    readonly env: Env,
    private readonly journal: SolanaTxJournal,
    private readonly scanners: ProgramEventScanner[],
    private readonly programs: string[],
  ) {}

  /** Every check `open` makes before it touches the journal: the manifest, its trust, the RPC's genesis, the
   *  generated program ids, the venue config and `startSlot`. Read-only. */
  static async verify(config: SourceConfig) {
    const manifest = parseSolanaManifest(config.manifest)
    const rpc = createSolanaRpc(config.rpcUrl)
    if ((await rpc.getGenesisHash().send()) !== manifest.genesisHash) throw new Error('indexer: RPC genesis does not match the manifest')
    await verifySolanaManifest(manifest, { rpc, trusted: config.trusted })
    const want = { engine: EROS_ENGINE_PROGRAM_ADDRESS, oracle: EROS_ORACLE_PROGRAM_ADDRESS, venue: EROS_VENUE_PROGRAM_ADDRESS }
    for (const [k, v] of Object.entries(want)) {
      if (manifest.programs[k as keyof typeof want].address !== v) throw new Error(`indexer: manifest ${k} program is not the generated client's`)
    }
    const venueInfo = await rpc.getAccountInfo(address(manifest.pdas.venue), { encoding: 'base64', commitment: 'finalized' }).send()
    if (!venueInfo.value || venueInfo.value.owner !== EROS_VENUE_PROGRAM_ADDRESS) throw new Error('indexer: venue config missing')
    const bondMint = getVenueConfigDecoder().decode(Buffer.from(venueInfo.value.data[0], 'base64')).bondMint
    const env: Env = {
      chainId: config.chainId, programs: want, collateralVault: manifest.pdas.collateralVault, bondMint, collateralMint: manifest.mints.collateral.address,
    }
    const start = config.startSlot
    if (start !== undefined) {
      const deployed = Math.max(...(['engine', 'oracle', 'venue'] as const).map((k) => Number(manifest.programs[k].deploySlot)))
      const first = Number(await rpc.getFirstAvailableBlock().send())
      if (!Number.isSafeInteger(start) || start < deployed) throw new Error('indexer: --start-slot is before the deployment')
      if (start !== first) throw new Error(`indexer: --start-slot must be the first available block (${first}); older history would be skipped`)
    }
    return { manifest, rpc, env, want, start }
  }

  static async open(config: SourceConfig): Promise<ChainSource> {
    const { manifest, rpc, env, want, start } = await ChainSource.verify(config)
    const chain = createSolanaChain({ rpcUrl: config.rpcUrl, signer: createNoopSigner(READ_ONLY), commitment: 'finalized' })
    const journal = new SolanaTxJournal({ path: config.journalPath, identity: { genesisHash: manifest.genesisHash, role: CONSUMER, payer: READ_ONLY }, budget: READ_ONLY_BUDGET })
    const programs = [want.engine, want.oracle, want.venue]
    const scanners = programs.map((p, i) => new ProgramEventScanner({
      rpc, chain, journal, programAddress: address(p), consumer: CONSUMER, fetchConcurrency: FETCH_CONCURRENCY,
      startSlot: BigInt(start ?? manifest.programs[(['engine', 'oracle', 'venue'] as const)[i]!].deploySlot),
    }))
    return new ChainSource(rpc, start === undefined ? manifest : { ...manifest, deploySlot: String(start) } as SolanaManifest, env, journal, scanners, programs)
  }

  static async openChainOnly(config: ChainOnlyConfig): Promise<ChainSource> {
    const rpc = createSolanaRpc(config.rpcUrl)
    const genesisHash = await rpc.getGenesisHash().send()
    const engine = EROS_ENGINE_PROGRAM_ADDRESS
    const globalKey = await pdaOf(engine, 'global')
    const g = await rpc.getAccountInfo(globalKey, { encoding: 'base64', commitment: 'finalized' }).send()
    if (!g.value || g.value.owner !== engine) throw new Error('indexer: engine Global is not initialized')
    const mint = getGlobalDecoder().decode(Buffer.from(g.value.data[0], 'base64')).mint
    // The upgradeable loader's ProgramData PDA of the engine program; its deployment slot is at bytes 4..12.
    const [pd] = await getProgramDerivedAddress({ programAddress: address('BPFLoaderUpgradeab1e11111111111111111111111'), seeds: [getAddressEncoder().encode(address(engine))] })
    const pdInfo = await rpc.getAccountInfo(pd, { encoding: 'base64', commitment: 'finalized' }).send()
    if (!pdInfo.value) throw new Error('indexer: engine ProgramData missing')
    const deploySlot = Number(Buffer.from(pdInfo.value.data[0], 'base64').readBigUInt64LE(4))
    const startSlot = config.startSlot ?? deploySlot
    const programs = { engine, oracle: EROS_ORACLE_PROGRAM_ADDRESS, venue: EROS_VENUE_PROGRAM_ADDRESS }
    const env: Env = { chainId: config.chainId, programs, collateralVault: await pdaOf(engine, 'collateral_vault'), bondMint: mint, collateralMint: mint }
    const manifest = { genesisHash, deploySlot: String(deploySlot) } as unknown as SolanaManifest
    const chain = createSolanaChain({ rpcUrl: config.rpcUrl, signer: createNoopSigner(READ_ONLY), commitment: 'finalized' })
    const journal = new SolanaTxJournal({ path: config.journalPath, identity: { genesisHash, role: CONSUMER, payer: READ_ONLY }, budget: READ_ONLY_BUDGET })
    const list = [programs.engine, programs.oracle, programs.venue]
    const scanners = list.map((p) => new ProgramEventScanner({ rpc, chain, journal, programAddress: address(p), consumer: CONSUMER, startSlot: BigInt(startSlot),
      fetchConcurrency: FETCH_CONCURRENCY }))
    return new ChainSource(rpc, manifest, env, journal, scanners, list)
  }

  close() { this.journal.close() }

  /** Transaction positions within a block (getBlock signature order) at a commitment. */
  private async positions(slot: number, commitment: 'confirmed' | 'finalized'): Promise<Map<string, number> | undefined> {
    const block = await this.rpc.getBlock(BigInt(slot), { commitment, transactionDetails: 'signatures', rewards: false, maxSupportedTransactionVersion: 0 }).send()
    if (!block) return undefined
    return new Map((block.signatures ?? []).map((s, i) => [String(s), i]))
  }

  private async decodeAll(raws: { signature: string; slot: number; raw: RawTransaction }[], commitment: 'confirmed' | 'finalized'): Promise<DecodedTransaction[]> {
    const out: DecodedTransaction[] = []
    // Each distinct slot's block is read once, FETCH_CONCURRENCY at a time; decoding below stays in order.
    const bySlot = new Map<number, Map<string, number> | undefined>()
    const slots = [...new Set(raws.map((r) => r.slot))]
    for (let i = 0; i < slots.length; i += FETCH_CONCURRENCY) {
      const batch = slots.slice(i, i + FETCH_CONCURRENCY)
      const blocks = await Promise.all(batch.map((slot) => this.positions(slot, commitment)))
      batch.forEach((slot, j) => bySlot.set(slot, blocks[j]))
    }
    for (const r of raws) {
      const pos = bySlot.get(r.slot)?.get(r.signature)
      if (pos === undefined) {
        if (commitment === 'finalized') throw new Error(`indexer: finalized transaction ${r.signature} is not in its block`)
        continue // the confirmed slot was dropped meanwhile; the next round will not see it either
      }
      out.push(await decodeTransaction(r.raw, pos, this.env.collateralMint))
    }
    return out
  }

  /** One round's input for the projector. Finalized transactions are staged durably inside the scanner callbacks. */
  async collect(projector: Projector): Promise<Round> {
    const finalizedSlot = Number(await this.rpc.getSlot({ commitment: 'finalized' }).send())
    for (const scanner of this.scanners) {
      // After a crash (even SIGKILL) the dead worker's journal lease stays until it expires (CP10 fencing, 30 s);
      // a restarted indexer waits it out rather than failing. Anything else is an error.
      for (let waited = 0; ; waited += LEASE_POLL_MS) {
        try {
          await scanner.scan(async (delivery) => {
            if ((delivery.receipt.raw as RawTransaction).meta?.err) return
            await projector.stage(delivery.signature, Number(delivery.slot), json(delivery.receipt.raw))
          })
          break
        } catch (e) {
          if (!/already has an active worker/.test(String(e)) || waited >= LEASE_WAIT_MS) throw e
          await new Promise((ok) => setTimeout(ok, LEASE_POLL_MS))
        }
      }
    }
    const staged = await projector.staged(finalizedSlot)
    const finalized = await this.decodeAll(staged.map((s) => ({ ...s, raw: JSON.parse(s.raw) as RawTransaction })), 'finalized')
    // The confirmed tail: signatures newer than the finalized slot, at `confirmed`.
    const headSlot = Math.max(finalizedSlot, Number(await this.rpc.getSlot({ commitment: 'confirmed' }).send()))
    const tail = new Map<string, number>()
    for (const program of this.programs) {
      let before: Signature | undefined
      for (;;) {
        const page = await this.rpc.getSignaturesForAddress(address(program), { commitment: 'confirmed', limit: 1000, ...(before ? { before } : {}) }).send()
        let done = page.length < 1000
        for (const s of page) {
          if (Number(s.slot) <= finalizedSlot) { done = true; break }
          if (!s.err) tail.set(s.signature, Number(s.slot))
        }
        if (done || page.length === 0) break
        before = page[page.length - 1]!.signature
      }
    }
    const raws: { signature: string; slot: number; raw: RawTransaction }[] = []
    for (const [signature, slot] of tail) {
      const raw = await this.rpc.getTransaction(signature as Signature, { commitment: 'confirmed', encoding: 'json', maxSupportedTransactionVersion: 0 }).send()
      if (raw && !raw.meta?.err) raws.push({ signature, slot, raw: raw as unknown as RawTransaction })
    }
    const tentative = await this.decodeAll(raws, 'confirmed')
    return { finalized, tentative, finalizedSlot, headSlot, ready: true }
  }
}
