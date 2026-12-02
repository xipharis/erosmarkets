import { createHash } from 'node:crypto'
import { createSolanaRpc, getAddressEncoder, getBase64EncodedWireTransaction, getBase64Encoder, getProgramDerivedAddress, getU32Encoder, type Address,
  type AddressesByLookupTableAddress, type Decoder, type Instruction, type ReadonlyUint8Array, type TransactionSigner } from '@solana/kit'
import { assertLocalSolanaWrites, createSolanaChain } from '@eros/chain/solana'
import type { SolanaTxService } from '@eros/solana-tx'
import * as engine from '@eros/solana-clients/engine'
import * as oracle from '@eros/solana-clients/oracle'
import { decodeEngineListing, decodeEngineServiceState } from '@eros/solana-clients/layouts'
import { SolanaTransactionError } from '@eros/solana-clients/errors'

export const bytesHex = (bytes: ReadonlyUint8Array) => `0x${Buffer.from(bytes).toString('hex')}` as const
export const stateHash = (bytes: ReadonlyUint8Array) => `0x${createHash('sha256').update(Uint8Array.from(bytes)).digest('hex')}` as const
export const pda = async (programAddress: Address, ...seeds: (string | Uint8Array)[]) =>
  (await getProgramDerivedAddress({ programAddress, seeds }))[0]
export const keyBytes = (key: Address) => Uint8Array.from(getAddressEncoder().encode(key))
export const u32 = (value: number) => Uint8Array.from(getU32Encoder().encode(value))

/** Chain I/O only. Program IDs, account shapes and return values come from CP09. */
export class SolanaMarketChain {
  readonly rpc
  readonly chain
  readonly id: Uint8Array
  private constructor(readonly options: { rpcUrl: string; genesisHash: string; marketId: Uint8Array;
    signer: TransactionSigner; tx: SolanaTxService; lookupTables?: AddressesByLookupTableAddress }, readonly market: Address) {
    this.rpc = createSolanaRpc(options.rpcUrl)
    this.chain = createSolanaChain({ rpcUrl: options.rpcUrl, signer: options.signer, commitment: 'finalized' })
    this.id = options.marketId
  }

  static async connect(options: SolanaMarketChain['options']) {
    assertLocalSolanaWrites(options.rpcUrl, options.genesisHash)
    if (options.marketId.length !== 32) throw new Error('Invalid market id')
    const market = await pda(engine.EROS_ENGINE_PROGRAM_ADDRESS, 'market', options.marketId)
    const result = new SolanaMarketChain(options, market)
    if (await result.rpc.getGenesisHash().send() !== options.genesisHash) throw new Error('SOLANA_GENESIS_MISMATCH')
    await result.snapshot()
    return result
  }

  async account<T extends { discriminator: ReadonlyUint8Array }>(key: Address, decoder: Decoder<T>,
    discriminator: ReadonlyUint8Array, owner: Address) {
    const result = await this.chain.reads({ address: key, decoder, expectedOwner: owner })
    if (!Buffer.from(result.data.discriminator).equals(Buffer.from(discriminator))) throw new Error('SOLANA_ACCOUNT_DISCRIMINATOR_MISMATCH')
    return result
  }

  async snapshot() {
    const { data, slot } = await this.account(this.market, engine.getMarketAccountDecoder(), engine.MARKET_ACCOUNT_DISCRIMINATOR,
      engine.EROS_ENGINE_PROGRAM_ADDRESS)
    const listing = decodeEngineListing(data.engine)
    if (data.status !== 1 || !Buffer.from(data.marketId).equals(Buffer.from(this.id))
      || !Buffer.from(listing.marketId).equals(Buffer.from(this.id))) throw new Error('SOLANA_MARKET_IDENTITY_MISMATCH')
    const core = { market: this.market, traders: data.traders, observations: data.observations, reserve: data.reserve }
    const event = { eventAuthority: await pda(engine.EROS_ENGINE_PROGRAM_ADDRESS, '__event_authority'),
      program: engine.EROS_ENGINE_PROGRAM_ADDRESS }
    return { data, slot, listing, service: decodeEngineServiceState(data.engine), core,
      write: { ...core, ...event }, version: stateHash(data.engine) }
  }

  async view<T>(instruction: Instruction, decoder: Decoder<T>) {
    return (await this.chain.reads({ instruction, decoder })).data
  }

  async simulate(instruction: Instruction) {
    const built = await this.chain.buildSimulationTx({ instructions: [instruction], computeUnitLimit: 1_400_000,
      lookupTables: this.options.lookupTables })
    const result = await this.rpc.simulateTransaction(getBase64EncodedWireTransaction(built.transaction), {
      encoding: 'base64', commitment: 'finalized', sigVerify: false,
    }).send()
    if (result.value.err) throw new SolanaTransactionError({ error: result.value.err,
      logs: result.value.logs ?? [], programAddresses: built.instructions.map(ix => ix.programAddress) })
    const returned = result.value.returnData
    if (returned && returned.programId !== instruction.programAddress) throw new Error('SOLANA_RETURN_PROGRAM_MISMATCH')
    return returned ? Buffer.from(getBase64Encoder().encode(returned.data[0])) : Buffer.alloc(0)
  }

  async now() {
    const slot = await this.rpc.getSlot({ commitment: 'finalized' }).send()
    const now = await this.rpc.getBlockTime(slot).send()
    if (now === null || now < 0n) throw new Error('SOLANA_CLOCK_UNAVAILABLE')
    return now
  }

  async oracleCore() {
    const key = await pda(oracle.EROS_ORACLE_PROGRAM_ADDRESS, 'market_core', this.id)
    const core = (await this.account(key, oracle.getMarketCoreDecoder(), oracle.MARKET_CORE_DISCRIMINATOR,
      oracle.EROS_ORACLE_PROGRAM_ADDRESS)).data
    if (core.engine !== this.market || core.engineProgram !== engine.EROS_ENGINE_PROGRAM_ADDRESS
      || !Buffer.from(core.marketId).equals(Buffer.from(this.id))) throw new Error('SOLANA_REGISTRY_BINDING_MISMATCH')
    return { key, core }
  }

  async trader(owner: Address) {
    const traderIndex = await pda(engine.EROS_ENGINE_PROGRAM_ADDRESS, 'trader', keyBytes(this.market), keyBytes(owner))
    const row = (await this.account(traderIndex, engine.getTraderIndexDecoder(), engine.TRADER_INDEX_DISCRIMINATOR,
      engine.EROS_ENGINE_PROGRAM_ADDRESS)).data
    if (row.market !== this.market || row.owner !== owner || row.id === 0) throw new Error('SOLANA_TRADER_IDENTITY_MISMATCH')
    return { traderIndex, id: row.id }
  }
}

export type SolanaMarketSnapshot = Awaited<ReturnType<SolanaMarketChain['snapshot']>>
