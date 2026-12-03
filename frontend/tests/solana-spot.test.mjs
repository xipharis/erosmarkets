// CP12 task 7 workflow test: the Solana spot terminal's actions on the private Agave validator, on a native market's
// YES/NO books on the pinned OpenBook v2 program. A fresh wallet runs every action through the UI write path
// (`lib/solana/run-calls.ts` + `lib/solana/spot-ix.ts`, signed by a real keypair: Privy's role). Runs CP09's
// real-validator fixture with `tests/support/cp12-spot-runner.mts`. Opt in with EROS_CP12_VALIDATOR=1 (otherwise
// skipped, i.e. unverified).
//
// Units (SD-37): 1 base lot = 0.001 claim = 1,000 token atoms; a price of `tick` lots per base lot = tick/1000 USDC per
// claim, so `lots` at `tick` cost lots × tick USDC atoms. The maker quotes 480 / 520 × 5,000 lots on each book.
// Expected values by hand (wallet starts with 10 USDC = 10,000,000 atoms, no YES/NO):
//   A. mint 3 pairs: USDC 7,000,000; YES 3,000,000; NO 3,000,000 (one signature).
//   B. market buy YES with 1,040,000 atoms against 520 × 5,000: 1,040,000 / 520 = 2,000 lots (2 claims) for exactly
//      1,040,000 atoms; worst price 520; 1% slippage limit ⌈520 × 1.01⌉ = ⌈525.2⌉ = 526. Ask level 5,000 → 3,000.
//      USDC 5,960,000; YES 5,000,000.
//   C. market sell 1,000 NO lots into 480 × 5,000: 480,000 atoms; limit ⌊480 × 0.99⌋ = ⌊475.2⌋ = 475. Bid level
//      5,000 → 4,000. USDC 6,440,000; NO 2,000,000.
//   D. post-only YES bid 2,000 lots at 450 rests below the 480 bid and locks 450 × 2,000 = 900,000 atoms: it opens the
//      wallet's order index (counter 1) and order account in the same transaction. One open bid (side 0) at 450;
//      YES bids 480:5,000 and 450:2,000. USDC 5,540,000.
//   E. cancel: the bid leaves the book (480:5,000 only), its 900,000 atoms become free quote in the order account,
//      no open orders remain; the wallet is unchanged.
//   F. settle the YES book: free quote 0; USDC 6,440,000.
//   G. redeem 1 pair: USDC 7,440,000; YES 4,000,000; NO 1,000,000.
//   H. the wallet asks 1,000 YES lots at 510 (wallet YES 3,000,000); the operator takes 1,000 lots with a 510 limit,
//      so only the wallet's order fills. Before the crank the wallet's order account has 0 free quote. No crank ran
//      between steps, so the queues hold every fill so far: YES has B's (maker's YES order account) and H's (the
//      wallet's); NO has C's (maker's NO order account). The crank names exactly those, empties both queues and
//      credits the wallet 510 × 1,000 = 510,000; settle → USDC 7,950,000, YES 3,000,000, NO 1,000,000.
//   9 wallet signatures in all (A–G one each, H two). Every UI transaction lands.
import assert from 'node:assert/strict';
import { execFile } from 'node:child_process';
import { mkdirSync, writeFileSync } from 'node:fs';
import { promisify } from 'node:util';
import { fileURLToPath } from 'node:url';
import { test } from 'node:test';

const root = fileURLToPath(new URL('../../', import.meta.url));
const runner = fileURLToPath(new URL('./support/cp12-spot-runner.mts', import.meta.url));
const one = { signed: 1, landed: [true] };

