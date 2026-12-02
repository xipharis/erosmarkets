import type { ChainIdentity } from '@eros/chain'
import { IndexerError, IndexerQueries } from '../indexer'

/** CP11 query contract only; this package does not implement an indexer. Slots use decimal strings on the wire. */
export const SOLANA_INDEXER_PROGRESS = `query SolanaIndexerProgress($genesisHash: String!) {
  _meta(where: { genesisHash: { _eq: $genesisHash } }) { genesisHash progressSlot sourceSlot isReady }
}`

export type SolanaIndexerProgress = { genesisHash: string; progressSlot: bigint; sourceSlot: bigint; isReady: boolean }

export class SolanaIndexerClient extends IndexerQueries {
  constructor(url: string, readonly identity: Extract<ChainIdentity, { chain: 'solana' }>, fetchFn: typeof fetch = fetch) { super(url, fetchFn) }

  async progress(): Promise<SolanaIndexerProgress> {
    const { _meta } = await this.query<{ _meta: Array<Record<string, unknown>> }>(SOLANA_INDEXER_PROGRESS, { genesisHash: this.identity.genesisHash })
    const value = _meta?.[0]
    const decimal = (v: unknown): v is string => typeof v === 'string' && /^(0|[1-9][0-9]*)$/.test(v)
    if (!value || value.genesisHash !== this.identity.genesisHash || !decimal(value.progressSlot) || !decimal(value.sourceSlot)
      || typeof value.isReady !== 'boolean' || BigInt(value.progressSlot) > BigInt(value.sourceSlot)
      || BigInt(value.sourceSlot) >= 1n << 64n) throw new IndexerError('indexer: invalid Solana progress')
    return { genesisHash: this.identity.genesisHash, progressSlot: BigInt(value.progressSlot), sourceSlot: BigInt(value.sourceSlot), isReady: value.isReady }
  }
}
