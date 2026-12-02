// CP12 workflow test: ticket preview → built instruction → the simulated result matches the preview's margin and
// fees. Runs CP09's real-validator fixture (programs deployed, a market listed and activated, a funded trader)
// with the CP12 runner (`tests/support/cp12-ticket-runner.mts`) in place of CP09's. Needs the private Agave
// validator and a Rust build: opt in with EROS_CP12_VALIDATOR=1 (otherwise skipped, i.e. unverified).
//
// Hand arithmetic for the ticket (two lots, bid at tick 500 on an empty book, post-only, so it rests):
//   bid lots +2; bid value +2 · 500 · Q = 1000 Q (a lot pays 1000 Q; price tick/1000);
//   cash unchanged (nothing fills; a resting order only reserves);
//   reserved fee cap += the preview's fee cap, which is 0: the initial profile has zero trading fee
//   (risk_spec DEC-11; `taker_fee_wad` is zero outside the EVM fee harnesses);
//   margin = the spec envelope by hand, and preview and simulation agree at the margin boundary (see below);
//   the runner first warms the market past exactly-backed bootstrap (DEC-14) until the engine reports a mark,
//   doing the CP10 keeper's duties (epoch rollover, activate_pricing) as they fall due;
//   the real transaction leaves exactly the simulated order sums.
import assert from 'node:assert/strict';
import { execFile } from 'node:child_process';
import { mkdirSync, writeFileSync } from 'node:fs';
import { promisify } from 'node:util';
import { fileURLToPath } from 'node:url';
import { test } from 'node:test';

const root = fileURLToPath(new URL('../../', import.meta.url));
const runner = fileURLToPath(new URL('./support/cp12-ticket-runner.mts', import.meta.url));

test('ticket preview → built place_order → simulated and real account match the preview margin and fees', { timeout: 1_800_000 }, async (t) => {
  if (!process.env.EROS_CP12_VALIDATOR) return t.skip('set EROS_CP12_VALIDATOR=1 (private Agave validator + Rust build): unverified');
  const { stdout } = await promisify(execFile)('cargo', ['+1.96.0', 'test', '--manifest-path', 'solana/Cargo.toml',
    '-p', 'eros-oracle-tests', '--test', 'cp09', '--', '--ignored', '--exact', 'cp09_real_validator_workflows', '--nocapture'], {
    cwd: root, maxBuffer: 50 * 1024 * 1024, timeout: 1_700_000,
    env: { ...process.env, EROS_NATIVE_VALIDATOR: '1', EROS_CP10_RUNNER: runner, CARGO_PROFILE_DEV_DEBUG: '0', CARGO_INCREMENTAL: '0' },
  });
  mkdirSync(`${root}artifacts/port/CP12`, { recursive: true });
  writeFileSync(`${root}artifacts/port/CP12/ticket-workflow.log`, stdout);
  const line = stdout.split('\n').find((l) => l.startsWith('CP09_RESULT:'));
  assert.ok(line, 'the runner reported');
  const r = JSON.parse(line.slice('CP09_RESULT:'.length), (_, v) => (typeof v === 'string' && /^\d+$/.test(v) ? BigInt(v) : v));
  const Q = 10n ** 18n;
  const { preview: p, before: b, simulated: s, real } = r;

  assert.equal(Number(p.rejection), 0, 'the preview accepts the order');
  assert.equal(p.acceptedCapLots, 2n);
  assert.equal(p.markAvailable, true, 'mark available, so the preview computes the IM envelope');
  // The built instruction, simulated: the order rests and the account shows exactly the previewed numbers.
  assert.equal(s.bidLots - b.bidLots, 2n);
  assert.equal(s.bidValueQ - b.bidValueQ, 1000n * Q);
  assert.equal(Number(s.maxBidTick), 500);
  assert.equal(s.cashQ, b.cashQ, 'nothing filled, so cash is unchanged');
  assert.equal(s.feeCapQ - b.feeCapQ, p.feeCapQ, 'reserved fees = preview fee cap');
  assert.equal(p.feeCapQ, 0n, 'DEC-11: zero trading fee in the initial profile');
  // Margin, by hand from the spec envelope (eros-math `im_upper_q`): the larger of the long and short reach, each
  // fully backed at its worst-case loss at mark q (long n·q·1000 Q, short n·(1 − q)·1000 Q). The account view's IM
  // counts positions only, so it is not this comparison.
  assert.equal(p.id.pricingMode, 1, 'past bootstrap (DEC-14): normal pricing with a mark');
  assert.equal(p.fullBackingRequired, true);
  const q = p.id.markWad, WAD = 10n ** 18n;
  const envelope = (long, short) => [long * q * 1000n * Q / WAD, short * (WAD - q) * 1000n * Q / WAD].reduce((a, c) => (a > c ? a : c));
  assert.equal(q, 5n * 10n ** 17n);
  assert.equal(envelope(s.bidLots, s.askLots), 251_000n * Q, 'bids 502, asks 500 at q = 0.5');
  assert.equal(p.requiredImQ, envelope(s.bidLots, s.askLots), 'preview margin = hand arithmetic');
  // At the margin boundary preview and simulation agree. A 1,600-lot bid needs envelope(502 + 1,600) = 1,051,000 Q
  // > the 1,000,000 Q of cash; the preview halves it to what fits (800 lots: 651,000 Q), and the simulated place
  // rests exactly the preview's accepted lots.
  const bnd = r.boundary;
  assert.ok(envelope(real.bidLots + 1600n, real.askLots) > b.cashQ);
  assert.equal(Number(bnd.rejection), 0);
  assert.ok(bnd.acceptedCapLots < 1600n && envelope(real.bidLots + bnd.acceptedCapLots, real.askLots) <= b.cashQ,
    'the preview admits only what the cash backs');
  assert.equal(bnd.requiredImQ, envelope(real.bidLots + bnd.acceptedCapLots, real.askLots), 'boundary preview margin = hand arithmetic');
  assert.equal(bnd.simulatedErr, null);
  assert.equal(bnd.bidLotsAfter - real.bidLots, bnd.acceptedCapLots, 'the simulated place rests exactly what the preview admits');
  // The real transaction leaves the same order sums and margin.
  for (const k of ['bidLots', 'bidValueQ', 'feeCapQ', 'askLots', 'maxBidTick', 'imQ', 'cashQ']) assert.equal(real[k], s[k], k);
  // CU limit from simulation covered the real use (checked in the runner); record the numbers.
  for (const k of ['deposit', 'allocate', 'place']) assert.ok(r.computeUnits[k].used <= r.computeUnits[k].limit, k);
});