// Mint, market buy/sell, limit rest/cancel/settle, redeem, and a filled ask credited by the crank, then settled.
test('spot_terminal_openbook_workflow_on_validator', { timeout: 1_800_000 }, async (t) => {
  if (!process.env.EROS_CP12_VALIDATOR) return t.skip('set EROS_CP12_VALIDATOR=1 (private Agave validator + Rust build): unverified');
  const { stdout } = await promisify(execFile)('cargo', ['+1.96.0', 'test', '--manifest-path', 'solana/Cargo.toml',
    '-p', 'eros-oracle-tests', '--test', 'cp09', '--', '--ignored', '--exact', 'cp09_real_validator_workflows', '--nocapture'], {
    cwd: root, maxBuffer: 50 * 1024 * 1024, timeout: 1_700_000,
    env: { ...process.env, EROS_NATIVE_VALIDATOR: '1', EROS_CP10_RUNNER: runner, TSX_TSCONFIG_PATH: fileURLToPath(new URL('../tsconfig.json', import.meta.url)), CARGO_PROFILE_DEV_DEBUG: '0', CARGO_INCREMENTAL: '0' },
  });
  mkdirSync(`${root}artifacts/port/CP12`, { recursive: true });
  writeFileSync(`${root}artifacts/port/CP12/spot-workflow.log`, stdout);
  const line = stdout.split('\n').find((l) => l.startsWith('CP09_RESULT:'));
  assert.ok(line, 'the runner reported');
  const r = JSON.parse(line.slice('CP09_RESULT:'.length));
  const bal = (usdc, yes, no) => ({ usdc: String(usdc), yes: String(yes), no: String(no) });

  assert.deepEqual(r.start, bal(10_000_000, 0, 0));
  assert.deepEqual({ signed: r.A.signed, landed: r.A.landed }, one);
  assert.deepEqual(r.A.balances, bal(7_000_000, 3_000_000, 3_000_000));

  assert.deepEqual(r.B.preview, { lots: '2000', inAtoms: '1040000', outAtoms: '2000000', worstTick: 520, limit: 526 });
  assert.deepEqual({ signed: r.B.signed, landed: r.B.landed }, one);
  assert.deepEqual([r.B.asksBefore, r.B.asksAfter], [['520:5000'], ['520:3000']]);
  assert.deepEqual(r.B.balances, bal(5_960_000, 5_000_000, 3_000_000));

  assert.deepEqual(r.C.preview, { lots: '1000', outAtoms: '480000', worstTick: 480, limit: 475 });
  assert.deepEqual({ signed: r.C.signed, landed: r.C.landed }, one);
  assert.deepEqual([r.C.bidsBefore, r.C.bidsAfter], [['480:5000'], ['480:4000']]);
  assert.deepEqual(r.C.balances, bal(6_440_000, 5_000_000, 2_000_000));

  assert.deepEqual({ signed: r.D.signed, landed: r.D.landed }, one);
  assert.deepEqual(r.D.openOrders, [{ side: 0, lockedPrice: '450' }]);
  assert.equal(r.D.indexerCount, 1);
  assert.deepEqual(r.D.bids, ['480:5000', '450:2000']);
  assert.deepEqual(r.D.balances, bal(5_540_000, 5_000_000, 2_000_000));

  assert.deepEqual({ signed: r.E.signed, landed: r.E.landed }, one);
  assert.deepEqual(r.E.bids, ['480:5000']);
  assert.deepEqual(r.E.free, { base: '0', quote: '900000' });
  assert.equal(r.E.open, 0);
  assert.deepEqual(r.E.balances, bal(5_540_000, 5_000_000, 2_000_000));

  assert.deepEqual({ signed: r.F.signed, landed: r.F.landed }, one);
  assert.equal(r.F.free, '0');
  assert.deepEqual(r.F.balances, bal(6_440_000, 5_000_000, 2_000_000));

  assert.deepEqual({ signed: r.G.signed, landed: r.G.landed }, one);
  assert.deepEqual(r.G.balances, bal(7_440_000, 4_000_000, 1_000_000));

  assert.deepEqual(r.H.placed, one);
  assert.equal(r.H.freeBeforeCrank, '0', 'a maker is credited only when the fill event is consumed');
  assert.deepEqual(r.H.crankNamed, { yes: ['maker YES', 'wallet YES'], no: ['maker NO'] });
  assert.deepEqual(r.H.heapsAfterCrank, { yes: 0, no: 0 });
  assert.equal(r.H.freeAfterCrank, '510000');
  assert.deepEqual(r.H.settled, one);
  assert.deepEqual(r.H.balances, bal(7_950_000, 3_000_000, 1_000_000));
  assert.equal(r.signs, 9);
});
