import assert from 'node:assert/strict'
import { test } from 'node:test'
import { EROS_ORACLE_PROGRAM_ADDRESS } from '@eros/solana-clients/oracle'
import { panelCompletion, SolanaPanelSubmissions } from '../src/solana-submissions.js'
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { createNoopSigner } from '@solana/kit'
import { loadGas } from '@eros-oracle/oracle-sdk'
import { solanaWatchdogChain } from '../../watchdog/src/solana-chain.js'
import { Watchdog } from '../../watchdog/src/watchdog.js'
import { solanaPanelChain } from '../src/solana-chain.js'
import { SolanaServiceStore } from '../../local-integration/src/solana-store.js'
import { ProgramEventScanner, type TxRecord } from '@eros/solana-tx'
import { SolanaLocalReadModel } from '../../local-integration/src/solana-read-model.js'

const market = `0x${'01'.repeat(32)}` as const
const evidence = `0x${'02'.repeat(32)}` as const
const base: any = { id: market, phase: 2, evidenceHash: evidence, evidenceURI: 'eros-snapshot:test', route: 'Review', outcomes: [], calibratedBps: [], scan: { flags: 0, findings: [] } }
const receipt: any = { id: 'signature', slot: 5n, events: [{ programAddress: EROS_ORACLE_PROGRAM_ADDRESS, name: 'PanelResultAccepted', data: { marketId: Uint8Array.from({ length: 32 }, () => 1), phase: 2, evidenceHash: Uint8Array.from({ length: 32 }, () => 2) } }] }

test('panel_completion_requires_matching_finalized_success', () => {
  const record = { status: 'finalized', outcome: 'succeeded', receipt } as TxRecord
  for (const patch of [{ marketId: new Uint8Array(32) }, { phase: 1 }, { evidenceHash: new Uint8Array(32) }]) {
    assert.throws(() => panelCompletion({ ...record, receipt: { ...receipt, events: [{ ...receipt.events[0], data: { ...receipt.events[0].data, ...patch } }] } }, EROS_ORACLE_PROGRAM_ADDRESS, base), /matching PanelResultAccepted/)
  }
  assert.throws(() => panelCompletion({ ...record, receipt: { ...receipt, events: [] } }, EROS_ORACLE_PROGRAM_ADDRESS, base), /matching PanelResultAccepted/)
  assert.equal(panelCompletion({ ...record, status: 'confirmed' }, EROS_ORACLE_PROGRAM_ADDRESS, base), 'pending')
  assert.equal(panelCompletion({ ...record, outcome: 'failed' }, EROS_ORACLE_PROGRAM_ADDRESS, base), 'reverted')
})


for (const failed of [false, true]) test(`watchdog_evaluates_new_proposal_and_deduplicates_restart_failed_dispute_${failed}`, async () => {
  const dir = mkdtempSync(join(tmpdir(), 'cp10-watchdog-'))
  let scanned = false, evaluated = 0, resumed = 0
  const failedRecord: any = { id: 'dispute:old', status: 'finalized', outcome: 'failed', signature: 'failed-signature' }
  const scanner: any = { async scan(process: any) {
    if (!scanned) {
      await process({ slot: 1n, signature: 'proposal', events: [{ id: 'proposal:0', index: 0, event: { programAddress: EROS_ORACLE_PROGRAM_ADDRESS,
        name: 'ProposalRecorded', data: { marketId: new Uint8Array(32).fill(1), outcome: 1, path: 3, evidenceHash: new Uint8Array(32).fill(2), attempt: 1, evidenceUri: new Uint8Array() } } }] })
      scanned = true
    }
  } }
  const registry: any = { async now() { return 100n }, async core() { return { uma: { livenessL1: 3600n, livenessAuto: 3600n, livenessReviewed: 7200n } } },
    async account() { return { key: EROS_ORACLE_PROGRAM_ADDRESS, sets: 1, lastHeartbeat: 100n, ledgers: [0n, 100n] } } }
  const create = () => {
    const chain = solanaWatchdogChain({ registry, scanner, signer: createNoopSigner(EROS_ORACLE_PROGRAM_ADDRESS), path: join(dir, 'events.json'), scope: 'test',
      journal: { list: () => failed ? [failedRecord] : [], pending: () => [], get: () => undefined } as any,
      tx: { async resume() { resumed++; return failedRecord } } as any })
    const watchdog = new Watchdog({ chain, gas: loadGas(), page: async () => {}, model: { model: 'test', loadSnapshot: async () => null } })
    watchdog.check = async () => { evaluated++; return { kind: 'AGREE', reason: 'independent fixture verdict', signals: [] } }
    return { chain, watchdog }
  }
  try {
    let { chain, watchdog } = create()
    const first = await watchdog.tick()
    assert.equal(first.checked.length, 1)
    // Solana entry point acknowledges completed checks after policy processing.
    for (const row of first.checked) (chain as any).acknowledge?.(row.proposal)
    ;({ chain, watchdog } = create())
    assert.equal((await watchdog.tick()).checked.length, 0)
    assert.equal(evaluated, 1)
    assert.equal(resumed, 0)
  } finally { rmSync(dir, { recursive: true, force: true }) }
})

