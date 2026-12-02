import { getU64Encoder, type Address, type Instruction, type ReadonlyUint8Array } from '@solana/kit'
import { findAssociatedTokenPda, TOKEN_PROGRAM_ADDRESS } from '@solana-program/token'
import { bond } from '@eros-oracle/oracle-sdk'
import * as engine from '@eros/solana-clients/engine'
import * as oracle from '@eros/solana-clients/oracle'
import * as venue from '@eros/solana-clients/venue'
import { getOracleGroupDecoder } from '@eros/chain/solana-state'
import { keccak256, toBytes } from 'viem'
import { resolutionPlanner, RState } from './jobs/resolution'
import { enginePlanner, CHUNK } from './jobs/engine'
import type { Job, MarketView } from './types'
import { SolanaTransactionError } from '@eros/solana-clients/errors'
import { bytesHex, pda } from '@eros/solana-tx'
import { keyBytes, stateHash, u32, type SolanaMarketSnapshot, SolanaMarketChain } from '../../market-ops/src/solana-chain'
import { SolanaOpsStore } from '../../market-ops/src/solana-store'
import { SolanaMarketOps } from '../../market-ops/src/solana'

const zero = (bytes: ReadonlyUint8Array) => bytes.every(value => value === 0)

/** The EVM planners remain unchanged. This adapter supplies verified Solana reads
 * and routes each selected action through an independently finalized transaction. */
export class SolanaKeeper {
  readonly operations: SolanaMarketOps
  constructor(readonly market: SolanaMarketChain, readonly store: SolanaOpsStore) {
    this.operations = new SolanaMarketOps(market, store)
  }

  private async context(s: SolanaMarketSnapshot) {
    const c = this.market, program = oracle.EROS_ORACLE_PROGRAM_ADDRESS
    const read = <T extends { discriminator: ReadonlyUint8Array }>(key: Address, decoder: Parameters<typeof c.account<T>>[1],
      disc: ReadonlyUint8Array) => c.account(key, decoder, disc, program).then(value => value.data)
    const { key: coreAddress, core } = await c.oracleCore()
    const resolutionAddress = await pda(program, 'resolution', c.id)
    const resolution = await read(resolutionAddress, oracle.getResolutionDecoder(), oracle.RESOLUTION_DISCRIMINATOR)
    if (!Buffer.from(resolution.marketId).equals(Buffer.from(c.id))) throw new Error('SOLANA_RESOLUTION_BINDING_MISMATCH')
    const config = await read((await oracle.findConfigPda())[0], oracle.getOracleConfigDecoder(), oracle.ORACLE_CONFIG_DISCRIMINATOR)
    const globalsAddress = await pda(program, 'globals', u32(resolution.globalsVersion || config.globalsVersion))
    const globals = await read(globalsAddress, oracle.getGlobalsAccountDecoder(), oracle.GLOBALS_ACCOUNT_DISCRIMINATOR)
    const treasuryAddress = (await oracle.findTreasuryPda())[0]
    const treasuryToken = await pda(program, 'treasury', 'token')
    const groupAddress = core.groupExclusive && !zero(core.groupId) ? await pda(program, 'group', Uint8Array.from(core.groupId)) : coreAddress
    const event = { eventAuthority: await pda(program, '__event_authority'), program }
    const progress = { core: coreAddress, resolution: resolutionAddress, ...event }
    const engineAccounts = { engineGlobal: (await engine.findGlobalPda())[0], engineMarket: c.market,
      engineTraders: s.core.traders, engineObservations: s.core.observations, engineReserve: s.core.reserve,
      engineEventAuthority: s.write.eventAuthority, engineProgram: engine.EROS_ENGINE_PROGRAM_ADDRESS }
    const lifecycle = { ...progress, ...engineAccounts, globals: globalsAddress }
    const assertion = async () => {
      const key = await pda(venue.EROS_VENUE_PROGRAM_ADDRESS, 'assertion', Uint8Array.from(resolution.assertionId))
      const row = (await c.account(key, venue.getAssertionDecoder(), venue.ASSERTION_DISCRIMINATOR, venue.EROS_VENUE_PROGRAM_ADDRESS)).data
      if (!Buffer.from(row.marketId).equals(Buffer.from(c.id)) || !Buffer.from(row.id).equals(Buffer.from(resolution.assertionId)))
        throw new Error('SOLANA_ASSERTION_BINDING_MISMATCH')
      return row
    }
    const settlementStatus = () => c.view(engine.getViewSettlementStatusInstruction(s.core), engine.getViewSettlementStatusReturnDecoder())
    const now = await c.now()
    // Only planner-used fields cross this compatibility boundary. EVM chain IDs,
    // addresses and runtime code hashes are never fabricated or used for signing.
    const view = {
      id: bytesHex(c.id), resolution: { ...resolution, assertionId: bytesHex(resolution.assertionId) },
      stateVersion: stateHash(oracle.getResolutionEncoder().encode(resolution)), now,
      info: { tau: core.tau, hasFeed: core.hasFeed, bufferSecs: BigInt(core.bufferSecs), l1TimeoutSecs: BigInt(core.l1TimeoutSecs),
        l2DeadlineSecs: BigInt(core.l2DeadlineSecs), earlyTtlSecs: BigInt(core.earlyTtlSecs), engine: core.engine,
        groupId: bytesHex(core.groupId), groupExclusive: core.groupExclusive },
      engineIdentity: { kind: 'book-risk' },
      alert: (message: string) => { throw new Error(message) },
      reads: {
        settlementStatus,
        minRequestIntervalSecs: async () => BigInt(globals.globals.minRequestIntervalSecs),
        assertionStatus: async () => {
          const row = await assertion()
          return { exists: true, disputed: !zero(keyBytes(row.disputer)), settled: row.settled, truthful: row.truthful, expiresAt: row.expiresAt }
        },
        // Canonical treasury.rs LEDGER_ASSERTION=0; this is a shared funding ledger,
        // while per-market commitments and caps are enforced by assertProposal.
        assertionLedger: async () => (await read(treasuryAddress, oracle.getTreasuryDecoder(), oracle.TREASURY_DISCRIMINATOR)).ledgers[0],
        bondFor: async () => {
          const cfg = (await c.account(await pda(venue.EROS_VENUE_PROGRAM_ADDRESS, 'venue'), venue.getVenueConfigDecoder(), venue.VENUE_CONFIG_DISCRIMINATOR,
            venue.EROS_VENUE_PROGRAM_ADDRESS)).data
          return bond(resolution.oiHaltLots, core.uma.minBond, core.uma.bondBps, cfg.minimumBond)
        },
        groupFinalYes: async () => {
          const row = (await c.chain.reads({ address: groupAddress, expectedOwner: program, decoder: await getOracleGroupDecoder() })).data
          if (!Buffer.from(row.groupId).equals(Buffer.from(core.groupId)) || !row.exclusive) throw new Error('SOLANA_GROUP_BINDING_MISMATCH')
          return bytesHex(row.finalYes)
        },
      },
    } as unknown as MarketView
    return { view, resolution, config, core, lifecycle, progress, treasuryAddress, treasuryToken, groupAddress, assertion,
      globalsAddress, engineAccounts, event, read }
  }

