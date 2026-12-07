import { test } from 'node:test';
import assert from 'node:assert/strict';
import { followPolicy, nextFair } from '../src/native/spot-follow.js';
import { spotLadder } from '../src/native/dex-spot.js';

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

// Demo book (owner, 2026-12-07): Buy YES + Buy NO = $1 and a small trade moves the price. Each book quotes 10 levels of
// 1 claim, 2 ticks apart; the best ask sits at the centre and the best bid 2 ticks below it.
const demo = { bidTicks: 2n, askTicks: 0n, lots: 1_000n, levels: 10n, levelTicks: 2n };

test('demo book: the two buy prices add up to $1, a 5-claim YES buy walks the ladder 10 ticks and the re-centre lands where it walked', () => {
  const q = followPolicy(500n, demo, 30n);
  assert.deepEqual(q, { openTick: 500n, stepTicks: 2n, perLots: 1_000n, maxMoveTicks: 20n, minTick: 30n });
  let book = spotLadder(500n, demo);
  assert.deepEqual(book.yes.asks, [500n, 502n, 504n, 506n, 508n, 510n, 512n, 514n, 516n, 518n]);
  assert.deepEqual(book.yes.bids, [498n, 496n, 494n, 492n, 490n, 488n, 486n, 484n, 482n, 480n]);
  assert.equal(book.yes.asks[0]! + book.no.asks[0]!, 1000n);          // Buy YES 0.500 + Buy NO 0.500
  // Buying 5 claims takes the five 1-claim levels 500..508: the best YES ask is 0.510 straight after the trade.
  let s = nextFair(undefined, 0n, q);
  s = nextFair(s, -5_000n, q);                                         // the spot maker holds 5 claims less YES
  assert.deepEqual([s.fair, s.move], [510n, 10n]);
  book = spotLadder(s.fair, demo);
  assert.equal(book.yes.asks[0], 510n);                                // no jump at the re-centre
  assert.deepEqual([book.no.asks[0], book.no.bids[0]], [490n, 488n]);   // NO cheapens by the same 10 ticks
  assert.equal(book.yes.asks[0]! + book.no.asks[0]!, 1000n);
  // Selling 3 back moves it 6 ticks down; half a claim is one tick.
  s = nextFair(s, -2_000n, q);
  assert.deepEqual([s.fair, s.move], [504n, -6n]);
  s = nextFair(s, -2_500n, q);
  assert.deepEqual([s.fair, s.move], [505n, 1n]);
  // 15 claims in one round: 30 ticks wanted, one side's span (20) moves now, the rest carries to the next round.
  s = nextFair(s, -17_500n, q);
  assert.deepEqual([s.fair, s.move], [525n, 20n]);
  s = nextFair(s, -17_500n, q);
  assert.deepEqual([s.fair, s.move], [535n, 10n]);
});

test('demo book: fits the tick range at the centre limits and refuses shapes OpenBook or the book cannot hold', () => {
  for (const fair of [30n, 970n]) {
    const b = spotLadder(fair, demo);
    assert.equal(b.yes.asks[0]! + b.no.asks[0]!, 1000n);
    for (const t of [...b.yes.bids, ...b.yes.asks, ...b.no.bids, ...b.no.asks]) assert.ok(t >= 1n && t <= 999n, `tick ${t}`);
  }
  assert.throws(() => spotLadder(10n, demo), /INVALID_SPOT_QUOTE/);                        // bids would go below tick 1
  assert.throws(() => spotLadder(500n, { ...demo, levels: 13n }), /INVALID_SPOT_QUOTE/);    // 26 orders > 24 seat slots
  assert.throws(() => spotLadder(500n, { ...demo, bidTicks: 0n }), /INVALID_SPOT_QUOTE/);   // bid = ask crosses
  // The original single-level quote is unchanged: 0.48 / 0.52 at 0.500.
  assert.deepEqual(spotLadder(500n, { bidTicks: 20n, askTicks: 20n, lots: 5_000n, levels: 1n, levelTicks: 1n }).yes, { bids: [480n], asks: [520n] });
});
