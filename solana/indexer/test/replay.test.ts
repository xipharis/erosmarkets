// CP11 task 4 (backfill and replay) on the service entry point, without a validator. `--replay` resets two durable
// stores: the entity database and the scanner journal (cursors). These tests interrupt that reset and check the
// next start, and check that a replay refused at verification leaves the last usable projection alone.
// Expected states are the definition of a safe reset: either both stores are gone (the next round backfills from
// deploySlot) or both are untouched; never an empty database paired with advanced cursors.
import assert from 'node:assert/strict'
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { test } from 'node:test'
import { prepareStores, replayMarker, run, wipe, type Args } from '../src/main.ts'

const setup = () => {
  const dir = mkdtempSync(join(tmpdir(), 'cp11-replay-'))
  const db = join(dir, 'index.sqlite'), journal = join(dir, 'journal.sqlite')
  // Stand-ins with recognisable content: an indexed database and a journal whose cursors have advanced.
  writeFileSync(db, 'indexed rows'); writeFileSync(journal, 'cursors at slot 900')
  const args = { store: { kind: 'sqlite' as const, path: db }, journal }
  return { dir, db, journal, args }
}

// Replay interrupted after the journal is deleted and before the database is: the next start (without --replay)
// finishes the reset before anything is read or served.
test('interrupted_replay_is_completed_on_next_start', async () => {
  const s = setup()
  try {
    const remove = (f: string) => { if (f === s.db) throw new Error('killed mid-replay'); rmSync(f) }
    await assert.rejects(wipe(s.args, remove), /killed mid-replay/)
    assert.equal(existsSync(replayMarker(s.journal)), true, 'the marker survives the interruption')
    assert.equal(existsSync(s.journal), false, 'cursors are deleted first')
    assert.equal(existsSync(s.db), true)

    let verified = 0
    const reset = await prepareStores({ ...s.args, replay: false }, async () => { verified++ })
    assert.equal(reset, true)
    assert.equal(verified, 1, 'the chain source is verified before the reset is finished')
    assert.deepEqual([existsSync(s.db), existsSync(s.journal), existsSync(replayMarker(s.journal))], [false, false, false])
  } finally { rmSync(s.dir, { recursive: true, force: true }) }
})

// The other ordering of the old bug: the database deleted, the process killed before the journal. With the marker
// written first, the next start still deletes the advanced cursors rather than serving an empty projection.
test('interrupted_replay_never_keeps_advanced_cursors', async () => {
  const s = setup()
  try {
    const remove = (f: string) => { if (f === s.journal) throw new Error('killed mid-replay'); rmSync(f) }
    await assert.rejects(wipe(s.args, remove), /killed mid-replay/)
    assert.equal(existsSync(replayMarker(s.journal)), true)
    await prepareStores({ ...s.args, replay: false }, async () => {})
    assert.deepEqual([existsSync(s.db), existsSync(s.journal), existsSync(replayMarker(s.journal))], [false, false, false])
  } finally { rmSync(s.dir, { recursive: true, force: true }) }
})

// A replay whose verification fails (here: an invalid manifest, through the real `run`) deletes nothing and leaves
// no marker; and an ordinary start with no marker never resets or verifies early.
test('replay_refused_at_verification_keeps_last_projection', async () => {
  const s = setup()
  try {
    const manifest = join(s.dir, 'manifest.json'), trust = join(s.dir, 'trust.json')
    writeFileSync(manifest, JSON.stringify({ not: 'a manifest' })); writeFileSync(trust, '{}')
    const args: Args = { rpc: 'http://127.0.0.1:9', manifest, trust, chainId: 1, journal: s.journal, store: s.args.store, intervalMs: 1, once: true, replay: true }
    await assert.rejects(run(args, () => {}))
    assert.equal(readFileSync(s.db, 'utf8'), 'indexed rows')
    assert.equal(readFileSync(s.journal, 'utf8'), 'cursors at slot 900')
    assert.equal(existsSync(replayMarker(s.journal)), false)

    let verified = 0
    assert.equal(await prepareStores({ ...s.args, replay: false }, async () => { verified++ }), false)
    assert.equal(verified, 0)
    assert.equal(readFileSync(s.db, 'utf8'), 'indexed rows')
  } finally { rmSync(s.dir, { recursive: true, force: true }) }
})
