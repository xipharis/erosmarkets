import test from 'node:test';
import assert from 'node:assert/strict';
import { testedResults } from '../src/lib/oracle-results.ts';

// Expected values read by hand from artifacts/port/CP13/run38-result.json and run38-stack.log (never from the code).
const results = testedResults();
const by = (name) => results.find((r) => r.scenario === name);

test('the recorded run shows five resolved markets, Layer 1 first, each ending finalized with settlement complete', () => {
  assert.deepEqual(results.map((r) => [r.scenario, r.outcome]), [
    ['perp_yes', 'YES'], ['perp_no', 'NO'], ['disputed_resolution', 'YES'], ['perp_invalid', 'INVALID'], ['native_market', 'YES']]);
  for (const r of results) {
    assert.equal(r.steps.at(-1).label, 'Settlement complete, claims open');
    assert.ok(r.steps.some((s) => s.label === 'Market finalized'));
  }
});

test('each placeholder question states what the oracle checked, and its recorded outcome answers it correctly', () => {
  // The Layer 1 markets read jsonplaceholder.typicode.com/todos/1, whose userId is 1, against each market's target:
  // target 1 → YES, target 2 → NO. The Layer 2 market keeps its listed question about a match that does not exist.
  assert.deepEqual(results.map((r) => [r.question, r.outcome]), [
    ['Does test record #1 belong to user 1?', 'YES'],
    ['Does test record #1 belong to user 2?', 'NO'],
    ['Does test record #1 belong to user 1?', 'YES'],
    ['Will the referee of the CP13 local exhibition match declare a winner?', 'INVALID'],
    ['Does test record #1 belong to user 1?', 'YES']]);
});

test('each card shows an illustrative question whose true answer is its recorded outcome, labelled with what was tested', () => {
  // True answers from TheSportsDB (checked 2026-12-08): Seahawks 36–10 Cowboys (event 2475566), Steelers 13–10 Texans
  // (event 2475565). The Lunar Cup exhibition final does not exist, so INVALID.
  assert.deepEqual(results.map((r) => [r.illustrative, r.outcome, r.question]), [
    ['Did the Seattle Seahawks beat the Dallas Cowboys on 7 December 2026?', 'YES', 'Does test record #1 belong to user 1?'],
    ['Did the Houston Texans beat the Pittsburgh Steelers on 6 December 2026?', 'NO', 'Does test record #1 belong to user 2?'],
    ['Did the Pittsburgh Steelers beat the Houston Texans on 6 December 2026?', 'YES', 'Does test record #1 belong to user 1?'],
    ['Will the referee of the 2026 Lunar Cup exhibition final declare a winner?', 'INVALID',
      'Will the referee of the CP13 local exhibition match declare a winner?'],
    ['Did the Seattle Seahawks score more than 30 points against the Dallas Cowboys on 7 December 2026?', 'YES',
      'Does test record #1 belong to user 1?']]);
});

test('payouts: both sides of the YES market were paid (50.98 + 48.98 = 99.96 test USDC), each claim once', () => {
  assert.deepEqual(by('perp_yes').claims.map((c) => c.paid), ['50.98', '48.98']);
  assert.equal(by('perp_yes').paidTotal, '99.96');
  assert.equal(by('perp_invalid').paidTotal, '99.96'); // INVALID settles at 0.5: 49.98 each
});

test('Layer 2: three models from three providers abstained, two committee members signed, and no CRE request was made', () => {
  const r = by('perp_invalid');
  assert.deepEqual(r.panel.map((p) => [p.provider, p.answer]), [['Anthropic', 'ABSTAIN'], ['Google', 'ABSTAIN'], ['Groq', 'ABSTAIN']]);
  assert.deepEqual(r.panel.map((p) => p.confidence), ['95%', '100%', '99%']);
  assert.equal(r.committee.signers.length, 2);
  assert.ok(!r.steps.some((s) => s.label.startsWith('Resolution requested')));
});

test('the dispute: a 2 test USDC bond, the arbiter ruled the proposal truthful, and YES stood', () => {
  const r = by('disputed_resolution');
  assert.equal(r.dispute.bond, '2.00');
  assert.equal(r.dispute.truthful, true);
  assert.equal(r.outcome, 'YES');
});

test('signatures are shown shortened but kept whole for copying', () => {
  const s = by('perp_yes').steps[0];
  assert.match(s.short, /^\w{6}…\w{6}$/);
  assert.ok(s.signature.length > 80);
});