  private async instruction(job: Job, s: SolanaMarketSnapshot, ctx: Awaited<ReturnType<SolanaKeeper['context']>>): Promise<Instruction> {
    const c = this.market, r = ctx.resolution, program = oracle.EROS_ORACLE_PROGRAM_ADDRESS
    if (job.target === 'Engine') {
      switch (job.functionName) {
        case 'captureInvalidPrice': return engine.getCaptureInvalidPriceInstruction(s.write)
        case 'finishPreparation': return engine.getFinishPreparationInstruction(s.write)
        case 'prepareSnapshotChunk': return engine.getPrepareSnapshotChunkInstruction({ ...s.write, maxAccounts: CHUNK })
        case 'preparePayoutChunk': {
          const global = (await c.account((await engine.findGlobalPda())[0], engine.getGlobalDecoder(), engine.GLOBAL_DISCRIMINATOR,
            engine.EROS_ENGINE_PROGRAM_ADDRESS)).data
          return engine.getPreparePayoutChunkInstructionAsync({ ...s.write, maxAccounts: CHUNK,
            treasuryVault: (await engine.findVaultAccountPda({ owner: global.treasury }))[0] })
        }
      }
    }
    switch (job.functionName) {
      case 'haltScheduled': return oracle.getHaltScheduledInstructionAsync(ctx.lifecycle)
      case 'requestResolution': return oracle.getRequestResolutionInstructionAsync(ctx.lifecycle)
      case 'expireEarly': return oracle.getExpireEarlyInstruction(ctx.progress)
      case 'escalateToL2': return oracle.getEscalateToL2Instruction(ctx.progress)
      case 'openAfterDeadline': return oracle.getOpenAfterDeadlineInstruction(ctx.progress)
    }
    const venueAccounts = async (assertionId: ReadonlyUint8Array) => ({
      venueEscrow: await pda(venue.EROS_VENUE_PROGRAM_ADDRESS, 'escrow'),
      venueAssertion: await pda(venue.EROS_VENUE_PROGRAM_ADDRESS, 'assertion', Uint8Array.from(assertionId)),
      venueEventAuthority: await pda(venue.EROS_VENUE_PROGRAM_ADDRESS, '__event_authority'),
    })
    if (job.functionName === 'syncAssertion') return oracle.getSyncAssertionInstructionAsync({
      resolution: ctx.progress.resolution, ...ctx.event, ...await venueAccounts(r.assertionId) })
    if (job.functionName === 'assertProposal') {
      const trustAddress = await pda(program, 'trust_set', u32(r.trustSetId || ctx.config.activeTrustSetId))
      const trust = await ctx.read(trustAddress, oracle.getTrustSetDecoder(), oracle.TRUST_SET_DISCRIMINATOR)
      if (trust.cfg.venue !== venue.EROS_VENUE_PROGRAM_ADDRESS) throw new Error('SOLANA_VENUE_BINDING_MISMATCH')
      const assertionId = toBytes(keccak256(Buffer.concat([c.id, keyBytes(ctx.treasuryAddress),
        Buffer.from(getU64Encoder().encode(BigInt(r.attempts)))])))
      return oracle.getAssertProposalInstructionAsync({ ...ctx.progress, keeper: c.options.signer,
        trustSet: trustAddress, watchdog: await pda(program, 'watchdog', keyBytes(trust.cfg.watchdog)),
        globals: ctx.globalsAddress, text: await pda(program, 'market_text', c.id), group: ctx.groupAddress,
        commitment: await pda(program, 'commitment', c.id), bondToken: ctx.treasuryToken, ...await venueAccounts(assertionId) })
    }
    if (job.functionName === 'finalizeMarket' || job.functionName === 'voidMarket') {
      const asserted = !zero(r.assertionId) ? await ctx.assertion() : undefined
      const winnerToken = asserted ? (!zero(keyBytes(asserted.disputer)) && asserted.resolved && !asserted.truthful
        ? asserted.disputerToken : asserted.asserterToken) : ctx.treasuryToken
      const proposerToken = zero(keyBytes(r.proposer)) ? ctx.treasuryToken : (await findAssociatedTokenPda({
        mint: ctx.config.usdc, owner: r.proposer, tokenProgram: TOKEN_PROGRAM_ADDRESS }))[0]
      const args = { ...ctx.progress, ...ctx.engineAccounts, group: ctx.groupAddress,
        commitment: await pda(program, 'commitment', c.id), proposerToken,
        owed: await pda(program, 'owed', keyBytes(r.proposer)), payer: c.options.signer,
        bondMint: ctx.config.usdc, winnerToken, ...await venueAccounts(r.assertionId) }
      return job.functionName === 'finalizeMarket' ? oracle.getFinalizeMarketInstructionAsync(args) : oracle.getVoidMarketInstructionAsync(args)
    }
    throw new Error(`Unsupported Solana keeper action: ${job.functionName}`)
  }

