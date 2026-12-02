import {
  address, createSignableMessage, getAddressEncoder, getU32Encoder,
  type Address, type Instruction, type MessagePartialSigner, type ReadonlyUint8Array,
} from '@solana/kit'
import {
  getPanelResultEncoder, getReviewedProposalEncoder, getSubmitPanelResultInstruction, getSubmitReviewedProposalInstruction,
  type PanelResultArgs, type ReviewedProposalArgs, type SubmitPanelResultInput, type SubmitReviewedProposalInput,
} from '@eros/solana-clients/oracle'
import { getObservationArgsEncoder, type ObservationArgsArgs } from '@eros/solana-clients/engine'
import { hexToBytes, keccak256 } from 'viem'

/** `programAddress` is the verifying program: the oracle for panel/reviewed digests, the engine for observations. */
export type SolanaSigningDomain = { programAddress: Address; clusterTag: ReadonlyUint8Array; version?: number }
export type SignedDigest = { signer: Address; message: Uint8Array; signature: Uint8Array }
export type SignaturePurpose = 'panel' | 'reviewed' | 'observation'

async function sha256(...parts: ReadonlyUint8Array[]): Promise<Uint8Array> {
  const bytes = new Uint8Array(parts.reduce((length, part) => length + part.length, 0))
  let offset = 0
  for (const part of parts) { bytes.set(part, offset); offset += part.length }
  return new Uint8Array(await crypto.subtle.digest('SHA-256', bytes))
}

export function signatureDomain(domain: SolanaSigningDomain, purpose: SignaturePurpose): Promise<Uint8Array> {
  if (domain.clusterTag.length !== 32) throw new RangeError('clusterTag must be 32 bytes')
  return sha256(new TextEncoder().encode(`eros:${purpose}`), getAddressEncoder().encode(domain.programAddress),
    domain.clusterTag, getU32Encoder().encode(domain.version ?? 1))
}

const digest = async (domain: SolanaSigningDomain, purpose: SignaturePurpose, payload: ReadonlyUint8Array) =>
  sha256(await signatureDomain(domain, purpose), payload)

export const panelResultDigest = (domain: SolanaSigningDomain, payload: PanelResultArgs) =>
  digest(domain, 'panel', getPanelResultEncoder().encode(payload))
export const reviewedProposalDigest = (domain: SolanaSigningDomain, payload: ReviewedProposalArgs) =>
  digest(domain, 'reviewed', getReviewedProposalEncoder().encode(payload))
export const observationDigest = (domain: SolanaSigningDomain, payload: ObservationArgsArgs) =>
  digest(domain, 'observation', getObservationArgsEncoder().encode(payload))

async function sign(signer: MessagePartialSigner, message: Uint8Array): Promise<SignedDigest> {
  const [signatures] = await signer.signMessages([createSignableMessage(message)])
  const signature = signatures?.[signer.address]
  if (!signature || signature.length !== 64) throw new Error('ed25519 signer returned no 64-byte signature')
  return { signer: signer.address, message, signature: Uint8Array.from(signature) }
}

export const signPanelResult = async (signer: MessagePartialSigner, domain: SolanaSigningDomain, payload: PanelResultArgs) =>
  sign(signer, await panelResultDigest(domain, payload))
export const signReviewedProposal = async (signer: MessagePartialSigner, domain: SolanaSigningDomain, payload: ReviewedProposalArgs) =>
  sign(signer, await reviewedProposalDigest(domain, payload))
export const signObservation = async (signer: MessagePartialSigner, domain: SolanaSigningDomain, payload: ObservationArgsArgs) =>
  sign(signer, await observationDigest(domain, payload))

/** One precompile instruction with a shared digest, immediately before its program instruction. */
export function ed25519Instruction(signatures: readonly SignedDigest[]): Instruction {
  if (signatures.length < 1 || signatures.length > 6) throw new RangeError('ed25519 bundle requires 1..6 signatures (SD-30)')
  const entries = signatures.map(value => ({ ...value, key: getAddressEncoder().encode(value.signer) }))
  entries.sort((a, b) => {
    for (let i = 0; i < 32; i++) if (a.key[i] !== b.key[i]) return a.key[i]! - b.key[i]!
    return 0
  })
  const message = entries[0]!.message
  if (message.length !== 32) throw new RangeError('ed25519 digest must be 32 bytes')
  for (let i = 0; i < entries.length; i++) {
    const entry = entries[i]!
    if (entry.signature.length !== 64 || entry.message.length !== 32 || entry.message.some((v, j) => v !== message[j]))
      throw new Error('ed25519 bundle must contain 64-byte signatures over the same digest')
    if (i > 0 && entry.signer === entries[i - 1]!.signer) throw new Error('duplicate committee signer')
  }
  const headerBytes = 2 + entries.length * 14
  const data = new Uint8Array(headerBytes + 32 + entries.length * 96)
  const view = new DataView(data.buffer)
  data[0] = entries.length
  data.set(message, headerBytes)
  for (let i = 0; i < entries.length; i++) {
    const keyOffset = headerBytes + 32 + i * 96
    const signatureOffset = keyOffset + 32
    const fields = [signatureOffset, 65535, keyOffset, 65535, headerBytes, 32, 65535]
    fields.forEach((value, field) => view.setUint16(2 + i * 14 + field * 2, value, true))
    data.set(entries[i]!.key, keyOffset)
    data.set(entries[i]!.signature, signatureOffset)
  }
  return { programAddress: address('Ed25519SigVerify111111111111111111111111111'), accounts: [], data }
}

/** SD-25/30: a nonempty UTF-8 URI, at most 256 bytes, committed with keccak256. */
export function validateEvidenceUri(uri: string, expectedHash: ReadonlyUint8Array): Uint8Array {
  const bytes = new TextEncoder().encode(uri)
  if (bytes.length === 0 || bytes.length > 256) throw new RangeError('evidence URI must contain 1..256 UTF-8 bytes')
  const hash = hexToBytes(keccak256(bytes))
  if (expectedHash.length !== 32 || hash.some((v, i) => v !== expectedHash[i])) throw new Error('evidence URI hash mismatch')
  return bytes
}

export async function panelResultInstructions(signer: MessagePartialSigner, domain: SolanaSigningDomain, p: PanelResultArgs,
  evidenceURI: string, accounts: Omit<SubmitPanelResultInput, 'p' | 'evidenceUri' | 'program'>): Promise<readonly Instruction[]> {
  const evidenceUri = validateEvidenceUri(evidenceURI, p.evidenceUriHash)
  return [ed25519Instruction([await signPanelResult(signer, domain, p)]),
    getSubmitPanelResultInstruction({ ...accounts, program: domain.programAddress, p, evidenceUri }, { programAddress: domain.programAddress })]
}

/** Pass the complete pair to chain.buildTx with the market's ALT when its signed wire size requires one. */
export async function reviewedProposalInstructions(signers: readonly MessagePartialSigner[], domain: SolanaSigningDomain, p: ReviewedProposalArgs,
  evidenceURI: string, accounts: Omit<SubmitReviewedProposalInput, 'p' | 'evidenceUri' | 'program'>): Promise<readonly Instruction[]> {
  const evidenceUri = validateEvidenceUri(evidenceURI, p.evidenceUriHash)
  return [ed25519Instruction(await Promise.all(signers.map(signer => signReviewedProposal(signer, domain, p)))),
    getSubmitReviewedProposalInstruction({ ...accounts, program: domain.programAddress, p, evidenceUri }, { programAddress: domain.programAddress })]
}
