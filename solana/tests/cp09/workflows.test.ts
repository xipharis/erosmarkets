import assert from 'node:assert/strict';
import { test } from 'node:test';
import { runEvmTradeJourney, runSolanaTradeJourney } from './journeys.js';

// Written before implementation. Expectations are hand arithmetic: one USDC
// deposited and allocated; a passive two-lot bid at tick 500 never fills.
// Cancel and release recover all 1,000,000 atoms, then withdrawal restores the
// original token balance. Network fees use native currency, not collateral.
for (const [chain, run] of [
  ['solana', runSolanaTradeJourney],
  ['evm', runEvmTradeJourney],
] as const) {
  test(`${chain}_adapter_deposit_place_read_cancel_withdraw`, async () => {
    const result = await run();
    assert.equal(result.depositedAtoms, 1_000_000n);
    assert.equal(result.allocatedAtoms, 1_000_000n);
    assert.deepEqual(result.order, { lots: 2n, tick: 500, isBid: true });
    assert.equal(result.orderPresentAfterCancel, false);
    assert.equal(result.freeAtomsAfterRelease, 1_000_000n);
    assert.equal(result.freeAtomsAfterWithdraw, 0n);
    assert.equal(result.finalTokenAtoms, result.initialTokenAtoms);
    assert.ok(result.confirmedTransactions >= 6);
    assert.ok(result.decodedEvents > 0);
    assert.ok(result.subscriptionEvents > 0);
    assert.equal(result.eventsAfterUnsubscribe, 0);
    assert.equal(result.returnDataChecked, true);
  });
}
