import { readFileSync } from 'node:fs'
import { address, createKeyPairSignerFromBytes, createNoopSigner } from '@solana/kit'
import { createSolanaChain } from '@eros/chain/solana'
import { getPanelResultCodec, getReviewedProposalCodec } from '@eros/solana-clients/oracle'
import { getObservationArgsCodec } from '@eros/solana-clients/engine'
import {
  createSolanaOracleClient, ed25519Instruction, parseSolanaManifest, renderSolanaClaim,
  signObservation, signPanelResult, signReviewedProposal,
} from '@eros-oracle/oracle-sdk/solana'

const hexBytes = (value: string): Uint8Array => {
  if (typeof value !== 'string' || !/^(?:[0-9a-fA-F]{2})+$/.test(value)) throw new Error('expected nonempty bytes as hex without 0x')
  return Uint8Array.from(Buffer.from(value, 'hex'))
}
const json = (value: unknown) => JSON.stringify(value, (_, v) => typeof v === 'bigint' ? v.toString() : v instanceof Uint8Array ? [...v] : v)

export async function solanaCommand(command: string, options: { input: string; keypair?: string; rpc?: string; marketId?: string }): Promise<number> {
  try {
    const input = JSON.parse(readFileSync(options.input, 'utf8'))
    if (command === 'solana-claim') {
      const fields = { ...input.fields, chainSelector: BigInt(input.fields.chainSelector), tau: BigInt(input.fields.tau), oracle: address(input.fields.oracle) }
      process.stdout.write(new TextDecoder().decode(renderSolanaClaim(input.template, fields)) + '\n')
      return 0
    }
    if (command === 'solana-read') {
      if (!options.rpc) throw new Error('--rpc is required for solana-read')
      const manifest = parseSolanaManifest(input)
      const chain = createSolanaChain({ rpcUrl: options.rpc, signer: createNoopSigner(address(manifest.programs.oracle.address)) })
      const client = createSolanaOracleClient(chain, manifest)
      console.log(json(options.marketId ? await client.resolution(options.marketId) : await client.configuration()))
      return 0
    }
    if (command !== 'solana-sign' || !options.keypair) throw new Error('--keypair is required for solana-sign')
    const key = JSON.parse(readFileSync(options.keypair, 'utf8'))
    if (!Array.isArray(key) || key.length !== 64 || key.some(value => !Number.isInteger(value) || value < 0 || value > 255)) throw new Error('keypair file must contain 64 byte values')
    const signer = await createKeyPairSignerFromBytes(Uint8Array.from(key))
    const domain = { programAddress: address(input.programAddress), clusterTag: hexBytes(input.clusterTag) }
    const bytes = hexBytes(input.payload)
    const codec = input.purpose === 'panel' ? getPanelResultCodec()
      : input.purpose === 'reviewed' ? getReviewedProposalCodec()
      : input.purpose === 'observation' ? getObservationArgsCodec() : undefined
    if (!codec) throw new Error('purpose must be panel, reviewed or observation')
    // Decode and re-encode against the shipped codec, refusing ignored trailing data.
    const decoded = codec.decode(bytes)
    const canonical = codec.encode(decoded as never)
    if (canonical.length !== bytes.length || canonical.some((v, i) => v !== bytes[i])) throw new Error('payload is not the canonical generated encoding')
    const signed = input.purpose === 'panel' ? await signPanelResult(signer, domain, getPanelResultCodec().decode(bytes))
      : input.purpose === 'reviewed' ? await signReviewedProposal(signer, domain, getReviewedProposalCodec().decode(bytes))
      : await signObservation(signer, domain, getObservationArgsCodec().decode(bytes))
    const instruction = ed25519Instruction([signed])
    console.log(json({ signer: signed.signer, message: Buffer.from(signed.message).toString('hex'), signature: Buffer.from(signed.signature).toString('hex'),
      instruction: { programAddress: instruction.programAddress, data: Buffer.from(instruction.data!).toString('base64') } }))
    return 0
  } catch (error) {
    console.error(`oracle-cli ${command}: ${error instanceof Error ? error.message : String(error)}`)
    return 1
  }
}
