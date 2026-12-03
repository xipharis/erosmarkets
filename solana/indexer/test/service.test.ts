// The service loop's wait between rounds (src/main.ts): a long-running indexer completes many polls, so a wait that
// ends normally must not leave its abort listener behind, and a shutdown must still end the current wait at once.
import assert from 'node:assert/strict'
import { getEventListeners } from 'node:events'
import { test } from 'node:test'
import { pause } from '../src/main.ts'

test('poll_waits_leave_no_listeners_and_shutdown_is_prompt', async () => {
  const stop = new AbortController()
  for (let i = 0; i < 50; i++) await pause(1, stop.signal)
  assert.equal(getEventListeners(stop.signal, 'abort').length, 0, 'completed waits leave no abort listener')
  const started = Date.now()
  const waiting = pause(60_000, stop.signal)
  stop.abort()
  await waiting
  assert.ok(Date.now() - started < 1_000, 'shutdown ends the current wait at once')
  assert.equal(getEventListeners(stop.signal, 'abort').length, 0)
  await pause(60_000, stop.signal) // an already-stopped service does not wait
})
