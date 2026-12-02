import assert from 'node:assert/strict'
import { test } from 'node:test'
import { EROS_ORACLE_PROGRAM_ADDRESS } from '@eros/solana-clients/oracle'
import type { TxRecord } from '@eros/solana-tx'
import { panelCompletion } from '../src/solana-submissions.js'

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
