import assert from 'node:assert/strict';
import { execFile } from 'node:child_process';
import { mkdir, writeFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import { promisify } from 'node:util';
import { test } from 'node:test';

const root = fileURLToPath(new URL('../../../', import.meta.url));

// This is the chain half of publisher recovery. A non-idempotent deposit makes
// double application observable; W2 separately proves observation sequencing.
test('publisher_recovery_and_scanner_resume_on_real_validator', { timeout: 600_000 }, async () => {
  const { stdout, stderr } = await promisify(execFile)('cargo', ['+1.96.0', 'test',
    '--manifest-path', 'solana/Cargo.toml', '-p', 'eros-oracle-tests', '--test', 'cp09',
    '--', '--ignored', '--exact', 'cp09_real_validator_workflows', '--nocapture'], {
    cwd: root, env: { ...process.env, EROS_NATIVE_VALIDATOR: '1', CARGO_PROFILE_DEV_DEBUG: '0',
      EROS_CP10_RUNNER: fileURLToPath(new URL('./validator-runner.ts', import.meta.url)) },
    maxBuffer: 20 * 1024 * 1024, timeout: 590_000,
  });
  await mkdir(root + 'artifacts/port/CP10', { recursive: true });
  await writeFile(root + 'artifacts/port/CP10/foundations.log', stdout + stderr);
  const line = stdout.split('\n').find(value => value.startsWith('CP09_RESULT:'));
  assert.ok(line, 'the real validator emitted its public workflow results');
  const result = JSON.parse(line.slice('CP09_RESULT:'.length));
  assert.equal(result.acceptedAfterCrash, 1);
  assert.equal(result.rebuiltOnlyAfterExpiryCheck, true);
  assert.equal(result.initialTokenAtoms - result.finalTokenAtoms, 200_000);
  assert.equal(result.finalizedOperations, 2);
  assert.equal(result.scannerPaged, true);
  assert.equal(result.scannerResumedWithoutSkipping, true);
  assert.equal(result.duplicateDeliveryAppliedOnce, true);
  assert.equal(result.roleBudgetPreservedAfterRestart, true);
  assert.equal(result.simulationCannotBroadcast, true);
});
