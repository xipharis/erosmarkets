import { getBytesDecoder, getProgramDerivedAddress, type Address, type Decoder, type ReadonlyUint8Array } from '@solana/kit'
import type { SolanaChain } from '@eros/chain/solana'
import type { SolanaRpc } from '@eros/solana-tx'
import * as oracle from '@eros/solana-clients/oracle'
import { hexToBytes, type Hex } from 'viem'
import { decodeRegistryListing } from './solana-listing.js'

export const bytesToHex = (bytes: ReadonlyUint8Array): Hex => `0x${Buffer.from(bytes).toString('hex')}`
export const oracleProgram = oracle.EROS_ORACLE_PROGRAM_ADDRESS
export const pda = async (programAddress: Address, ...seeds: (string | ReadonlyUint8Array)[]) =>
  (await getProgramDerivedAddress({ programAddress, seeds }))[0]
export const u32 = (n: number) => { const out = new Uint8Array(4); new DataView(out.buffer).setUint32(0, n, true); return out }
export const marketBytes = (id: Hex) => { if (!/^0x[0-9a-fA-F]{64}$/.test(id)) throw new Error('Invalid market identifier'); return hexToBytes(id) }

export class SolanaRegistry {
  constructor(readonly chain: SolanaChain, readonly rpc: SolanaRpc) {}
  async account<T extends { discriminator: ReadonlyUint8Array }>(address: Address, decoder: Decoder<T>, discriminator: ReadonlyUint8Array, owner: Address = oracleProgram) {
    const { data } = await this.chain.reads({ address, decoder, expectedOwner: owner })
    if (!Buffer.from(data.discriminator).equals(Buffer.from(discriminator))) throw new Error('Solana account discriminator mismatch')
    return data
  }
  async config() { return this.account((await oracle.findConfigPda())[0], oracle.getOracleConfigDecoder(), oracle.ORACLE_CONFIG_DISCRIMINATOR) }
  async core(id: Hex) {
    const data = await this.account((await oracle.findCorePda({ marketId: marketBytes(id) }))[0], oracle.getMarketCoreDecoder(), oracle.MARKET_CORE_DISCRIMINATOR)
    if (bytesToHex(data.marketId) !== id.toLowerCase()) throw new Error('Registry market mismatch')
    return data
  }
  async resolution(id: Hex) {
    const data = await this.account((await oracle.findResolutionPda({ marketId: marketBytes(id) }))[0], oracle.getResolutionDecoder(), oracle.RESOLUTION_DISCRIMINATOR)
    if (bytesToHex(data.marketId) !== id.toLowerCase()) throw new Error('Resolution market mismatch')
    return data
  }
  async trustSet(id: number) {
    const data = await this.account(await pda(oracleProgram, 'trust_set', u32(id)), oracle.getTrustSetDecoder(), oracle.TRUST_SET_DISCRIMINATOR)
    if (data.id !== id) throw new Error('Trust set identity mismatch')
    return data
  }
  async now() {
    const value = await this.rpc.getBlockTime(await this.rpc.getSlot({ commitment: 'finalized' }).send()).send()
    if (value === null || value < 0n) throw new Error('Finalized Solana clock is unavailable')
    return value
  }
  async text(id: Hex) {
    const core = await this.core(id)
    const address = (await oracle.findTextPda({ marketId: marketBytes(id) }))[0]
    const { data: bytes } = await this.chain.reads({ address, decoder: getBytesDecoder(), expectedOwner: oracleProgram })
    return decodeRegistryListing(id, core, bytes)
  }

  async job(id: Hex) {
    const [core, r, text] = await Promise.all([this.core(id), this.resolution(id), this.text(id)])
    return { state: r.state, requestCount: r.requestCount, requestedAt: r.lastRequestAt, specHash: bytesToHex(core.specHash), feed: text.feed, allowList: text.allowList }
  }
  async panelAccounts(id: Hex, trustSetId: number) {
    const [core, r, config] = await Promise.all([this.core(id), this.resolution(id), this.config()])
    return { config: (await oracle.findConfigPda())[0], core: (await oracle.findCorePda({ marketId: marketBytes(id) }))[0],
      resolution: (await oracle.findResolutionPda({ marketId: marketBytes(id) }))[0], trustSet: await pda(oracleProgram, 'trust_set', u32(trustSetId)),
      category: (await oracle.findCategoryPda({ categoryId: core.ai.categoryId }))[0], globals: await pda(oracleProgram, 'globals', u32(r.haltedAt === 0n ? config.globalsVersion : r.globalsVersion)),
      eventAuthority: await pda(oracleProgram, '__event_authority') }
  }
}
