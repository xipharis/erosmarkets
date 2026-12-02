import { address, getAddressEncoder, type Address, type AddressesByLookupTableAddress, type MessagePartialSigner } from '@solana/kit'
import { ed25519Instruction, reviewedProposalDigest, signReviewedProposal, validateEvidenceUri, type SignedDigest } from '@eros-oracle/oracle-sdk/solana/signing'
import type { ReviewedProposal } from '@eros-oracle/oracle-sdk'
import * as oracle from '@eros/solana-clients/oracle'
import * as engine from '@eros/solana-clients/engine'
import * as native from '@eros/solana-clients/native'
import type { SolanaTxJournal, SolanaTxService } from '@eros/solana-tx'
import { hexToBytes, type Hex } from 'viem'
import { z } from 'zod'
import { SolanaRegistry, bytesToHex, marketBytes, oracleProgram, pda, u32 } from '../../../local-integration/src/solana-registry.js'
import { proposalStaleness } from './collect.js'
import { reviewedProposalSchema } from './bundle.js'

export type SolanaBundle = { version: 1; chain: 'solana'; genesisHash: string; program: Address; clusterTag: Hex; proposal: ReviewedProposal; evidenceURI: string;
  signatures: { signer: Address; signature: Hex }[] }
const payload = (p: ReviewedProposal): oracle.ReviewedProposalArgs => ({ ...p, marketId: hexToBytes(p.marketId), evidenceHash: hexToBytes(p.evidenceHash),
  evidenceUriHash: hexToBytes(p.evidenceURIHash), noteHash: hexToBytes(p.noteHash) })
const domain = (bundle: SolanaBundle) => ({ programAddress: bundle.program, clusterTag: hexToBytes(bundle.clusterTag) })

export function parseSolanaBundle(json: string): SolanaBundle {
  const b = z.object({ version: z.literal(1), chain: z.literal('solana'), genesisHash: z.string().min(1), program: z.string().transform(address),
    clusterTag: z.string().regex(/^0x[0-9a-fA-F]{64}$/).transform(value => value.toLowerCase() as Hex), proposal: reviewedProposalSchema,
    evidenceURI: z.string(), signatures: z.array(z.object({ signer: z.string().transform(address),
      signature: z.string().regex(/^0x[0-9a-fA-F]{128}$/).transform(value => value.toLowerCase() as Hex) }).strict()) }).strict().parse(JSON.parse(json)) as SolanaBundle
  validateEvidenceUri(b.evidenceURI, payload(b.proposal).evidenceUriHash)
  return b
}

export async function signSolanaBundle(b: SolanaBundle, member: MessagePartialSigner): Promise<SolanaBundle> {
  const signed = await signReviewedProposal(member, domain(b), payload(b.proposal))
  return { ...b, signatures: [...b.signatures.filter(s => s.signer !== member.address), { signer: member.address, signature: bytesToHex(signed.signature) }] }
}

export async function collectSolanaBundle(b: SolanaBundle, registry: SolanaRegistry, genesisHash: string) {
  const config = await registry.config()
  if (b.genesisHash !== genesisHash || b.program !== oracleProgram || b.clusterTag !== bytesToHex(config.clusterTag)) throw new Error('Committee bundle chain/domain mismatch')
  validateEvidenceUri(b.evidenceURI, payload(b.proposal).evidenceUriHash)
  const stale = await proposalStaleness(b.proposal, { resolution: id => registry.resolution(id), now: () => registry.now(), activeTrustSetId: async () => config.activeTrustSetId })
  if (stale.length) throw new Error(`Committee proposal is stale: ${stale.join('; ')}`)
  const trust = await registry.trustSet(b.proposal.trustSetId)
  const digest = await reviewedProposalDigest(domain(b), payload(b.proposal))
  const valid: SignedDigest[] = [], seen = new Set<string>()
  for (const signed of b.signatures) {
    if (seen.has(signed.signer)) throw new Error('Duplicate committee signer')
    seen.add(signed.signer)
    const index = trust.cfg.committee.indexOf(signed.signer)
    if (index < 0 || (trust.memberRevoked & (1 << index)) !== 0) continue
    const key = await crypto.subtle.importKey('raw', Uint8Array.from(getAddressEncoder().encode(signed.signer)), { name: 'Ed25519' }, false, ['verify'])
    const signature = hexToBytes(signed.signature)
    if (await crypto.subtle.verify({ name: 'Ed25519' }, key, Uint8Array.from(signature), Uint8Array.from(digest))) valid.push({ signer: signed.signer, signature, message: digest })
  }
  valid.sort((a, b) => Buffer.compare(Buffer.from(getAddressEncoder().encode(a.signer)), Buffer.from(getAddressEncoder().encode(b.signer))))
  return { valid, threshold: trust.cfg.threshold, enough: valid.length >= trust.cfg.threshold }
}

