import { test } from 'bun:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { createSolanaRiskPreview, SolanaAccountingReplay } from '../src/solana'
import { address, getI256Encoder, getU256Encoder } from '@solana/kit'

test('solana_accounting_and_settlement_use_the_cp02_kernel_with_full_width_values', () => {
  const preview = createSolanaRiskPreview(readFileSync(new URL('../../../solana/clients/preview-math/pkg/eros_math_wasm_bg.wasm', import.meta.url)))
  // risk_spec worked bilateral ledger: 1,000 claims, cash -480/700 USDC.
  const Q = 10n ** 18n
  for (const [priceWad, alice, bob] of [[0n, 0n, 700_000_000n], [Q, 520_000_000n, 0n], [Q / 2n, 20_000_000n, 200_000_000n]]) {
    const a = preview.settlement({ lots: 1_000_000n, cashQ: -480_000_000n * Q, priceWad })
    const b = preview.settlement({ lots: -1_000_000n, cashQ: 700_000_000n * Q, priceWad })
    assert.equal(a.payoutAtoms, alice)
    assert.equal(b.payoutAtoms, bob)
    assert.equal(a.e0Q, -480_000_000n * Q)
    assert.equal(a.e1Q, 520_000_000n * Q)
  }
  const wide = (1n << 160n) + 17n
  assert.equal(preview.settlement({ lots: 0n, cashQ: wide, priceWad: 0n }).rawClaimQ, wide)
  assert.equal(preview.settlement({ lots: 0n, cashQ: Q - 1n, priceWad: 0n }).payoutAtoms, 0n)
  const owner = address(JSON.parse(readFileSync(new URL('../../../solana/idl/eros_engine.json', import.meta.url), 'utf8')).address)
  const replay = new SolanaAccountingReplay()
  const signed = getI256Encoder().encode
  const unsigned = getU256Encoder().encode
  replay.applyEngineEvent({ __kind: 'AccountBalance', owner, positionLots: 17n, cashQ: signed(-10421n * Q), fundingCheckpointQ: signed(0n) })
  replay.applyEngineEvent({ __kind: 'MarketBalance', allocationQ: unsigned(100n * Q), reserveLots: -17n,
    reserveCashQ: signed(10521n * Q), protocolFeeQ: unsigned(0n), keeperPayableQ: unsigned(0n),
    fundingClearingQ: signed(0n), fundingCushionQ: unsigned(0n), fundingBudgetQ: unsigned(0n), oiAllLots: unsigned(17n) })
  assert.equal(replay.accounts.has(owner), true)
  assert.equal(replay.accounts.has(owner.toLowerCase()), false)
  assert.deepEqual(replay.reconcileLive(), { cashDifferenceQ: 0n, netPositionLots: 0n })
})