test('solana_panel_watched_markets_drop_resolved_entries_after_restart', async () => {
  const dir = mkdtempSync(join(tmpdir(), 'cp10-panel-watch-'))
  let to = 4
  const scanner: any = { async scan(process: any) { await process({ events: [{ event: { programAddress: EROS_ORACLE_PROGRAM_ADDRESS, name: 'StateChanged', data: { marketId: new Uint8Array(32).fill(1), to } } }] }) } }
  const create = () => solanaPanelChain({} as any, scanner, { path: join(dir, 'markets.json'), scope: 'test' })
  try {
    assert.deepEqual(await create().stateChanges(), [{ id: market, to: 4 }])
    to = 10 // OracleTypes.RState.Final (CP07)
    assert.deepEqual(await create().stateChanges(), [])
    assert.deepEqual(await create().stateChanges(), [])
  } finally { rmSync(dir, { recursive: true, force: true }) }
})

test('solana_service_store_appends_durably_and_reopens_legacy_state', () => {
  const dir = mkdtempSync(join(tmpdir(), 'cp10-store-')), path = join(dir, 'events.json')
  try {
    writeFileSync(path, JSON.stringify({ version: 1, scope: 'test', values: { old: { value: 1 } } }) + '\n', { mode: 0o600 })
    const store = new SolanaServiceStore<{ value: number }>(path, 'test')
    store.set('new', { value: 2 })
    const before = readFileSync(path, 'utf8')
    store.set('new', { value: 3 })
    const after = readFileSync(path, 'utf8')
    assert.ok(after.startsWith(before), 'an update appends instead of rewriting history')
    assert.deepEqual(new SolanaServiceStore(path, 'test').entries(), [['old', { value: 1 }], ['new', { value: 3 }]])
    assert.throws(() => new SolanaServiceStore(path, 'another-chain'), /scope/)
  } finally { rmSync(dir, { recursive: true, force: true }) }
})


test('local_activity_pages_preserve_lagging_readers_and_restart', async t => {
  const dir = mkdtempSync(join(tmpdir(), 'cp10-activity-'))
  const path = join(dir, 'events.json')
  try {
    const store = new SolanaServiceStore(path, 'test')
    // CP10's localeCompare ordering is a:0 before B:0, unlike SQLite BINARY.
    for (const [id, slot] of [['sig1:0', '1'], ['a:0', '2'], ['B:0', '2'], ['sig3:0', '3']]) {
      store.set(id, { id, signature: id.split(':')[0], slot, programAddress: EROS_ORACLE_PROGRAM_ADDRESS, name: 'StateChanged', data: {} })
    }
    t.mock.method(ProgramEventScanner.prototype, 'scan', async () => ({ transactions: 0, events: 0 }))
    const service: any = { dir, scope: 'test', rpc: { getSlot: () => ({ send: async () => 3n }) }, journal: { identity: { genesisHash: 'test' }, cursor: () => ({ signature: 'sig3', slot: 3n }) },
      manifest: { programs: { oracle: { deploySlot: '0' }, engine: { deploySlot: '0' } } } }
    const events = async (after?: string) => { const model = new SolanaLocalReadModel(service); try { return await model.events(after) } finally { model.close() } }
    const page = await events('a:0')
    assert.deepEqual(page.records.map(row => row.id), ['B:0', 'sig3:0'])
    assert.equal(page.nextCursor, 'sig3:0')
    assert.equal((await events()).records[0].id, 'sig1:0')
    assert.deepEqual((await events('a:0')).records, page.records)
    assert.equal((await events('sig3:0')).records.length, 0)
    assert.deepEqual((await events('sig1:0')).records.map(row => row.id), ['a:0', 'B:0', 'sig3:0'])
  } finally { rmSync(dir, { recursive: true, force: true }) }
})


test('panel_finalized_failure_is_recorded_once_and_terminal_across_restart', async () => {
  const dir = mkdtempSync(join(tmpdir(), 'cp10-panel-failure-'))
  let resumed = 0
  const record = { status: 'finalized', outcome: 'failed', signature: 'failed-panel' } as TxRecord
  const create = () => new SolanaPanelSubmissions({ path: join(dir, 'submissions.json'), scope: 'test', program: EROS_ORACLE_PROGRAM_ADDRESS,
    journal: { get: () => record }, tx: { async resume() { resumed++; return record }, async submit() { throw new Error('must not resubmit') } },
    now: async () => 100n, instructions: async () => [] })
  try {
    create().prepare('l2:1:1', base, { marketId: market, phase: 2, attempt: 1, labels: [1, 1, 1], calibratedBps: [9500, 9500, 9500],
      evidenceHash: evidence, evidenceURIHash: evidence, gateHash: evidence, flags: 0, trustSetId: 1, deadline: 200n })
    assert.equal((await create().resume(market)).confirmed, false)
    assert.equal(create().read(market)!.status, 'reverted')
    assert.equal(create().read(market)!.transactionStatus, 'finalized')
    assert.equal((await create().resume(market)).signature, 'failed-panel')
    assert.equal(resumed, 1)
  } finally { rmSync(dir, { recursive: true, force: true }) }
})
