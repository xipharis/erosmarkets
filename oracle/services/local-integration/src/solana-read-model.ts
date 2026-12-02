import { address, getAddressEncoder, getI256Decoder, getU256Decoder, type Address } from '@solana/kit'
import { ProgramEventScanner } from '@eros/solana-tx'
import { join } from 'node:path'
import * as engine from '@eros/solana-clients/engine'
import { SolanaMarketChain } from '../../market-ops/src/solana-chain.js'
import type { openSolanaService } from './solana-runtime.js'
import { bytesToHex, oracleProgram, pda } from './solana-registry.js'
import { SolanaServiceStore } from './solana-store.js'

type RawEvent = { id: string; signature: string; slot: string; programAddress: string; name: string; data: unknown }
const publicValue = (value: unknown): unknown => value instanceof Uint8Array ? bytesToHex(value) : typeof value === 'bigint' ? String(value)
  : Array.isArray(value) ? value.map(publicValue) : value && typeof value === 'object' ? Object.fromEntries(Object.entries(value).map(([key, item]) => [key, publicValue(item)])) : value
const words = (values: bigint[]) => values.reduce((total, value, i) => total + (value << (64n * BigInt(i))), 0n)

/** CP09 views and W3's account binding checks, with EVM read-model units and unavailable-price semantics. */
export class SolanaLocalReadModel {
  private readonly log: SolanaServiceStore<RawEvent>
  private scanning: Promise<bigint> | undefined
  constructor(readonly service: Awaited<ReturnType<typeof openSolanaService>>) { this.log = new SolanaServiceStore(join(service.dir, 'events.json'), service.scope) }
  async events(after?: string) {
    const scanning = this.scanning ??= (async () => {
      const cutoff = await this.service.rpc.getSlot({ commitment: 'finalized' }).send()
      for (const [name, programAddress] of [['oracle', oracleProgram], ['engine', engine.EROS_ENGINE_PROGRAM_ADDRESS]] as const) {
        const scanner = new ProgramEventScanner({ rpc: this.service.rpc, chain: this.service.chain, journal: this.service.journal, programAddress,
          consumer: `local-read-${name}`, startSlot: BigInt(this.service.manifest.programs[name].deploySlot) })
        await scanner.scan(async delivery => {
          for (const event of delivery.events) if (event.event.programAddress === programAddress && !this.log.get(event.id)) {
            this.log.set(event.id, { id: event.id, signature: delivery.signature, slot: String(delivery.slot), ...event.event, data: publicValue(event.event.data) })
          }
        })
      }
      return cutoff
    })().finally(() => { this.scanning = undefined })
    const cutoff = await scanning
    const records = this.log.entries().map(([, value]) => value).filter(row => BigInt(row.slot) <= cutoff)
      .sort((a, b) => BigInt(a.slot) < BigInt(b.slot) ? -1 : BigInt(a.slot) > BigInt(b.slot) ? 1 : a.id.localeCompare(b.id))
    const index = after ? records.findIndex(row => row.id === after) : -1
    if (after && index < 0) throw new Error('Unknown finalized event cursor')
    // Retain the existing local read API's 10,000-record maximum; continuation is an event identity.
    const page = records.slice(index + 1, index + 10_001)
    return { records: page, nextCursor: page.at(-1)?.id ?? after ?? null, hasMore: index + 1 + page.length < records.length,
      semantics: 'finalized raw activity; same-slot transaction ordering is not an accounting projection' }
  }
  async snapshot(owners: readonly Address[] = []) {
    if (owners.length > 16) throw new Error('OWNER_LIMIT_16')
    const { service: s } = this
    const firstSlot = await s.rpc.getSlot({ commitment: 'finalized' }).send()
    const markets = []
    const u = getU256Decoder().decode, i = getI256Decoder().decode
    for (const manifest of s.manifest.markets) {
      const chain = await SolanaMarketChain.connect({ rpcUrl: s.config.rpcUrl, genesisHash: s.manifest.genesisHash,
        marketId: Uint8Array.from(Buffer.from(manifest.marketId, 'hex')), signer: s.signer, tx: s.tx })
      const before = await chain.snapshot()
      if (chain.market !== manifest.engine || bytesToHex(before.listing.marketId) !== `0x${manifest.marketId}`) throw new Error('Local read manifest market mismatch')
      const [risk, settlement, book, core, resolution] = await Promise.all([
        chain.view(engine.getViewMarketRiskInstruction(before.core), engine.getMarketRiskViewDecoder()),
        chain.view(engine.getViewSettlementStatusInstruction(before.core), engine.getSettlementViewDecoder()),
        chain.view(engine.getViewBookDepthInstruction({ ...before.core, book: before.data.book }), engine.getViewBookDepthReturnDecoder()),
        s.registry.core(`0x${manifest.marketId}`), s.registry.resolution(`0x${manifest.marketId}`),
      ])
      const accounts = []
      for (const owner of [...new Set(owners)]) {
        const vaultKey = (await engine.findVaultAccountPda({ owner }))[0]
        const vaultExists = (await s.rpc.getAccountInfo(vaultKey, { encoding: 'base64', commitment: 'finalized' }).send()).value !== null
        const vault = vaultExists ? await s.registry.account(vaultKey, engine.getVaultAccountDecoder(), engine.VAULT_ACCOUNT_DISCRIMINATOR, engine.EROS_ENGINE_PROGRAM_ADDRESS) : null
        if (vault && vault.owner !== owner) throw new Error('Local read vault owner mismatch')
        const claimAtoms = u(await chain.view(engine.getViewClaimAtomsInstruction({ ...before.core, owner }), engine.getViewClaimAtomsReturnDecoder()))
        const tokens = await s.rpc.getTokenAccountsByOwner(owner, { mint: address(s.manifest.mints.collateral.address) }, { encoding: 'jsonParsed', commitment: 'finalized' }).send()
        const walletAtoms = tokens.value.reduce((sum, item) => sum + BigInt((item.account.data as { parsed: { info: { tokenAmount: { amount: string } } } }).parsed.info.tokenAmount.amount), 0n)
        const money = { freeAtoms: vault ? words(vault.freeAtoms) : 0n, walletAtoms, claimAtoms, claimable: settlement.claimsEnabled && claimAtoms > 0n }
        const traderKey = await pda(engine.EROS_ENGINE_PROGRAM_ADDRESS, 'trader', getAddressEncoder().encode(chain.market), getAddressEncoder().encode(owner))
        if ((await s.rpc.getAccountInfo(traderKey, { encoding: 'base64', commitment: 'finalized' }).send()).value === null) { accounts.push({ owner, trader: 0, ...money, risk: null }); continue }
        const trader = await chain.trader(owner)
        const risk = await chain.view(engine.getViewAccountRiskInstruction({ ...before.core, trader: trader.id }), engine.getAccountRiskViewDecoder())
        accounts.push({ owner, trader: trader.id, ...money, risk: { ...risk, cashQ: i(risk.cashQ), positionLots: i(risk.positionLots), e0Q: i(risk.e0Q), e1Q: i(risk.e1Q),
          markEquityQ: risk.markAvailable ? i(risk.markEquityQ) : null, mmQ: u(risk.mmQ), imQ: u(risk.imQ),
          orders: { ...risk.orders, bidValueQ: u(risk.orders.bidValueQ), askValueQ: u(risk.orders.askValueQ), feeCapQ: u(risk.orders.feeCapQ) } } })
      }
      if ((await chain.snapshot()).version !== before.version) throw new Error('Solana market changed during snapshot; retry')
      markets.push({ marketId: manifest.marketId, engine: chain.market, slot: before.slot, core, resolution, accounts,
        book: { ...book, bidWad: u(book.bidWad), askWad: u(book.askWad), bidDepthLots: u(book.bidDepthLots), askDepthLots: u(book.askDepthLots), fingerprint: bytesToHex(book.fingerprint) },
        risk: { ...risk, indexWad: risk.indexAvailable ? u(risk.indexWad) : null, markWad: risk.markAvailable ? u(risk.markWad) : null, profileHash: bytesToHex(risk.profileHash) },
        settlement: { ...settlement, settlementPriceE18: u(settlement.settlementPriceE18), snapshotId: bytesToHex(settlement.snapshotId),
          totalTraderPayoutAtoms: u(settlement.totalTraderPayoutAtoms), totalDeficitQ: u(settlement.totalDeficitQ) } })
    }
    const vault = await s.registry.account(address(s.manifest.pdas.collateralVault), engine.getCollateralVaultDecoder(), engine.COLLATERAL_VAULT_DISCRIMINATOR, engine.EROS_ENGINE_PROGRAM_ADDRESS)
    const custody = await s.rpc.getTokenAccountBalance(address(s.manifest.pdas.collateralVaultToken), { commitment: 'finalized' }).send()
    return { chain: 'solana', genesisHash: s.manifest.genesisHash, recognizedAtoms: words(vault.recognizedAtoms), custodyAtoms: BigInt(custody.value.amount), firstSlot, lastSlot: await s.rpc.getSlot({ commitment: 'finalized' }).send(),
      consistency: 'finalized reads; engine state checked before and after views', units: { atomsDecimals: 6, qPerAtom: '1000000000000000000', lotsPerClaim: 1000 }, markets }
  }
}