  async tick() {
    const pending = await this.operations.reconcile()
    if (pending) return { action: 'reconcile', record: pending }
    const s = await this.market.snapshot(), ctx = await this.context(s)
    const resolved = await resolutionPlanner()(ctx.view)
    const jobs = resolved.length ? resolved : await enginePlanner()(ctx.view)
    for (const job of jobs) {
      const instruction = await this.instruction(job, s, ctx)
      let value: Buffer
      try { value = await this.market.simulate(instruction) }
      catch (error) {
        if (job.target === 'Engine' && ['finishPreparation', 'preparePayoutChunk'].includes(job.functionName)
          && error instanceof SolanaTransactionError && error.identity?.name === 'PreparationIncomplete') continue
        throw error
      }
      const result = job.functionName === 'captureInvalidPrice' ? [value[0], value[1] === 1]
        : job.functionName === 'finalizeMarket' ? value[0] : value.length === 1 ? value[0] !== 0 : undefined
      if ((job.isNoop ?? ((v: unknown) => v === false))(result)) continue
      const fresh = await this.market.snapshot()
      const next = await this.context(fresh)
      if (s.version !== fresh.version || ctx.view.stateVersion !== next.view.stateVersion) return { action: 'stale' }
      const id = `${bytesHex(this.market.id)}:keeper:${job.action}:${ctx.view.stateVersion}:${s.version}`
      return { action: job.action, record: await this.store.submit(this.market.options.tx, id, job.action, [instruction]) }
    }
    if (ctx.resolution.state === RState.Final) return { action: 'claims', settlement: await ctx.view.reads.settlementStatus() }
    return this.operations.tick('upkeep')
  }
}
