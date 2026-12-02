import assert from 'node:assert/strict';
import { test } from 'node:test';
import { runEvmTradeJourney, runSolanaTradeJourney } from './journeys.js';

// Written before implementation. Expectations are hand arithmetic: one USDC
// deposited and allocated; a passive two-lot bid at tick 500 never fills.
// Cancel and release recover all 1,000,000 atoms, then withdrawal restores the
// original token balance. Network fees use native currency, not collateral.
// Event counts, by hand from the eros-risk/eros-book emit sites (the EVM engine
// emits the same events in the same order, SD-09). Activation with zero OI
// stops the funding epoch, so no call emits FundingAdvanced. AB = AccountBalance,
// AS = AccountSynced, MB = MarketBalance, RC = ReservationChanged.
//   deposit  Deposit                                                    1
//   allocate AccountRegistered, touch AB+AS, coverage MB, AB,
//            CashAllocated, Allocation (vault)                          7
//   place    touch AB+AS + first-epoch RC; permit reserve AB+AS+MB;
//            rest RC; OrderPlaced                                       8
//   cancel   OrderCancelled; touch AB+AS; reservation AB+AS+MB; RC      7
//   release  touch AB+AS; AB; MB; Released (vault)                      5
//   withdraw (no event)                                                 0
// Solana also sends submitObservation (ObservationAccepted, 1) before the
// subscription and cancelAll (touch AB+AS, RC, AllOrdersCancelled, 4) after it:
//   8 transactions; 1+1+7+8+7+5+0+4 = 33 decoded; subscription deposit..withdraw = 28.
// EVM sends approve (Approval, 1) first and no cancelAll: 7 transactions. Its
// receipts decode only the called contract's ABI: approve 1, deposit 1 (not the
// token Transfer), allocate 1 (Allocation only), place 8, cancel 7, release 4
// (not the vault's Released), withdraw 0 = 22. The engine-address subscription
// sees allocate 6 + place 8 + cancel 7 + release 4 = 25.
for (const [chain, run, transactions, decoded, subscribed] of [
  ['solana', runSolanaTradeJourney, 8, 33, 28],
  ['evm', runEvmTradeJourney, 7, 22, 25],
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
    assert.equal(result.confirmedTransactions, transactions);
    assert.equal(result.decodedEvents, decoded);
    assert.equal(result.subscriptionEvents, subscribed);
    assert.equal(result.eventsAfterUnsubscribe, 0);
    if (chain === 'solana') assert.equal(result.returnDataChecked, true);
  });
}
