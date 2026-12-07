// CP12 task 4 workflow test: the UI write path (`lib/solana/run-calls.ts`, what the Solana `useTx` runs) on the
// private Agave validator, driven with the call descriptions `lib/solana/trader-sdk.ts` gives the components and
// signed by a real keypair (Privy's role). Runs CP09's real-validator fixture with `tests/support/cp12-ui-calls-runner.mts`.
// Opt in with EROS_CP12_VALIDATOR=1 (otherwise skipped, i.e. unverified).
//
// Expected values by hand:
//   A. approve has nothing to sign on Solana (SPL deposit is signed by the owner), so 2 signatures and 2 results
//      (deposit, allocate); the allocate validate hook runs once at a real slot; cash = 3 USDC = 3,000,000 atoms
//      = 3,000,000 · 10^18 Q; free vault balance 0 (all allocated).
//   (Every UI transaction is compressed through the deployment's lookup table of the market accounts: market, traders,
//   observations, reserve, book are non-signer accounts, so at least those load from the table.)
//   B. an IOC buy of 4 lots at 0.520 against the maker's 500-lot ask at 0.520: one Fill of 4 lots at tick 520;
//      the ask level shrinks by exactly 4; the summary reads "Filled 0.004 claims at avg 0.520" (1 lot = 0.001 claim).
//   C. a validate hook that throws stops the call before the wallet is asked: 0 signatures, error = the hook's message.
//   D. deposit 1 USDC then withdraw 1,000,000 USDC: the deposit lands, the withdraw fails simulation before
//      signing (1 signature), the error names step "withdraw" with the deposit as its only completed step, and the
//      free balance is the 1,000,000 atoms just deposited.
//   E. a post-only 2-lot bid at 0.490 rests: "resting 0.002 claims (order <id>)"; it is in the book under the
//      taker's id, and after cancel(<id>) it is gone.
import assert from 'node:assert/strict';
import { execFile } from 'node:child_process';
import { mkdirSync, writeFileSync } from 'node:fs';
import { promisify } from 'node:util';
import { fileURLToPath } from 'node:url';
import { test } from 'node:test';

const root = fileURLToPath(new URL('../../', import.meta.url));
const runner = fileURLToPath(new URL('./support/cp12-ui-calls-runner.mts', import.meta.url));

test('UI write path: funding, market buy, refused validate, partial failure, rest and cancel on a real validator', { timeout: 1_800_000 }, async (t) => {
  if (!process.env.EROS_CP12_VALIDATOR) return t.skip('set EROS_CP12_VALIDATOR=1 (private Agave validator + Rust build): unverified');
  const { stdout } = await promisify(execFile)('cargo', ['+1.96.0', 'test', '--manifest-path', 'solana/Cargo.toml',
    '-p', 'eros-oracle-tests', '--test', 'cp09', '--', '--ignored', '--exact', 'cp09_real_validator_workflows', '--nocapture'], {
    cwd: root, maxBuffer: 50 * 1024 * 1024, timeout: 1_700_000,
    // The runner starts outside frontend/, so tsx is pointed at this app's tsconfig (its `@eros/risk-sdk` path).
    env: { ...process.env, EROS_NATIVE_VALIDATOR: '1', EROS_CP10_RUNNER: runner, TSX_TSCONFIG_PATH: fileURLToPath(new URL('../tsconfig.json', import.meta.url)), CARGO_PROFILE_DEV_DEBUG: '0', CARGO_INCREMENTAL: '0' },
  });
  mkdirSync(`${root}artifacts/port/CP12`, { recursive: true });
  writeFileSync(`${root}artifacts/port/CP12/ui-calls-workflow.log`, stdout);
  const line = stdout.split('\n').find((l) => l.startsWith('CP09_RESULT:'));
  assert.ok(line, 'the runner reported');
  const { A, B, C, D, E } = JSON.parse(line.slice('CP09_RESULT:'.length));
  const Q = 10n ** 18n;

  assert.equal(A.signs, 2, 'approve needs no signature on Solana');
  assert.deepEqual(A.landed, [{ label: 'deposit collateral', landed: true }, { label: 'fund market', landed: true }]);
  assert.equal(A.validatedSlots, 1);
  assert.equal(A.validatedSlotPositive, true);
  assert.equal(BigInt(A.cashQ), 3_000_000n * Q);
  assert.equal(BigInt(A.free), 0n);

  assert.equal(B.fills, 1);
  assert.ok(B.loadedFromTable >= 4, `the order loaded the market accounts from the deployment lookup table (${B.loadedFromTable})`);
  assert.equal(BigInt(B.askBefore) - BigInt(B.askAfter), 4n);
  assert.deepEqual(B.summary, { summary: 'Filled 0.004 claims at avg 0.520', tone: 'bid' });

  assert.equal(C.signed, 0, 'a refusing validate hook stops before the wallet');
  assert.equal(C.failure.message, 'The latest preview does not admit this exact size. Refresh and review the order.');
  assert.equal(C.failure.step, 'order');

  assert.equal(D.signed, 1, 'only the deposit was signed');
  assert.equal(D.failure.step, 'withdraw');
  assert.deepEqual(D.failure.completed, [{ label: 'deposit collateral', landed: true }]);
  assert.equal(BigInt(D.free), 1_000_000n);

  assert.ok(E.orderId > 0);
  assert.deepEqual(E.summary, { summary: `resting 0.002 claims (order ${E.orderId})`, tone: 'bid' });
  assert.equal(E.restingBefore, true, `order ${E.orderId} rests under trader ${E.traderId}: ${JSON.stringify(E.mineBefore)}`);
  assert.equal(E.cancelFailure, undefined, `cancel failed: ${JSON.stringify(E.cancelFailure)}`);
  assert.equal(E.restingAfter, false);
});
