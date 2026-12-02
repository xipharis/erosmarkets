import { getAddressEncoder, getBase64EncodedWireTransaction, type AddressesByLookupTableAddress, type Instruction, type TransactionSigner } from '@solana/kit'
import * as oracle from '@eros/solana-clients/oracle'
import * as venue from '@eros/solana-clients/venue'
import type { ProgramEventScanner, SolanaTxJournal, SolanaTxService } from '@eros/solana-tx'
import { hexToBytes, type Address, type Hex } from 'viem'
import { SolanaRegistry, bytesToHex, marketBytes, oracleProgram, pda, u32 } from '../../local-integration/src/solana-registry.js'
import { SolanaServiceStore } from '../../local-integration/src/solana-store.js'
import type { Proposal, WatchdogChain } from './types.js'

// Policy compares identities case-insensitively. Encode public-key bytes as hex inside that existing
// policy boundary; never lowercase base58 addresses used for account derivation or signing.
const identity = (key: string) => bytesToHex(getAddressEncoder().encode(key as never)) as Address
type SavedEvent = { proposal?: Omit<Proposal, 'block' | 'observedAt'> & { block: string; observedAt?: string }; assertion?: { marketId: Hex; assertionId: Hex } }

export function solanaWatchdogChain(o: { registry: SolanaRegistry; signer: TransactionSigner; tx: SolanaTxService; journal: SolanaTxJournal;
  scanner: ProgramEventScanner; path: string; scope: string; lookupTables?: AddressesByLookupTableAddress }): WatchdogChain<string> {
  const { registry: r } = o
  const events = new SolanaServiceStore<SavedEvent>(o.path, o.scope)
  const eventAccounts = async () => ({ eventAuthority: await pda(oracleProgram, '__event_authority'), program: oracleProgram })
  const watchdog = async () => r.account((await oracle.findWatchdogPda({ watchdogKey: o.signer.address }))[0], oracle.getWatchdogDecoder(), oracle.WATCHDOG_DISCRIMINATOR)
  const treasury = async () => r.account((await oracle.findTreasuryPda())[0], oracle.getTreasuryDecoder(), oracle.TREASURY_DISCRIMINATOR)
  const disputeIx = async (id: Hex) => {
    const resolution = await r.resolution(id), trust = await r.trustSet(resolution.trustSetId)
    if (trust.watchdogRevoked || trust.cfg.watchdog !== o.signer.address || trust.cfg.venue !== venue.EROS_VENUE_PROGRAM_ADDRESS) throw new Error('Pinned watchdog or venue mismatch')
    return oracle.getDisputeViaVenueInstruction({ watchdog: o.signer, resolution: (await oracle.findResolutionPda({ marketId: marketBytes(id) }))[0],
      trustSet: await pda(oracleProgram, 'trust_set', u32(resolution.trustSetId)), treasury: (await oracle.findTreasuryPda())[0], treasuryToken: (await oracle.findTreasuryTokenPda())[0],
      record: await pda(oracleProgram, 'dispute', resolution.assertionId), venueConfig: await pda(venue.EROS_VENUE_PROGRAM_ADDRESS, 'venue'),
      venueEscrow: await pda(venue.EROS_VENUE_PROGRAM_ADDRESS, 'escrow'), venueAssertion: await pda(venue.EROS_VENUE_PROGRAM_ADDRESS, 'assertion', resolution.assertionId),
      venueEventAuthority: await pda(venue.EROS_VENUE_PROGRAM_ADDRESS, '__event_authority'), ...await eventAccounts() })
  }
  const send = async (id: string, instruction: () => Promise<Instruction>) => {
    const record = o.journal.get(id) ? await o.tx.resume(id) : await o.tx.submit({ id, instructions: [await instruction()], lookupTables: o.lookupTables })
    if (record.status !== 'finalized') throw new Error('Solana watchdog submission remains pending finality')
    if (record.outcome !== 'succeeded') throw new Error('Solana watchdog submission finalized with execution error')
    return record.signature
  }
  return {
    address: identity(o.signer.address), now: () => r.now(),
    async events() {
      for (const saved of o.journal.list()) {
        const record = saved.status === 'pending' || saved.status === 'confirmed' ? await o.tx.resume(saved.id) : saved
        if (record.status === 'finalized' && record.outcome !== 'succeeded') throw new Error('Solana watchdog submission failed; operator reconciliation required')
      }
      await o.scanner.scan(async delivery => {
        for (const event of delivery.events) {
          if (events.get(event.id) || event.event.programAddress !== oracleProgram) continue
          const { name, data: d } = event.event
          if (!['ProposedL1', 'ProposalRecorded', 'Asserted'].includes(name)) continue
          const marketId = bytesToHex(d.marketId as Uint8Array)
          if (name === 'Asserted') { events.set(event.id, { assertion: { marketId, assertionId: bytesToHex(d.assertionId as Uint8Array) } }); continue }
          const l1 = name === 'ProposedL1'
          events.set(event.id, { proposal: { marketId, outcome: Number(d.outcome), path: l1 ? 1 : Number(d.path), evidenceHash: bytesToHex(d.evidenceHash as Uint8Array),
            attempt: l1 ? (await r.resolution(marketId)).attempts : Number(d.attempt), block: String(delivery.slot), logIndex: event.index,
            ...(l1 ? { valueHash: bytesToHex(d.valueHash as Uint8Array), observedAt: String(d.observedAt) } : { evidenceURI: new TextDecoder().decode(d.evidenceUri as Uint8Array) }) } })
        }
      })
      return { proposals: events.entries().flatMap(([, e]) => e.proposal ? [{ ...e.proposal, block: BigInt(e.proposal.block), ...(e.proposal.observedAt ? { observedAt: BigInt(e.proposal.observedAt) } : {}) } as Proposal] : []),
        asserted: events.entries().flatMap(([, e]) => e.assertion ? [e.assertion] : []) }
    },
    async resolution(id) { const data = await r.resolution(id); const trust = await r.trustSet(data.trustSetId); return { ...data, assertionId: bytesToHex(data.assertionId), assertionVenue: identity(trust.cfg.venue), evidenceHash: bytesToHex(data.evidenceHash) } },
    async market(id) { const [core, text] = await Promise.all([r.core(id), r.text(id)]); return { question: text.question, rules: text.rules, tau: core.tau, hasFeed: core.hasFeed } },
    async liveness(id) { return (await r.core(id)).uma },
    async feedSpec(id) { return (await r.text(id)).feed },
    async allowList(id) { return (await r.text(id)).allowList },
    async assertion(program, id) {
      if (program !== identity(venue.EROS_VENUE_PROGRAM_ADDRESS)) throw new Error('Unrecognized assertion venue')
      const key = await pda(venue.EROS_VENUE_PROGRAM_ADDRESS, 'assertion', hexToBytes(id))
      const data = await r.account(key, venue.getAssertionDecoder(), venue.ASSERTION_DISCRIMINATOR, venue.EROS_VENUE_PROGRAM_ADDRESS)
      if (bytesToHex(data.id) !== id.toLowerCase()) throw new Error('Assertion identity mismatch')
      return { exists: true, settled: data.settled, disputed: getAddressEncoder().encode(data.disputer).some(byte => byte !== 0), expiresAt: data.expiresAt, bond: data.bond }
    },
    async watchdogOf(id) { const resolution = await r.resolution(id), trust = await r.trustSet(resolution.trustSetId); return trust.watchdogRevoked ? bytesToHex(new Uint8Array(32)) as Address : identity(trust.cfg.watchdog) },
    async floatBalance() { return (await treasury()).ledgers[1]! },
    async openDisputes() { const t = await treasury(); return { open: t.openDisputes, max: t.maxOpenDisputes } },
    async lastHeartbeat() { const w = await watchdog(); if (w.key !== o.signer.address || w.sets === 0) throw new Error('Unregistered Solana watchdog'); return w.lastHeartbeat },
    async simulateDispute(id) {
      const built = await r.chain.buildSimulationTx({ instructions: [await disputeIx(id)] })
      const result = await r.rpc.simulateTransaction(getBase64EncodedWireTransaction(built.transaction), { encoding: 'base64', commitment: 'finalized', sigVerify: false }).send()
      if (result.value.err) throw new Error('Solana dispute simulation failed')
    },
    async dispute(id) { const resolution = await r.resolution(id); return send(`dispute:${bytesToHex(resolution.assertionId)}`, () => disputeIx(id)) },
    async heartbeat() { const previous = await watchdog(); return send(`heartbeat:${previous.lastHeartbeat}`, async () => oracle.getWatchdogHeartbeatInstruction({ watchdogKey: o.signer,
      watchdog: (await oracle.findWatchdogPda({ watchdogKey: o.signer.address }))[0], ...await eventAccounts() })) },
  }
}
