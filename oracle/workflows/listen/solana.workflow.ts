import assert from 'node:assert/strict'
import { createHash } from 'node:crypto'
import { mkdtempSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { test } from 'node:test'
import { EROS_ORACLE_PROGRAM_ADDRESS } from '@eros/solana-clients/oracle'
import { SolanaResolutionListener } from './solana.js'
import { creHttpRequest } from './solana-http.js'
import { generatePrivateKey, privateKeyToAccount } from 'viem/accounts'
import { verifyMessage, type Hex } from 'viem'

test('cre_durable_intake_duplicate_and_restart_noop', async () => {
  const dir = mkdtempSync(join(tmpdir(), 'cp10-cre-'))
  const id = new Uint8Array(32).fill(1)
  const auth = privateKeyToAccount(generatePrivateKey())
  let calls = 0, accepted = false
  const delivered: any = { signature: 'request-signature', slot: 1n, events: [{ id: 'request-signature:0', index: 0,
    event: { programAddress: EROS_ORACLE_PROGRAM_ADDRESS, name: 'ResolutionRequested', data: { marketId: id, requestedAt: 100n, requestCount: 1 } } }] }
  const reader: any = { async job() { return { state: accepted ? 7 : 3, requestCount: 1, requestedAt: 100n, specHash: 'spec', feed: { urlTemplate: 'https://example.test' }, allowList: ['example.test'] } } }
  const create = () => new SolanaResolutionListener({ path: join(dir, 'queue.json'), scope: 'local:cre', program: EROS_ORACLE_PROGRAM_ADDRESS,
    reader, async trigger(payload) {
      calls++; assert.equal(payload.requestCount, 1); assert.equal(payload.marketId, `0x${'01'.repeat(32)}`)
      const request = await creHttpRequest(payload, 'ab'.repeat(32), auth)
      const [header, claims, signature] = request.token.split('.')
      assert.deepEqual(JSON.parse(Buffer.from(header, 'base64url').toString()), { alg: 'ETH', typ: 'JWT' })
      const decoded = JSON.parse(Buffer.from(claims, 'base64url').toString())
      assert.equal(decoded.digest, `0x${createHash('sha256').update(request.body).digest('hex')}`)
      assert.equal(decoded.iss, auth.address); assert.equal(decoded.exp - decoded.iat, 300)
      const parsed = JSON.parse(request.body)
      assert.deepEqual(Object.keys(parsed), ['id', 'jsonrpc', 'method', 'params'])
      assert.deepEqual(Object.keys(parsed.params.input), ['allowList', 'eventId', 'feed', 'marketId', 'requestCount', 'requestedAt', 'specHash'])
      assert.equal(await verifyMessage({ address: auth.address, message: `${header}.${claims}`,
        signature: `0x${Buffer.from(signature, 'base64url').toString('hex')}` as Hex }), true)
      accepted = true; throw new Error('lost HTTP response after report landed')
    } })
  try {
    await create().intake(delivered)
    await create().intake(delivered)
    assert.equal(create().pending().length, 1)
    await assert.doesNotReject(create().process())
    assert.equal(create().pending().length, 1)
    assert.ok(create().pending()[0].retryAt! > Date.now())
    await create().process()
    await create().intake(delivered)
    await create().process()
    assert.equal(create().pending().length, 0)
    assert.equal(calls, 1)
  } finally { rmSync(dir, { recursive: true, force: true }) }
})


test('cre_trigger_failure_retries_durably_without_blocking_the_next_request', async () => {
  const dir = mkdtempSync(join(tmpdir(), 'cp10-cre-isolation-'))
  const called: string[] = []
  const complete = new Set<string>()
  const first = `0x${'01'.repeat(32)}`, second = `0x${'02'.repeat(32)}`
  const create = () => new SolanaResolutionListener({ path: join(dir, 'queue.json'), scope: 'local:cre', program: EROS_ORACLE_PROGRAM_ADDRESS,
    reader: { async job(id) { return { state: complete.has(id) ? 7 : 3, requestCount: 1, requestedAt: 100n, specHash: 'spec', feed: {} as any, allowList: [] } } },
    async trigger(payload) { called.push(payload.marketId); if (payload.marketId === first) throw new Error('HTTP unavailable'); complete.add(payload.marketId) } })
  try {
    await create().intake({ signature: 'requests', slot: 1n, events: [1, 2].map((n, index) => ({ id: `requests:${index}`, index,
      event: { programAddress: EROS_ORACLE_PROGRAM_ADDRESS, name: 'ResolutionRequested', data: { marketId: new Uint8Array(32).fill(n), requestedAt: 100n, requestCount: 1 } } })) } as any)
    await assert.doesNotReject(create().process())
    assert.deepEqual(called, [first, second])
    assert.deepEqual(create().pending().map(r => r.marketId), [first])
    assert.ok(create().pending()[0].retryAt! > Date.now())
    await create().process()
    assert.deepEqual(called, [first, second])
  } finally { rmSync(dir, { recursive: true, force: true }) }
})
