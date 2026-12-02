import { expect, test } from 'bun:test'
import { createHash } from 'node:crypto'
import { readFileSync } from 'node:fs'
import { address, createKeyPairSignerFromPrivateKeyBytes, getAddressDecoder, getAddressEncoder, type ReadonlyUint8Array } from '@solana/kit'
import { getPanelResultDecoder, getReviewedProposalDecoder, getSubmitPanelResultInstructionDataDecoder } from '@eros/solana-clients/oracle'
import {
  ed25519Instruction, panelResultDigest, reviewedProposalDigest, signPanelResult, signReviewedProposal,
  signatureDomain, validateEvidenceUri, renderSolanaClaim, solanaWorstCaseLength, SolanaIndexerClient, panelResultInstructions,
} from '../src/solana'
import { worstCaseLength, type ClaimFields } from '../src/claim'
import { bond as evmBond } from '../src/bond'
import { bond as solanaBond } from '../src/solana'
import { getAddress, keccak256, toBytes } from 'viem'

const bytes = (hex: string) => Uint8Array.from(Buffer.from(hex, 'hex'))
const hex = (value: ReadonlyUint8Array) => Buffer.from(value).toString('hex')
const vectors = JSON.parse(readFileSync(new URL('../../../../solana/programs/eros-oracle/vectors/signatures.json', import.meta.url), 'utf8')).vectors

test('sdk_signing_matches_cp07_vectors_and_self_contained_precompile_layout', async () => {
  for (const vector of vectors) {
    const domain = { programAddress: getAddressDecoder().decode(bytes(vector.program)), clusterTag: bytes(vector.cluster) }
    const signer = await createKeyPairSignerFromPrivateKeyBytes(createHash('sha256').update(`eros-cp07-signature-fixture:${vector.purpose}`).digest())
    const payload = bytes(vector.payload)
    const signed = vector.purpose === 'panel'
      ? await signPanelResult(signer, domain, getPanelResultDecoder().decode(payload))
      : await signReviewedProposal(signer, domain, getReviewedProposalDecoder().decode(payload))
    expect(hex(await signatureDomain(domain, vector.purpose))).toBe(vector.domain)
    expect(hex(signed.message)).toBe(vector.message)
    expect(hex(getAddressEncoder().encode(signed.signer))).toBe(vector.public_key)
    expect(hex(signed.signature)).toBe(vector.signature)
    const instruction = ed25519Instruction([signed])
    const data = instruction.data!
    const fields = new DataView(data.buffer, data.byteOffset, data.byteLength)
    expect([...data.slice(0, 2)]).toEqual([1, 0])
    expect([fields.getUint16(4, true), fields.getUint16(8, true), fields.getUint16(14, true)]).toEqual([65535, 65535, 65535])
    expect(fields.getUint16(12, true)).toBe(32)
    expect(hex(data.slice(fields.getUint16(2, true), fields.getUint16(2, true) + 64))).toBe(vector.signature)
    expect(hex(data.slice(fields.getUint16(6, true), fields.getUint16(6, true) + 32))).toBe(vector.public_key)
    expect(hex(data.slice(fields.getUint16(10, true), fields.getUint16(10, true) + 32))).toBe(vector.message)
    expect(() => ed25519Instruction([signed, signed])).toThrow('duplicate committee signer')
    const changed = { ...domain, clusterTag: new Uint8Array(32).fill(43) }
    const other = vector.purpose === 'panel'
      ? await panelResultDigest(changed, getPanelResultDecoder().decode(payload))
      : await reviewedProposalDigest(changed, getReviewedProposalDecoder().decode(payload))
    expect(hex(other)).not.toBe(vector.message)
  }
  for (const length of [1, 256]) {
    const uri = 'u'.repeat(length)
    expect(validateEvidenceUri(uri, bytes(keccak256(toBytes(uri)).slice(2))).length).toBe(length)
  }
  for (const uri of ['', 'u'.repeat(257)]) expect(() => validateEvidenceUri(uri, new Uint8Array(32))).toThrow('evidence URI')
  expect(() => validateEvidenceUri('ipfs://proof', new Uint8Array(32))).toThrow('evidence URI hash')
  const vector = vectors[0]
  const programAddress = getAddressDecoder().decode(bytes(vector.program))
  const signer = await createKeyPairSignerFromPrivateKeyBytes(createHash('sha256').update('eros-cp07-signature-fixture:panel').digest())
  const uri = 'ipfs://proof'
  const payload = { ...getPanelResultDecoder().decode(bytes(vector.payload)), evidenceUriHash: bytes(keccak256(toBytes(uri)).slice(2)) }
  const accounts = { config: programAddress, core: programAddress, resolution: programAddress, trustSet: programAddress,
    category: programAddress, globals: programAddress, eventAuthority: programAddress }
  const pair = await panelResultInstructions(signer, { programAddress, clusterTag: bytes(vector.cluster) }, payload, uri, accounts)
  expect(pair.length).toBe(2)
  expect(pair[0].programAddress).toBe(address('Ed25519SigVerify111111111111111111111111111'))
  expect(pair[1].programAddress).toBe(programAddress)
  expect(new TextDecoder().decode(getSubmitPanelResultInstructionDataDecoder().decode(pair[1].data!).evidenceUri)).toBe(uri)
})

test('solana_claim_changes_only_the_approved_chain_tokens_and_reuses_bond_math', () => {
  const vector = JSON.parse(readFileSync(new URL('../../../vectors/claim.json', import.meta.url), 'utf8')).vectors.find((v: { rendered: unknown; l1Url: string }) => v.rendered && !v.l1Url)
  const f: ClaimFields = { ...vector.fields, chainId: BigInt(vector.fields.chainId), tau: BigInt(vector.fields.tau) }
  const programAddress = getAddressDecoder().decode(bytes(vectors[0].program))
  const chainSelector = 16423721717087811551n
  const rendered = new TextDecoder().decode(renderSolanaClaim(vector.template, { ...f, oracle: programAddress, chainSelector }))
  const evm = Buffer.from(vector.rendered.slice(2), 'hex').toString('utf8')
  const identity = `(chain ${f.chainId}, oracle ${getAddress(f.oracle)})`
  expect(evm).toContain(identity)
  expect(rendered).toBe(evm.replace(identity, `(chain ${chainSelector}, oracle ${programAddress})`))
  expect(solanaWorstCaseLength(vector.template, 12, 23, 0)).toBe(worstCaseLength(vector.template, 12, 23, 0) + 2n)
  expect(solanaBond).toBe(evmBond)
})

test('solana_indexer_progress_preserves_slot_width_and_genesis_identity', async () => {
  const genesisHash = getAddressDecoder().decode(bytes(vectors[0].program))
  const value = { genesisHash, progressSlot: '9007199254740993', sourceSlot: '9007199254740994', isReady: true }
  const make = (meta: unknown) => new SolanaIndexerClient('https://indexer.invalid', { chain: 'solana', genesisHash },
    (async () => Response.json({ data: { _meta: [meta] } })) as unknown as typeof fetch)
  expect(await make(value).progress()).toEqual({ ...value, progressSlot: 9007199254740993n, sourceSlot: 9007199254740994n })
  for (const patch of [{ genesisHash: 'wrong' }, { progressSlot: -1 }, { sourceSlot: '0' }, { progressSlot: 9007199254740992 }]) {
    await expect(make({ ...value, ...patch }).progress()).rejects.toThrow('indexer: invalid Solana progress')
  }
})
