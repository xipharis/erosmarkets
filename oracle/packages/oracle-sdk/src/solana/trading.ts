import { address, getProgramDerivedAddress } from '@solana/kit'
import type { SolanaChain } from '@eros/chain/solana'
import { getOracleConfigDecoder, getResolutionDecoder } from '@eros/solana-clients/oracle'
import { parseSolanaManifest } from '@eros/solana-clients/manifest'

/** Solana reads use the canonical manifest and the shared chain transport. */
export function createSolanaOracleClient(chain: SolanaChain, input: unknown) {
  const manifest = parseSolanaManifest(input)
  const programAddress = address(manifest.programs.oracle.address)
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
      return chain.reads({ address: address(market(marketId).resolution), decoder: getResolutionDecoder(), expectedOwner: programAddress })
    },
  }
}
