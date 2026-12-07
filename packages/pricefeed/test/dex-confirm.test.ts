import assert from 'node:assert/strict';
import test from 'node:test';
import { confirmByPolling } from '../src/native/dex-chain.js';

// CP14 devnet: the spot CLI confirmed through web3.js websockets, which the HTTP-only RPC router (port + 1) does not
// serve, so every landed transaction was reported "expired". Confirmation is now HTTP polling of signature statuses.
type Status = { err: unknown; confirmationStatus?: string } | null;
function fakeRpc(statuses: Status[], heights: number[]) {
  const calls = { status: 0, height: 0 };
  return { calls, rpc: {
    getSignatureStatuses: async (sigs: string[]) => {
      assert.deepEqual(sigs, ['sig']);
      return { value: [statuses[Math.min(calls.status++, statuses.length - 1)] as Status] };
    },
    getBlockHeight: async () => heights[Math.min(calls.height++, heights.length - 1)] as number,
  } };
}
const noSleep = async () => {};

test('send then poll: pending, processed, then confirmed returns the signature', async () => {
  const { rpc, calls } = fakeRpc([null, { err: null, confirmationStatus: 'processed' }, { err: null, confirmationStatus: 'confirmed' }], [100]);
  assert.equal(await confirmByPolling(rpc, 'sig', 150, noSleep), 'sig');
  assert.equal(calls.status, 3);
});

test('a finalized status also counts as confirmed', async () => {
  const { rpc } = fakeRpc([{ err: null, confirmationStatus: 'finalized' }], [100]);
  assert.equal(await confirmByPolling(rpc, 'sig', 150, noSleep), 'sig');
});

test('a landed transaction that failed on chain throws with its error', async () => {
  const { rpc } = fakeRpc([null, { err: { InstructionError: [0, { Custom: 6001 }] }, confirmationStatus: 'confirmed' }], [100]);
  await assert.rejects(confirmByPolling(rpc, 'sig', 150, noSleep), /Transaction failed sig .*6001/);
});

test('no status once the blockhash expires: one final status read, then expired', async () => {
  const { rpc, calls } = fakeRpc([null], [140, 149, 150, 151]);
  await assert.rejects(confirmByPolling(rpc, 'sig', 150, noSleep), /sig has expired: block height exceeded/);
  assert.equal(calls.height, 4);
  assert.equal(calls.status, 5); // four polls (the fourth sees height 151 > 150) plus the final read
});

test('a transaction that lands in the last valid block is not reported expired', async () => {
  const { rpc } = fakeRpc([null, null, { err: null, confirmationStatus: 'confirmed' }], [149, 151]);
  assert.equal(await confirmByPolling(rpc, 'sig', 150, noSleep), 'sig');
});