export async function submitSolanaBundle(b: SolanaBundle, o: { registry: SolanaRegistry; genesisHash: string; journal: SolanaTxJournal; tx: SolanaTxService; lookupTables?: AddressesByLookupTableAddress }) {
  const config = await o.registry.config()
  if (b.genesisHash !== o.genesisHash || b.program !== oracleProgram || b.clusterTag !== bytesToHex(config.clusterTag)) throw new Error('Committee bundle chain/domain mismatch')
  const operation = `reviewed:${bytesToHex(await reviewedProposalDigest(domain(b), payload(b.proposal)))}`
  if (o.journal.get(operation)) return o.tx.resume(operation)
  const collected = await collectSolanaBundle(b, o.registry, o.genesisHash)
  if (!collected.enough) throw new Error(`Committee has ${collected.valid.length} valid signatures; threshold is ${collected.threshold}`)
  const core = await o.registry.core(b.proposal.marketId)
  const marketId = marketBytes(b.proposal.marketId)
  let engineAccounts
  if (core.engineProgram === engine.EROS_ENGINE_PROGRAM_ADDRESS) {
    const market = await o.registry.account(core.engine, engine.getMarketAccountDecoder(), engine.MARKET_ACCOUNT_DISCRIMINATOR, core.engineProgram)
    if (bytesToHex(market.marketId) !== b.proposal.marketId.toLowerCase()) throw new Error('Committee engine market mismatch')
    engineAccounts = { engineGlobal: (await engine.findGlobalPda())[0], engineMarket: core.engine, engineTraders: market.traders,
      engineObservations: market.observations, engineReserve: market.reserve, engineEventAuthority: await pda(core.engineProgram, '__event_authority'), engineProgram: core.engineProgram }
  } else if (core.engineProgram === native.EROS_NATIVE_PROGRAM_ADDRESS) {
    engineAccounts = { engineGlobal: (await native.findConfigPda())[0], engineMarket: core.engine,
      engineEventAuthority: await pda(core.engineProgram, '__event_authority'), engineProgram: core.engineProgram }
  } else throw new Error('Unrecognized registry market program')
  const instruction = oracle.getSubmitReviewedProposalInstruction({ config: (await oracle.findConfigPda())[0], core: (await oracle.findCorePda({ marketId }))[0],
    resolution: (await oracle.findResolutionPda({ marketId }))[0], trustSet: await pda(oracleProgram, 'trust_set', u32(b.proposal.trustSetId)),
    group: core.groupExclusive ? await pda(oracleProgram, 'group', core.groupId) : core.engine,
    resolutionSigner: (await oracle.findResolutionSignerPda())[0], ...engineAccounts, eventAuthority: await pda(oracleProgram, '__event_authority'), program: oracleProgram,
    p: payload(b.proposal), evidenceUri: new TextEncoder().encode(b.evidenceURI) })
  return o.tx.submit({ id: operation, instructions: [ed25519Instruction(collected.valid.slice(0, collected.threshold)), instruction], lookupTables: o.lookupTables })
}
