// CP14 (2026-12-06): keep indexing through RPC outages instead of exiting. A restart of the devnet RPC router made
// every in-flight call fail with "fetch failed" and the process exited; its supervisor restarted it 5 s later, with
// the API down meanwhile. Now a network or server-side RPC failure closes the chain source and opens a fresh one
// (exactly what a process restart did: the journal and the store are the durable state), keeping the store and the
// API up. Every other failure (trust or manifest checks, decoding, the store) still stops the indexer: fail closed.
import { isSolanaError, SOLANA_ERROR__RPC__TRANSPORT_HTTP_ERROR } from '@solana/kit'

const NETWORK = new Set(['ECONNREFUSED', 'ECONNRESET', 'ETIMEDOUT', 'EPIPE', 'EHOSTUNREACH', 'ENETUNREACH', 'EAI_AGAIN',
  'UND_ERR_SOCKET', 'UND_ERR_CONNECT_TIMEOUT', 'UND_ERR_HEADERS_TIMEOUT', 'UND_ERR_BODY_TIMEOUT', 'UND_ERR_CLOSED'])

/** True for failures of the RPC connection itself: network errors, timeouts, HTTP 429 and 5xx. */
export function transientRpcError(e: unknown): boolean {
  if (isSolanaError(e, SOLANA_ERROR__RPC__TRANSPORT_HTTP_ERROR)) return e.context.statusCode === 429 || e.context.statusCode >= 500
  if (!(e instanceof Error) && !(e instanceof DOMException)) return false
  if (e.name === 'TimeoutError') return true
  const code = (e as { cause?: { code?: unknown } }).cause?.code
  return e instanceof TypeError && e.message === 'fetch failed' && typeof code === 'string' && NETWORK.has(code)
}

export type Indexing = { round(): Promise<void>; close(): void }
const MAX_WAIT_MS = 30_000

/**
 * Runs rounds until `signal` aborts. The first `open` is not retried (startup checks fail closed). After a transient
 * failure the source is closed, and reopened after a wait that doubles from 2 × `intervalMs` up to 30 s; a good
 * round resets it.
 */
export async function keepIndexing({ open, signal, intervalMs, pause, log }: {
  open: () => Promise<Indexing>; signal: AbortSignal; intervalMs: number
  pause: (ms: number, signal: AbortSignal) => Promise<void>; log: (s: string) => void
}): Promise<void> {
  let current: Indexing | undefined = await open()
  let failures = 0
  try {
    while (!signal.aborted) {
      try {
        if (!current) current = await open()
        await current.round()
        failures = 0
        if (!signal.aborted) await pause(intervalMs, signal)
      } catch (e) {
        if (!transientRpcError(e)) throw e
        failures++
        current?.close(); current = undefined
        const wait = Math.min(intervalMs * 2 ** failures, MAX_WAIT_MS)
        log(`indexer: RPC unavailable (${e instanceof Error ? e.message : String(e)}); reopening in ${wait / 1000} s`)
        await pause(wait, signal)
      }
    }
  } finally {
    current?.close()
  }
}
