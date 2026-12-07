import { address, type Address } from '@solana/kit'
import { renderClaimWithOracle, worstCaseLength, type ClaimFields } from '../claim'

export type SolanaClaimFields = Omit<ClaimFields, 'chainId' | 'oracle'> & { chainSelector: bigint; oracle: Address }

/** SD-26: CHAIN_ID is the CRE cluster selector; ORACLE is the base58 program id. */
export function renderSolanaClaim(template: string, fields: SolanaClaimFields): Uint8Array {
  if (fields.chainSelector < 0n || fields.chainSelector >= 1n << 64n) throw new RangeError('chainSelector is not a uint64')
  return renderClaimWithOracle(template, { ...fields, chainId: fields.chainSelector }, () => address(fields.oracle))
}

export function solanaWorstCaseLength(template: string, questionBytes: number, rulesBytes: number, l1UrlBytes: number): bigint {
  // The accepted SD-26 bound changes the identifier budget from 42 to 44 bytes.
  return worstCaseLength(template, questionBytes, rulesBytes, l1UrlBytes) + 2n
}
