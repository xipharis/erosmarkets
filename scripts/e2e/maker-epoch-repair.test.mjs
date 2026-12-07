import { test } from 'node:test';
import assert from 'node:assert/strict';
import { repairReceiptOutcome, makerOwnerOrder, makerLoopDelay, simulateEpochRepair } from './maker-epoch-repair.mjs';
const pending = { action: 'epochRepair', functionName: 'batch', hash: '0xquote', cancelIds: [17], side: 'buy', epoch: '8', tick: 85, size: '2000000' };
const place = { kind: 2, isBuy: true, reduceOnly: false, tick: 85, size: 2000000n, maxFills: 8, expiryBlock: 0 };
const cancelled = { eventName: 'OrderCancelled', args: { id: 17, size: 2000000n, reason: 0 } };
const placed = { eventName: 'OrderPlaced', args: { id: 16777233, trader: 1, tick: 85, size: 2000000n, flags: 5 } };
const input = { pending, events: [cancelled, placed], orders: [{ size: 0n, flags: 0 }], trader: 1, owner: 'owner', at: 1000 };

test('unsigned crossing selects cancel-only fallback while RPC and owner errors stop', async () => {
  assert.equal(await simulateEpochRepair(async () => ({ result: [0] })), null);
  assert.equal(await simulateEpochRepair(async () => { throw { cause: { data: { errorName: 'PostOnlyCrosses' } } }; }), null);
  assert.deepEqual(await simulateEpochRepair(async () => ({ result: [123] })), { result: [123] });
  await assert.rejects(simulateEpochRepair(async () => { throw Error('RPC_POOL_UNAVAILABLE'); }), /RPC_POOL_UNAVAILABLE/);
  await assert.rejects(simulateEpochRepair(async () => { throw Object.assign(Error('NotOwner'), { data: { errorName: 'NotOwner' } }); }), /NotOwner/);
  await assert.rejects(simulateEpochRepair(async () => ({ result: [] })), /SIMULATION_MISMATCH/);
});

test('atomic repair proves both old generation removal and exact new post-only quote', () => {
  const result = repairReceiptOutcome(input);
  assert.deepEqual(result.cleanup.cancelIds, [17]);
  assert.equal(result.quote.kind, 'completed');
  assert.equal(result.quote.record.orderId, 16777233);
  assert.throws(() => repairReceiptOutcome({ ...input, orders: [{ size: 1n, flags: 5 }] }), /STILL_LIVE/);
  assert.throws(() => repairReceiptOutcome({ ...input, events: [cancelled, { ...placed, args: { ...placed.args, trader: 2 } }] }), /PLACEMENT_MISMATCH/);
  assert.throws(() => repairReceiptOutcome({ ...input, events: [cancelled, { ...placed, args: { ...placed.args, size: 1n } }] }), /PLACEMENT_MISMATCH/);
});

test('post-only crossing after simulation retains cancellation and rejected quote without another signed nonce', () => {
  const result = repairReceiptOutcome({ ...input, events: [cancelled] });
  assert.deepEqual(result.cleanup.removedIds, [17]);
  assert.equal(result.quote.kind, 'rejected');
  assert.equal(result.quote.record.reason, 'post-only-skipped');
  assert.equal(result.quote.record.hash, pending.hash);
  assert.equal(result.cleanup.hash, pending.hash);
  assert.throws(() => repairReceiptOutcome({ ...input, events: [{ ...cancelled, args: { ...cancelled.args, id: 18 } }] }), /CANCEL_MISMATCH/);
});

test('a finalized owner yields to its peer; pending outbox reconciliation avoids the idle delay', () => {
  const owners = [['buy', 'alice'], ['sell', 'bob']];
  assert.deepEqual(makerOwnerOrder(owners, 'sell'), [owners[1], owners[0]]);
  assert.deepEqual(makerOwnerOrder(owners, 'buy'), owners);
  assert.equal(makerLoopDelay({ pending: true, progressed: false }), 1000);
  assert.equal(makerLoopDelay({ pending: false, progressed: true }), 0);
  assert.equal(makerLoopDelay({ pending: false, progressed: false }), 3000);
});
