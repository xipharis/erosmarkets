import assert from 'node:assert/strict';
import { test } from 'node:test';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { exitPolicy, redact } from './exit-policy.mjs';

const pause = ms => new Promise(resolve => setTimeout(resolve, ms));
// Generous limits: CI machines are slower than a laptop and these tests spawn real processes.
async function until(check, ms = 10_000) {
  const end = Date.now() + ms;
  while (Date.now() < end) { if (check()) return; await pause(20); }
  assert.fail('condition not reached');
}
// Always stop the supervisor, pass or fail: a leaked supervisor keeps its workers and the test
// runner's output pipe alive.
async function stop(finishing) { process.emit('SIGTERM'); await finishing; }

test('only recognizable transient exits restart; money, identity, integrity and lock failures stop', () => {
  for (const text of ['HTTP_429', 'RPC_UNAVAILABLE', 'fetch failed', 'ECONNRESET']) {
    assert.equal(exitPolicy({ code: 1, text }).action, 'restart');
  }
  for (const text of ['RELAY_JOURNAL_INTEGRITY', 'ENGINE_RUNTIME_MISMATCH', 'PUBLICATION_RECEIPT_NONCANONICAL',
    'SOLANA_BINDING_MISMATCH', 'EEXIST lock', 'insufficient funds', 'Unknown failure']) {
    assert.equal(exitPolicy({ code: 1, text }).action, 'block');
  }
  assert.equal(exitPolicy({ code: 0, text: 'RPC_UNAVAILABLE' }).action, 'block');
  assert.equal(exitPolicy({ code: 78, text: 'HTTP_429' }).action, 'block');
  assert.equal(exitPolicy({ code: 1, text: 'HTTP_429', restarts: 5 }).action, 'block');
  assert.equal(exitPolicy({ code: 1, text: 'HTTP_429', restarts: 3 }).delayMs, 16_000);
  assert.equal(exitPolicy({ code: 1, text: '{"nonce":513,"budget":{"maxTransactions":4000}}\nHTTP_429 timeout' }).action, 'restart');
  assert.equal(exitPolicy({ code: 1, text: 'RPC_POOL_UNAVAILABLE' }).action, 'restart');
  assert.equal(exitPolicy({ code: 1, text: 'HTTP_429 timeout\nError: UNSUPPORTED_SIGNER\n  at main (worker.mjs:10)' }).action, 'block');
  assert.equal(exitPolicy({ code: 1, text: '{"stoppedFor":"UNRECOGNIZED_BUDGET_POLICY"}\n    at main (worker.mjs:10)' }).action, 'block');
});

test('Solana blocks only the failed group, except every writer stops when fenced', async () => {
  const { solanaExitPolicy, superviseSolana } = await import('./solana-supervisor.mjs');
  for (const [text, scope] of [['SOLANA_BINDING_MISMATCH', 'group'], ['Error: WRITER_FENCED', 'all'],
    ['{"error":"SOLANA_WRITER_FENCED"}', 'all']]) {
    assert.equal(solanaExitPolicy({ code: 1, text }).scope, scope);
    assert.equal(solanaExitPolicy({ code: 1, text }).action, 'block');
  }
  assert.equal(solanaExitPolicy({ code: 1, text: 'HTTP_503' }).action, 'restart');
  for (const failure of ['SOLANA_BINDING_MISMATCH', 'WRITER_FENCED']) {
    const directory = fs.mkdtempSync(path.join(os.tmpdir(), 'eros-solana-supervisor-'));
    const previousExit = process.exitCode;
    const live = { args: ['-e', 'setInterval(() => {}, 1000)'] };
    const finishing = superviseSolana({ stateDir: directory, workers: [
      { name: 'bad', group: 'one', args: ['-e', `console.error(${JSON.stringify(failure)}); process.exit(1)`] },
      { ...live, name: 'peer', group: 'one' }, { ...live, name: 'healthy', group: 'two' },
    ] });
    const status = () => JSON.parse(fs.readFileSync(path.join(directory, 'supervisor-status.json'), 'utf8'));
    try {
      await until(() => status().workers.bad.status === 'block');
      if (failure === 'WRITER_FENCED') await finishing;
      else {
        await until(() => status().workers.peer.status === 'stopped');
        assert.equal(status().workers.healthy.status, 'running');
        assert.doesNotThrow(() => process.kill(status().workers.healthy.pid, 0));
      }
      assert.equal(status().workers.peer.status, 'stopped');
      if (failure === 'WRITER_FENCED') assert.equal(status().workers.healthy.status, 'stopped');
    } finally {
      await stop(finishing); process.exitCode = previousExit;
      fs.rmSync(directory, { recursive: true, force: true });
    }
  }
});

test('logs redact exact role secrets and provider URLs while retaining public evidence', () => {
  const key = `0x${'19'.repeat(32)}`, tx = `0x${'ab'.repeat(32)}`;
  const output = redact(`private key=${key}; https://rpc.example/path/API_SECRET?key=value hash=${tx}`, [key]);
  assert.ok(!output.includes(key)); assert.ok(!output.includes('API_SECRET'));
  assert.ok(output.includes(tx));
});

test('a fenced publisher restarts with backoff; the restart budget still applies', () => {
  assert.deepEqual(exitPolicy({ code: 1, text: 'Error: WRITER_FENCED\n    at worker.mjs:144' }),
    { action: 'restart', delayMs: 5_000, reason: 'writer-fenced' });
  assert.equal(exitPolicy({ code: 1, text: 'Error: PACKET_WRITER_FENCED', restarts: 2 }).delayMs, 20_000);
  assert.deepEqual(exitPolicy({ code: 1, text: 'Error: WRITER_FENCED', restarts: 5 }), { action: 'block', reason: 'restart-limit' });
});

test('a worker that exits on an RPC provider internal error restarts; other RPC failures still block', () => {
  const internal = 'RpcRequestError: RPC Request failed.\n\nDetails: Internal error\n    details: "Internal error",\n   at x';
  assert.deepEqual(exitPolicy({ code: 1, text: internal }), { action: 'restart', delayMs: 2_000, reason: 'transient-read-failure' });
  assert.equal(exitPolicy({ code: 1, text: internal, restarts: 5 }).action, 'block');
  assert.equal(exitPolicy({ code: 1, text: 'RpcRequestError: RPC Request failed.\n    details: "execution reverted",' }).action, 'block');
  assert.equal(exitPolicy({ code: 1, text: 'Error: RELAY_JOURNAL_INTEGRITY\n details: "Internal error",' }).action, 'block');
});

test('every fenced writer variant and an out-of-memory abort restart with backoff', () => {
  for (const name of ['WRITER_FENCED', 'PACKET_WRITER_FENCED', 'RELAY_WRITER_FENCED'])
    assert.equal(exitPolicy({ code: 1, text: `Error: ${name}` }).reason, 'writer-fenced', name);
  const oom = '<--- Last few GCs --->\nFATAL ERROR: Reached heap limit Allocation failed - JavaScript heap out of memory\n 1: 0x1 node::Abort()';
  assert.deepEqual(exitPolicy({ code: null, signal: 'SIGABRT', text: oom }), { action: 'restart', delayMs: 5_000, reason: 'out-of-memory' });
  assert.equal(exitPolicy({ code: null, signal: 'SIGABRT', text: oom, restarts: 5 }).action, 'block');
  assert.equal(exitPolicy({ code: 1, text: 'Error: RELAY_JOURNAL_INTEGRITY' }).action, 'block', 'integrity failures still stop');
});
