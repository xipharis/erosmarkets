import type { Address } from '@solana/kit'
import type { ScannedTransaction } from '@eros/solana-tx'
import type { FeedSpec } from '../../packages/feedspec/src/index.js'
import { SolanaServiceStore } from '../../services/local-integration/src/solana-store.js'

export type SolanaCreRequest = { eventId: string; marketId: `0x${string}`; requestedAt: string; requestCount: number; status: 'pending' | 'complete'; retryAt?: number; error?: string }
export type SolanaL1Job = { state: number; requestCount: number; requestedAt: bigint; specHash: string; feed: FeedSpec; allowList: string[] }
export type SolanaCrePayload = Omit<SolanaCreRequest, 'status' | 'retryAt' | 'error'> & { specHash: string; feed: FeedSpec; allowList: string[] }

/** HTTP responses are not finality evidence: only finalized oracle reads retire the request. */
export class SolanaResolutionListener {
  private store: SolanaServiceStore<SolanaCreRequest>
  constructor(private readonly o: { path: string; scope: string; program: Address;
    reader: { job(id: `0x${string}`): Promise<SolanaL1Job> }; trigger(payload: SolanaCrePayload): Promise<void> }) {
    this.store = new SolanaServiceStore(o.path, o.scope)
  }
  pending() { return this.store.entries().map(([, value]) => value).filter(value => value.status === 'pending') }
  async intake(delivery: ScannedTransaction) {
    for (const event of delivery.events) {
      if (event.event.programAddress !== this.o.program || event.event.name !== 'ResolutionRequested') continue
      const data = event.event.data
      const market = data.marketId as Uint8Array
      if (!(market instanceof Uint8Array) || market.length !== 32 || !Number.isInteger(data.requestCount)) throw new Error('Invalid resolution request event')
      if (this.store.get(event.id)) continue
      this.store.set(event.id, { eventId: event.id, marketId: `0x${Buffer.from(market).toString('hex')}`, requestedAt: String(data.requestedAt), requestCount: Number(data.requestCount), status: 'pending' })
    }
  }
  async process() {
    for (const request of this.pending()) {
      try {
        const job = await this.o.reader.job(request.marketId)
        if (job.requestCount < request.requestCount) throw new Error('Finalized oracle state predates the resolution request')
        if (job.state !== 3 || job.requestCount !== request.requestCount || job.requestedAt !== BigInt(request.requestedAt)) {
          this.store.set(request.eventId, { ...request, status: 'complete' })
          continue
        }
        if ((request.retryAt ?? 0) > Date.now()) continue
        // Preserve the EVM listener's durable 60-second retry cadence across a crash or ambiguous HTTP response.
        this.store.set(request.eventId, { ...request, retryAt: Date.now() + 60_000 })
        const { status: _status, retryAt: _retryAt, error: _error, ...payload } = request
        await this.o.trigger({ ...payload, specHash: job.specHash, feed: job.feed, allowList: job.allowList })
        const after = await this.o.reader.job(request.marketId)
        if (after.state !== 3 || after.requestCount !== request.requestCount || after.requestedAt !== BigInt(request.requestedAt)) this.store.set(request.eventId, { ...request, status: 'complete' })
      } catch (error) {
        this.store.set(request.eventId, { ...request, retryAt: Date.now() + 60_000, error: String(error) })
      }
    }
  }
}
