import { test } from 'node:test';
import assert from 'node:assert/strict';
import { nextFair } from '../src/native/spot-follow.js';

// Monad maker parity: 4 ticks per 100 claims (100,000 lots) of net demand, at most 10 per round, within [30, 970].
const p = { openTick: 500n, stepTicks: 4n, perLots: 100_000n, maxMoveTicks: 10n, minTick: 30n };

test('the centre follows the owner journey: buy 175 YES on the perp, then sell 100 back, then a big YES run hits the per-round and range limits', () => {
  let s = nextFair(undefined, 0n, p);                 // first round: opens at 0.500, records holdings
  assert.deepEqual([s.fair, s.move], [500n, 0n]);
  s = nextFair(s, -175_000n, p);                      // makers now short 175 claims: 175 × 4 / 100 = 7 ticks up
  assert.deepEqual([s.fair, s.move], [507n, 7n]);
  s = nextFair(s, -75_000n, p);                       // user sold 100 back: −4 ticks
  assert.deepEqual([s.fair, s.move], [503n, -4n]);
  s = nextFair(s, -1_075_000n, p);                    // 1,000 claims of YES demand would be 40 ticks; capped at 10
  assert.deepEqual([s.fair, s.move], [513n, 10n]);
  const t = nextFair({ fair: 965n, heldLots: 0n }, -500_000n, p);                      // +10 wanted, range top is 970
  assert.deepEqual([t.fair, t.move], [970n, 5n]);
  assert.equal(nextFair({ fair: 500n, heldLots: 0n }, -12_500n, p).move, 1n);  // 0.5 tick rounds away from zero
  assert.equal(nextFair({ fair: 500n, heldLots: 0n }, 12_500n, p).move, -1n);
});

test('small demand is carried between rounds: five 5-claim YES buys (0.2 tick each) move the centre one tick, not zero', () => {
  let s = nextFair(undefined, 0n, p);
  const moves: bigint[] = [];
  for (let i = 1n; i <= 5n; i++) { s = nextFair(s, -5_000n * i, p); moves.push(s.move); }
  // Cumulative 0.2, 0.4, 0.6 → 1 tick (half away from zero), then the −0.4 carry absorbs the next two 0.2s.
  assert.deepEqual(moves, [0n, 0n, 1n, 0n, 0n]);
  assert.equal(s.fair, 501n);
  // 25 claims in total is exactly 1 tick (4 per 100): nothing left over.
  assert.equal(s.carry, 0n);
});
