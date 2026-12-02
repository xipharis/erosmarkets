import { test } from 'bun:test'
import assert from 'node:assert/strict'
import { execFile } from 'node:child_process'
import { promisify } from 'node:util'
import { fileURLToPath } from 'node:url'
import { dirname } from 'node:path'

test('finalized_failure_is_recorded_once_and_restart_replans_without_resubmitting', async () => {
  const root = fileURLToPath(new URL('../../../../', import.meta.url))
  // The production journal uses node:sqlite, which Bun does not implement.
  await promisify(execFile)('node', ['--import', './oracle/node_modules/tsx/dist/loader.mjs', '--input-type=module', '-e', `
    import assert from 'node:assert/strict';
    import { mkdtempSync, rmSync } from 'node:fs';
    import { tmpdir } from 'node:os';
    import { join } from 'node:path';
    import { SolanaOpsStore } from './oracle/services/market-ops/src/solana-store.ts';
    const directory = mkdtempSync(join(tmpdir(), 'eros-failed-ops-'));
    const failed = { id: 'failed-operation', status: 'finalized', outcome: 'failed', signature: 'failed-signature' };
    const next = { id: 'new-chain-state', status: 'pending', signature: 'new-signature' };
    const records = new Map([[failed.id, failed]]), submitted = [], logs = [];
    const tx = { journal: { get: id => records.get(id) }, resume: async id => records.get(id),
      submit: async request => { submitted.push(request.id); records.set(request.id, next); return next; } };
    let store;
    const original = console.error;
    console.error = line => logs.push(JSON.parse(line));
    try {
      store = new SolanaOpsStore(join(directory, 'state.json'), 'binding');
      store.state.pending = { id: failed.id, action: 'quote' }; store.save();
      assert.equal(await store.reconcile(tx, () => assert.fail('failed receipt must not complete a quote')), failed);
      assert.equal(store.state.pending, undefined);
      assert.deepEqual(store.state.lastFailure, { id: failed.id, action: 'quote', signature: failed.signature });
      store.close(); store = new SolanaOpsStore(join(directory, 'state.json'), 'binding');
      assert.equal(await store.reconcile(tx), undefined);
      assert.equal(store.state.lastFailure.id, failed.id);
      assert.equal(await store.submit(tx, failed.id, 'quote', []), undefined);
      assert.equal(store.state.pending, undefined);
      assert.equal(await store.submit(tx, next.id, 'quote', []), next);
      assert.deepEqual(submitted, [next.id]);
      assert.equal(logs.length, 1); assert.equal(logs[0].outcome, 'failed');
    } finally { console.error = original; store?.close(); rmSync(directory, { recursive: true, force: true }); }
  `], { cwd: root })
})

test('a_job_error_does_not_skip_healthy_jobs_and_preserves_the_exit_failure', async () => {
  const root = fileURLToPath(new URL('../../../../', import.meta.url))
  await promisify(execFile)('node', ['--import', './oracle/node_modules/tsx/dist/loader.mjs', '--input-type=module', '-e', `
    import assert from 'node:assert/strict';
    import { runSolanaJobs } from './oracle/services/market-ops/src/solana-main.ts';
    for (const reason of ['HTTP_503', 'SOLANA_BINDING_MISMATCH', 'WRITER_FENCED']) {
      const failure = new Error(reason), ran = [];
      await assert.rejects(runSolanaJobs([
        { name: 'failed', run: async () => { throw failure; } },
        { name: 'healthy', run: async () => { ran.push('healthy'); return { action: 'sample' }; } },
      ], () => false), error => error === failure);
      assert.deepEqual(ran, reason === 'WRITER_FENCED' ? [] : ['healthy']);
    }
  `], { cwd: root })
})

// Written before the service adapter. The fixture deploys the unchanged SBF
// programs, advances the actual validator Clock through the listing's deadlines,
// and runs shipped service code in fresh processes at every stage.
test('keeper_drives_market_to_claims_and_maker_repairs_stress_on_validator', async () => {
  const root = fileURLToPath(new URL('../../../../', import.meta.url))
  const runner = fileURLToPath(new URL('./solana-validator-runner.ts', import.meta.url))
  const rustc = (await promisify(execFile)('rustup', ['which', '--toolchain', '1.96.0', 'rustc'])).stdout.trim()
  const { stdout } = await promisify(execFile)(dirname(rustc) + '/cargo', ['test', '--manifest-path', 'solana/Cargo.toml',
    '-p', 'eros-oracle-tests', '--test', 'cp10_market_ops', '--', '--ignored', '--exact',
    'keeper_drives_market_and_maker_repairs_stress', '--nocapture'], {
    cwd: root, env: { ...process.env, RUSTC: rustc, RUSTDOC: dirname(rustc) + '/rustdoc',
      EROS_NATIVE_VALIDATOR: '1', EROS_CP10_RUNNER: runner, CARGO_PROFILE_DEV_DEBUG: '0' },
    maxBuffer: 20 * 1024 * 1024, timeout: 1_200_000,
  })
  const line = stdout.split('\n').find(value => value.startsWith('CP10_MARKET_OPS_RESULT:'))
  assert.ok(line, 'real validator fixture reports its public results')
  const result = JSON.parse(line.slice('CP10_MARKET_OPS_RESULT:'.length))
  assert.equal(result.claimsEnabled, true)
  assert.equal(result.finalOutcome, 3) // Oracle timeout → INVALID; unchanged fallback rule.
  assert.equal(result.makerStress, process.env.EROS_CP10_MARKET_OPS_FOCUS !== 'keeper')
  if (result.makerStress) assert.equal(result.staleMakerOrders, 0)
  assert.ok(result.rpcFaults > 0)
  assert.ok(result.finalizedTransactions > 0)
}, 1_200_000)
