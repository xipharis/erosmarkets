import assert from 'node:assert/strict';
import { test } from 'node:test';
import { parseHeartbeat, recordHeartbeat, readActivity, ACTIVITY_TTL_SECONDS } from '../src/lib/market-activity.ts';
const A = '6wp4BTghhn55hGXWLsjLbZNWT7viRqN5P2NcG7XSEAWJ', B = 'H2GrtAMYgZvZGFdK6N5j12f4eAGGegmzb6Z3cxF5fofZ'; // base58 market accounts
function memory() {
  const rows = new Map(), sets = [];
  return { rows, sets, get: async k => rows.get(k), set: async (k, v, o) => { sets.push(o); rows.set(k, v); } };
}
test('only exact listed engines are accepted', () => {
  assert.equal(parseHeartbeat({ engine: A }, [A]), A.toLowerCase());
  for (const body of [null, {}, { engine: 5 }, { engine: B }, { engine: A + '00' }]) assert.equal(parseHeartbeat(body, [A]), undefined);
});
test('heartbeats expire with the idle timeout and read back per engine', async () => {
  const cache = memory();
  await recordHeartbeat(cache, A.toLowerCase(), 1234);
  assert.equal(cache.sets[0].ttl, ACTIVITY_TTL_SECONDS);
  assert.deepEqual(await readActivity(cache, [A, B]), { engines: { [A.toLowerCase()]: 1234, [B.toLowerCase()]: null } });
  cache.rows.set(`market-activity:${B}`, 'bad');
  assert.equal((await readActivity(cache, [B])).engines[B.toLowerCase()], null);
});
