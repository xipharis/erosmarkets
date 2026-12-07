import { test } from 'node:test'
import assert from 'node:assert/strict'
import { SolanaError, SOLANA_ERROR__RPC__TRANSPORT_HTTP_ERROR } from '@solana/kit'
import { keepIndexing, transientRpcError } from '../src/recover.ts'

// CP14 (2026-12-06): a restart of the devnet RPC router made every in-flight call fail with "fetch failed", and the
// indexer process exited; its supervisor restarted it 5 s later, and the API was down meanwhile. A network or
// server-side RPC failure is now retried in-process by reopening the chain source and projector (what a restart did),
// while any other failure (trust, decoding, store) still stops the indexer.
const refused = () => Object.assign(new TypeError('fetch failed'), { cause: Object.assign(new Error('connect ECONNREFUSED 127.0.0.1:18998'), { code: 'ECONNREFUSED' }) })
const http = (statusCode: number) => new SolanaError(SOLANA_ERROR__RPC__TRANSPORT_HTTP_ERROR, { headers: new Headers(), message: 'x', statusCode })

test('network and server-side RPC failures are transient; trust, decoding and client errors are not', () => {
  assert.equal(transientRpcError(refused()), true)
  for (const code of ['ECONNRESET', 'ETIMEDOUT', 'UND_ERR_SOCKET', 'UND_ERR_CONNECT_TIMEOUT', 'EAI_AGAIN'])
    assert.equal(transientRpcError(Object.assign(new TypeError('fetch failed'), { cause: { code } })), true, code)
  for (const s of [429, 500, 502, 503, 504]) assert.equal(transientRpcError(http(s)), true, String(s))
  for (const s of [400, 401, 403, 404]) assert.equal(transientRpcError(http(s)), false, String(s))
  assert.equal(transientRpcError(new Error('CLUSTER_IDENTITY_MISMATCH')), false)
  assert.equal(transientRpcError(new TypeError('Cannot read properties of undefined')), false)
  assert.equal(transientRpcError(Object.assign(new DOMException('timed out', 'TimeoutError'))), true)
  assert.equal(transientRpcError(undefined), false)
})

function harness(script: (string | Error)[]) {
  const log: string[] = [], waits: number[] = []
  let opened = 0, closed = 0, step = 0
  const stop = new AbortController()
  const open = async () => {
    opened++
    return {
      round: async () => {
        const next = script[step++]
        if (next === undefined) { stop.abort(); return }
        if (next instanceof Error) throw next
        log.push(next)
      },
      close: () => { closed++ },
    }
  }
  const run = () => keepIndexing({ open, signal: stop.signal, intervalMs: 1000, pause: async (ms) => { waits.push(ms) }, log: (s) => log.push(s) })
  return { run, log, waits, counts: () => ({ opened, closed }) }
}

test('a router restart mid-backfill: rounds resume after reopening, with growing waits that reset after a good round', async () => {
  const h = harness(['r1', refused(), http(502), 'r2', refused(), 'r3'])
  await h.run()
  assert.deepEqual(h.log.filter((s) => s.startsWith('r')), ['r1', 'r2', 'r3'])
  // Waits: 1000 after r1; 2000, 4000 for two failures; 1000 after r2; 2000 after the failure; 1000 after r3.
  assert.deepEqual(h.waits, [1000, 2000, 4000, 1000, 2000, 1000])
  // Three failures, each closes the source and opens a fresh one: 1 + 3 opens, all closed at the end.
  assert.deepEqual(h.counts(), { opened: 4, closed: 4 })
  assert.equal(h.log.filter((s) => s.includes('RPC unavailable')).length, 3)
})

test('the wait is capped at 30 s however long the RPC stays down', async () => {
  const h = harness([...Array.from({ length: 8 }, refused), 'ok'])
  await h.run()
  assert.deepEqual(h.waits, [2000, 4000, 8000, 16000, 30000, 30000, 30000, 30000, 1000])
})

test('a non-transient failure stops the indexer (fail closed) and the source is still closed', async () => {
  const h = harness(['r1', new Error('untrusted program data')])
  await assert.rejects(h.run(), /untrusted program data/)
  assert.deepEqual(h.counts(), { opened: 1, closed: 1 })
})

test('reopening itself can fail while the RPC is down; it is retried the same way', async () => {
  let attempts = 0
  const stop = new AbortController(), waits: number[] = []
  const open = async () => {
    attempts++
    if (attempts === 2 || attempts === 3) throw refused()
    return { round: async () => { if (attempts === 1) throw refused(); stop.abort() }, close: () => {} }
  }
  await keepIndexing({ open, signal: stop.signal, intervalMs: 1000, pause: async (ms) => { waits.push(ms) }, log: () => {} })
  assert.equal(attempts, 4)
  assert.deepEqual(waits, [2000, 4000, 8000])
})

test('a failure while opening the very first time is not retried: startup checks keep failing closed', async () => {
  await assert.rejects(keepIndexing({ open: async () => { throw refused() }, signal: new AbortController().signal, intervalMs: 1000,
    pause: async () => {}, log: () => {} }), /fetch failed/)
})
