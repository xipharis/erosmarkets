import { getBase16Encoder, getProgramDerivedAddress } from '@solana/kit'
import type { SolanaChain } from '@eros/chain/solana'
import { EROS_ORACLE_PROGRAM_ADDRESS, findResolutionPda, getOracleConfigDecoder, getResolutionDecoder } from '@eros/solana-clients/oracle'
import { parseSolanaManifest } from '@eros/solana-clients/manifest'

/** Solana reads use the canonical manifest and the shared chain transport. The
 *  manifest is not verified here, so reads go only to the shipped oracle program
 *  and derive account addresses instead of trusting the file's. */
export function createSolanaOracleClient(chain: SolanaChain, input: unknown) {
  const manifest = parseSolanaManifest(input)
  const programAddress = EROS_ORACLE_PROGRAM_ADDRESS
  if (manifest.programs.oracle.address !== programAddress) throw new Error('MANIFEST_PROGRAM_ID_MISMATCH:oracle')
  function market(marketId: string) {
    const id = marketId.replace(/^0x/, '').toLowerCase()
    const found = manifest.markets.find(value => value.marketId === id)
    if (!found) throw new Error('UNKNOWN_MARKET')
    return found
  }
  async function network() {
    const identity = await chain.reads({ identity: true })
    if (identity.chain !== 'solana' || identity.genesisHash !== manifest.genesisHash) throw new Error('RPC genesis does not match the Solana manifest.')
  }
  return {
    manifest, market,
    async configuration() {
      await network()
      const [config] = await getProgramDerivedAddress({ programAddress, seeds: ['oracle'] })
      return chain.reads({ address: config, decoder: getOracleConfigDecoder(), expectedOwner: programAddress })
    },
    async resolution(marketId: string) {
      await network()
      const [resolution] = await findResolutionPda({ marketId: getBase16Encoder().encode(market(marketId).marketId) })
      return chain.reads({ address: resolution, decoder: getResolutionDecoder(), expectedOwner: programAddress })
    },
  }
}
