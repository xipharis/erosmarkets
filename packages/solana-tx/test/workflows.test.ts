import assert from 'node:assert/strict';
import { execFile } from 'node:child_process';
import { chmod, mkdir, mkdtemp, readFile, rm, symlink, writeFile } from 'node:fs/promises';
import { hostname, tmpdir } from 'node:os';
import { join } from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import { fileURLToPath } from 'node:url';
import { promisify } from 'node:util';
import { test } from 'node:test';
import * as tx from '../src/index.js';
import { appendTransactionMessageInstructions, blockhash, createTransactionMessage, generateKeyPairSigner,
  setTransactionMessageFeePayerSigner, setTransactionMessageLifetimeUsingBlockhash, signTransactionMessageWithSigners } from '@solana/kit';
import { restoreSolanaTransaction, serializeSolanaTransaction } from '@eros/chain/solana';
import * as engine from '@eros/solana-clients/engine';
import * as oracle from '@eros/solana-clients/oracle';
import { encodeState, hashState, type StoredOperation } from '../src/journal.js';
import { TEST_BUDGET } from './fixture.js';

const root = fileURLToPath(new URL('../../../', import.meta.url));

test('shared_helpers_keep_private_role_state_exclusive', async () => {
  const config = Object.fromEntries(Object.entries(TEST_BUDGET).map(([key, value]) => [key, String(value)]));
  assert.deepEqual(tx.parseFeeBudget(config), TEST_BUDGET);
  for (const bad of [undefined, { ...config, maxTransactions: undefined }, { ...config, extra: '1' },
    ...['-1', '1.5', '01', ' 1', '0'].map(maxTransactions => ({ ...config, maxTransactions }))]) {
    assert.throws(() => tx.parseFeeBudget(bad));
  }
  const dir = await mkdtemp(join(tmpdir(), 'solana-tx-helpers-'));
  try {
    const file = join(dir, 'private'), link = join(dir, 'link'), lock = join(dir, 'lock.sqlite');
    await writeFile(file, '', { mode: 0o600 });
    tx.assertPrivatePath(dir, { dir: true });
    tx.assertPrivatePath(file, { dir: false });
    assert.throws(() => tx.assertPrivatePath(dir, { dir: false }), /private/);
    assert.throws(() => tx.assertPrivatePath(file, { dir: true }), /private/);
    await chmod(file, 0o644);
    assert.throws(() => tx.assertPrivatePath(file, { dir: false }), /private/);
    await chmod(file, 0o600);
    await symlink(file, link);
    assert.throws(() => tx.assertPrivatePath(link, { dir: false }), /private/);
    const release = tx.exclusiveProcessLock(lock);
    assert.throws(() => tx.exclusiveProcessLock(lock), /live writer/);
    release(); release();
    const releaseAgain = tx.exclusiveProcessLock(lock);
    releaseAgain();
    const deadPid = Number((await promisify(execFile)(process.execPath, ['-e', 'process.stdout.write(String(process.pid))'])).stdout);
    const db = new DatabaseSync(lock);
    try {
      for (const [pid, host] of [[process.pid, 'foreign-host'], [0, hostname()]]) {
        db.prepare('UPDATE owner SET token=?,pid=?,host=?').run('previous', pid, host);
        assert.throws(() => tx.exclusiveProcessLock(lock), /reconciliation/);
      }
      db.prepare('UPDATE owner SET token=?,pid=?,host=?').run('previous', deadPid, hostname());
      tx.exclusiveProcessLock(lock)();
    } finally { db.close(); }
  } finally { await rm(dir, { recursive: true, force: true }); }
});

// Real signed bytes and SQLite, with no validator: these cases exercise local
// accounting and terminal-state delivery. RPC finality below is an explicit double.
async function journalFixture() {
  const signer = await generateKeyPairSigner();
  const directory = await mkdtemp(join(tmpdir(), 'solana-tx-journal-'));
  const path = join(directory, 'transactions.sqlite');
  const identity = { genesisHash: signer.address, payer: signer.address, role: 'journal-test' };
  const operation = async (id: string): Promise<StoredOperation> => {
    const instructions = [{ programAddress: engine.EROS_ENGINE_PROGRAM_ADDRESS, data: new TextEncoder().encode(id) }];
    const message = appendTransactionMessageInstructions(instructions, setTransactionMessageLifetimeUsingBlockhash({
      blockhash: blockhash(signer.address), lastValidBlockHeight: 100n,
    }, setTransactionMessageFeePayerSigner(signer, createTransactionMessage({ version: 0 }))));
    const transaction = serializeSolanaTransaction({ transaction: await signTransactionMessageWithSigners(message),
      lastValidBlockHeight: 100n, instructions });
    const request = { id, instructions: transaction.instructions };
    return { request, requestHash: hashState(request), status: 'pending', attempts: [{ transaction, createdSlot: 1n,
      signedAtMs: Date.now(), computeUnitLimit: 1_000, computeUnitPriceMicroLamports: 0n, feeLamports: 5_000n, status: 'pending' }] };
  };
  return { directory, path, identity, signer, operation };
}

for (const [cap, budget] of [
  ['transaction', { ...TEST_BUDGET, maxFeeLamports: 5_000n, totalFeeLamports: 10_000n, maxTransactions: 1n }],
  ['fee', { ...TEST_BUDGET, maxFeeLamports: 5_000n, totalFeeLamports: 5_000n, maxTransactions: 2n }],
] as const) test(`journal_${cap}_cap_resets_at_utc_midnight`, async t => {
  t.mock.timers.enable({ apis: ['Date'], now: Date.UTC(2026, 11, 2, 23, 59, 59) });
  const f = await journalFixture();
  let journal = new tx.SolanaTxJournal({ ...f, budget });
  const save = async (id: string) => {
    const op = await f.operation(id);
    await journal.withLease('transactions', async lease => journal.save(op, lease, op.attempts[0]));
  };
  try {
    await save('first');
    await assert.rejects(save('over-cap'), /budget exhausted/);
    journal.close(); journal = new tx.SolanaTxJournal({ ...f, budget });
    assert.deepEqual(journal.reserved(), { transactions: 1n, feeLamports: 5_000n });
    assert.equal(journal.pendingFeeLamports(), 5_000n);
    await assert.rejects(save('still-over-cap'), /budget exhausted/);
    t.mock.timers.tick(1_000);
    assert.deepEqual(journal.reserved(), { transactions: 0n, feeLamports: 0n });
    assert.equal(journal.pendingFeeLamports(), 5_000n, 'yesterday\'s unresolved fee still needs balance');
    await save('next-day');
    journal.close(); journal = new tx.SolanaTxJournal({ ...f, budget });
    assert.deepEqual(journal.reserved(), { transactions: 1n, feeLamports: 5_000n });
    assert.equal(journal.pendingFeeLamports(), 10_000n);
  } finally { journal.close(); await rm(f.directory, { recursive: true, force: true }); }
});

test('journal_config_restart_opens_existing_history_with_new_caps', async () => {
  const f = await journalFixture(), op = await f.operation('legacy');
  delete op.attempts[0].signedAtMs; // CP10 v1 did not retain signing timestamps.
  await writeFile(f.path, '', { mode: 0o600 });
  const db = new DatabaseSync(f.path);
  db.exec(`CREATE TABLE control(id INTEGER PRIMARY KEY, body TEXT NOT NULL) STRICT;
    CREATE TABLE operations(id TEXT PRIMARY KEY, body TEXT NOT NULL, hash TEXT NOT NULL) STRICT;
    CREATE TABLE reservations(signature TEXT PRIMARY KEY, fee TEXT NOT NULL) STRICT;`);
  db.prepare('INSERT INTO control VALUES(1,?)').run(encodeState({ version: 1, identity: f.identity, budget: TEST_BUDGET }));
  db.prepare('INSERT INTO operations VALUES(?,?,?)').run(op.request.id, encodeState(op), hashState(op));
  db.prepare('INSERT INTO reservations VALUES(?,?)').run(op.attempts[0].transaction.signature, '5000');
  db.close();
  let journal: tx.SolanaTxJournal | undefined;
  try {
    for (const budget of [{ ...TEST_BUDGET, totalFeeLamports: 80_000n, maxTransactions: 4n },
      { ...TEST_BUDGET, maxFeeLamports: 1_000n, totalFeeLamports: 1_000n, maxTransactions: 1n }]) {
      journal = new tx.SolanaTxJournal({ ...f, budget });
      assert.deepEqual(journal.budget, budget);
      assert.deepEqual(journal.reserved(), { transactions: 1n, feeLamports: 5_000n });
      assert.equal(journal.pendingFeeLamports(), 5_000n);
      assert.equal(journal.get('legacy')!.signature, op.attempts[0].transaction.signature);
      journal.close();
    }
    const next = await f.operation('refused-after-reduction');
    journal = new tx.SolanaTxJournal({ ...f, budget: { ...TEST_BUDGET, maxFeeLamports: 1_000n, totalFeeLamports: 1_000n } });
    await assert.rejects(journal.withLease('transactions', async lease => journal!.save(next, lease, next.attempts[0])), /budget exhausted/);
  } finally { journal?.close(); await rm(f.directory, { recursive: true, force: true }); }
});

test('journal_checks_fee_and_balance_before_signing', async t => {
  t.mock.timers.enable({ apis: ['Date'], now: Date.UTC(2026, 11, 2, 23, 59, 59) });
  const f = await journalFixture(), journal = new tx.SolanaTxJournal({ ...f, budget: TEST_BUDGET });
  const built = restoreSolanaTransaction((await f.operation('signing-day')).attempts[0].transaction);
  let signed = 0, sent = 0, feeReads = 0, fault: string | undefined;
  const rpc = {
    getGenesisHash: () => ({ send: async () => f.identity.genesisHash }),
    simulateTransaction: () => ({ send: async () => ({ context: { slot: 1n }, value: { unitsConsumed: 1_000n, err: null } }) }),
    getFeeForMessage: () => ({ send: async () => {
      feeReads++;
      if (feeReads === 3 && fault === 'after-sign') throw new Error('injected signed-fee RPC loss');
      return { value: feeReads === 2 && fault === 'fee' ? null : 5_000n };
    } }),
    getRecentPrioritizationFees: () => ({ send: async () => [] }),
    getBalance: () => ({ send: async () => ({ value: fault === 'balance' ? 0n : 1_000_000n }) }),
    getSignatureStatuses: () => ({ send: async () => ({ value: [null] }) }),
    getTransaction: () => ({ send: async () => null }),
    getBlockHeight: () => ({ send: async () => 10n }),
  } as unknown as tx.SolanaRpc;
  const chain = {
    buildSimulationTx: async () => ({ ...built, transaction: { ...built.transaction,
      signatures: { [f.signer.address]: null } } }),
    buildTx: async () => { signed++; t.mock.timers.tick(1_000); return built; },
    send: async () => { sent++; return built.transaction; },
  } as never;
  try {
    const service = new tx.SolanaTxService({ journal, rpc, chain, signer: f.signer });
    for (fault of ['fee', 'balance']) {
      feeReads = 0;
      await assert.rejects(service.submit({ id: 'signing-day', instructions: built.instructions }),
        fault === 'fee' ? /fee quote/ : /balance is below/);
      assert.equal(signed, 0, `${fault} refusal must not leave an unjournaled signature`);
    }
    fault = 'after-sign'; feeReads = 0;
    const record = await service.submit({ id: 'signing-day', instructions: built.instructions });
    assert.equal(signed, 1);
    assert.equal(record.attempts[0].signedAtMs, Date.UTC(2026, 11, 3));
    assert.equal(sent, 0);
    assert.deepEqual(journal.reserved(), { transactions: 1n, feeLamports: 20_000n }, 'an unpriced signature retains its full allowance');
    assert.equal(journal.pendingFeeLamports(), 20_000n);
    fault = undefined;
    const recovered = await service.resume(record.id);
    assert.equal(recovered.signature, record.signature);
    assert.equal(signed, 1);
    assert.equal(sent, 1);
    assert.deepEqual(journal.reserved(), { transactions: 1n, feeLamports: 5_000n });
    assert.equal(journal.pendingFeeLamports(), 5_000n);
  } finally { journal.close(); await rm(f.directory, { recursive: true, force: true }); }
});

test('journal_request_hash_vector_is_locale_independent', async t => {
  const f = await journalFixture(), journal = new tx.SolanaTxJournal({ ...f, budget: TEST_BUDGET });
  try {
    const op = await f.operation('hash');
    op.request.instructions = op.request.instructions.map(ix => ({ programAddress: ix.programAddress, accounts: [], data: ix.data }));
    op.request.lookupTables = { [oracle.EROS_ORACLE_PROGRAM_ADDRESS]: [], [engine.EROS_ENGINE_PROGRAM_ADDRESS]: [] };
    // SHA-256 of hand-ordered UTF-8 JSON, computed independently with Python hashlib.
    op.requestHash = '37149affbef06ad8c9aeeacdf2690ce3c5918e18e26a31bbd58da31f37b64687';
    op.status = op.attempts[0].status = 'finalized';
    op.outcome = op.attempts[0].outcome = 'failed';
    await journal.withLease('transactions', async lease => journal.save(op, lease, op.attempts[0]));
    const service = new tx.SolanaTxService({ journal, signer: f.signer, chain: {} as never,
      rpc: { getGenesisHash: () => ({ send: async () => f.identity.genesisHash }) } as never });
    const request = { id: 'hash', instructions: restoreSolanaTransaction(op.attempts[0].transaction).instructions,
      lookupTables: { [engine.EROS_ENGINE_PROGRAM_ADDRESS]: [], [oracle.EROS_ORACLE_PROGRAM_ADDRESS]: [] } };
    assert.equal((await service.submit(request)).requestHash, op.requestHash);
    t.mock.method(String.prototype, 'localeCompare', () => { throw new Error('locale-sensitive comparison'); });
    assert.equal((await service.submit(request)).requestHash, op.requestHash);
  } finally { journal.close(); await rm(f.directory, { recursive: true, force: true }); }
});

test('journal_finalized_failure_is_reported_once_and_not_pending_on_restart', async () => {
  const f = await journalFixture();
  let journal = new tx.SolanaTxJournal({ ...f, budget: TEST_BUDGET });
  let historyReads = 0;
  const error = { InstructionError: [0, 'InvalidArgument'] };
  const rpc = {
    getGenesisHash: () => ({ send: async () => f.identity.genesisHash }),
    getSignatureStatuses: () => ({ send: async () => { historyReads++; return { value: [{ confirmationStatus: 'finalized', err: error }] }; } }),
    getTransaction: () => ({ send: async () => ({ meta: { err: error } }) }),
  } as unknown as tx.SolanaRpc;
  try {
    const op = await f.operation('fails-on-chain');
    await journal.withLease('transactions', async lease => journal.save(op, lease, op.attempts[0]));
    const failureFile = join(f.directory, 'consumer-failures.json');
    await writeFile(failureFile, '[]');
    const reconcile = async () => {
      const service = new tx.SolanaTxService({ journal, rpc, signer: f.signer, chain: {} as never });
      for (const pending of journal.pending()) {
        const record = await service.resume(pending.id);
        if (record.outcome === 'failed') {
          const failures = JSON.parse(await readFile(failureFile, 'utf8'));
          failures.push(record.id);
          await writeFile(failureFile, JSON.stringify(failures));
        }
      }
    };
    await reconcile();
    journal.close(); journal = new tx.SolanaTxJournal({ ...f, budget: TEST_BUDGET });
    await reconcile();
    assert.deepEqual(JSON.parse(await readFile(failureFile, 'utf8')), ['fails-on-chain']);
    assert.deepEqual(journal.pending(), []);
    assert.deepEqual(journal.list({ outcome: 'failed' }).map(record => record.id), ['fails-on-chain']);
    assert.deepEqual(journal.list({ outcome: 'succeeded' }), []);
    assert.equal(journal.pendingFeeLamports(), 0n);
    assert.deepEqual(journal.reserved(), { transactions: 1n, feeLamports: 5_000n });
    assert.equal(historyReads, 1);
  } finally { journal.close(); await rm(f.directory, { recursive: true, force: true }); }
});

for (const fault of ['missing cursor', 'missing transaction'] as const) test(`scanner_refuses_${fault.replace(' ', '_')}`, async () => {
  const f = await journalFixture();
  const journal = new tx.SolanaTxJournal({ ...f, budget: TEST_BUDGET });
  try {
    const anchor = { signature: (await f.operation('anchor')).attempts[0].transaction.signature, slot: 1n };
    const next = { signature: (await f.operation('next')).attempts[0].transaction.signature, slot: 2n, err: null };
    const rpc = {
      getGenesisHash: () => ({ send: async () => f.identity.genesisHash }),
      getFirstAvailableBlock: () => ({ send: async () => 0n }), minimumLedgerSlot: () => ({ send: async () => 0n }),
      getSlot: () => ({ send: async () => 2n }),
      getSignaturesForAddress: () => ({ send: async () => fault === 'missing cursor' ? [next] : [next, { ...anchor, err: null }] }),
    } as unknown as tx.SolanaRpc;
    const scanner = new tx.ProgramEventScanner({ journal, rpc, chain: { receiptAt: async () => undefined } as never,
      programAddress: engine.EROS_ENGINE_PROGRAM_ADDRESS, consumer: fault, initialCursor: anchor });
    let effects = 0;
    await assert.rejects(scanner.scan(async () => { effects++; }), fault === 'missing cursor' ? /cannot find its durable cursor/ : /transaction is missing/);
    assert.equal(effects, 0);
    assert.deepEqual(scanner.cursor(), anchor);
  } finally { journal.close(); await rm(f.directory, { recursive: true, force: true }); }
});

// CP11 (found in CP12): a program with no activity never moves its signature cursor, so once the validator prunes
// its early blocks the scan used to stop with "pruned before its durable cursor" although nothing was missed.
// A complete scan proves every program transaction up to the finalized slot read before listing was processed,
// so that slot is kept as a durable "scanned through" mark: later scans need history only after it.
// Slots and the pruning points below are chosen by hand; each step states what must happen.
test('scanner_quiet_program_survives_pruning_without_missing_or_repeating_events', async () => {
  const f = await journalFixture();
  const journal = new tx.SolanaTxJournal({ ...f, budget: TEST_BUDGET });
  try {
    const later = (await f.operation('later')).attempts[0].transaction.signature;
    const chain = { first: 0n, finalized: 100n, listed: [] as { signature: string; slot: bigint; err: null }[] };
    const rpc = {
      getGenesisHash: () => ({ send: async () => f.identity.genesisHash }),
      getFirstAvailableBlock: () => ({ send: async () => chain.first }), minimumLedgerSlot: () => ({ send: async () => chain.first }),
      getSlot: () => ({ send: async () => chain.finalized }),
      // The RPC lists only what it still has: pruned transactions disappear from the listing.
      getSignaturesForAddress: () => ({ send: async () => chain.listed.filter(row => row.slot >= chain.first) }),
    } as unknown as tx.SolanaRpc;
    const receiptAt = async (sig: string) => sig === later
      ? { block: 210n, events: [{ programAddress: engine.EROS_ENGINE_PROGRAM_ADDRESS, name: 'Deposit' }] } : undefined;
    const scanner = () => new tx.ProgramEventScanner({ journal, rpc, chain: { receiptAt } as never,
      programAddress: engine.EROS_ENGINE_PROGRAM_ADDRESS, consumer: 'quiet', startSlot: 5n });
    const seen: string[] = [];
    const processor = async (batch: { signature: string }) => { seen.push(batch.signature); };

    // 1. Quiet from deployment (slot 5) to finalized slot 100: nothing to deliver.
    assert.equal((await scanner().scan(processor)).transactions, 0);
    // 2. Still quiet; the scanner keeps running (finalized 160), then the validator prunes everything before slot 150.
    //    Slots up to 160 were scanned, so this is no gap: no false "pruned" error.
    chain.finalized = 160n;
    assert.equal((await scanner().scan(processor)).transactions, 0);
    Object.assign(chain, { first: 150n, finalized: 200n });
    assert.equal((await scanner().scan(processor)).transactions, 0);
    // 3. One transaction lands at slot 210; finalized 220. A processor crash leaves both marks for replay.
    Object.assign(chain, { finalized: 220n, listed: [{ signature: later, slot: 210n, err: null }] });
    await assert.rejects(scanner().scan(async () => { throw new Error('crash'); }), /crash/);
    assert.deepEqual(seen, []);
    assert.equal(scanner().cursor(), undefined, 'nothing recorded after the crash');
    // ...and the retry delivers it exactly once.
    assert.equal((await scanner().scan(processor)).transactions, 1);
    assert.deepEqual(seen, [later]);
    // 4. Scanned at finalized 320, then pruned past that transaction (first slot 300, finalized 400): no repeat,
    //    no "cannot find its durable cursor".
    chain.finalized = 320n;
    assert.equal((await scanner().scan(processor)).transactions, 0);
    Object.assign(chain, { first: 300n, finalized: 400n });
    assert.equal((await scanner().scan(processor)).transactions, 0);
    assert.deepEqual(seen, [later], 'delivered once only');
    // 5. A real gap is still refused: pruned beyond the scanned-through mark (400) while the scanner was away.
    Object.assign(chain, { first: 450n, finalized: 500n });
    await assert.rejects(scanner().scan(processor), /pruned before its durable cursor/);
  } finally { journal.close(); await rm(f.directory, { recursive: true, force: true }); }
});

test('scanner_prefetches_receipts_but_delivers_in_order_and_stops_at_a_bad_one', async () => {
  const f = await journalFixture();
  const journal = new tx.SolanaTxJournal({ ...f, budget: TEST_BUDGET });
  try {
    const sigs: string[] = [];
    for (const name of ['a', 'b', 'c', 'd', 'e', 'f']) sigs.push((await f.operation(name)).attempts[0].transaction.signature);
    const slotOf = (sig: string) => 10n + BigInt(sigs.indexOf(sig));
    const rpc = {
      getGenesisHash: () => ({ send: async () => f.identity.genesisHash }),
      getFirstAvailableBlock: () => ({ send: async () => 0n }), minimumLedgerSlot: () => ({ send: async () => 0n }),
      getSlot: () => ({ send: async () => 100n }),
      // Newest first, as the RPC lists them.
      getSignaturesForAddress: () => ({ send: async () => [...sigs].reverse().map(signature => ({ signature, slot: slotOf(signature), err: null })) }),
    } as unknown as tx.SolanaRpc;
    let inFlight = 0, maxInFlight = 0, broken = sigs[3];
    const receiptAt = async (sig: string) => {
      inFlight++; maxInFlight = Math.max(maxInFlight, inFlight);
      // Older transactions answer slowest, so an unordered delivery would show up.
      await new Promise(ok => setTimeout(ok, 5 * (sigs.length - sigs.indexOf(sig))));
      inFlight--;
      return { block: sig === broken ? 999n : slotOf(sig), events: [{ programAddress: engine.EROS_ENGINE_PROGRAM_ADDRESS, name: 'Deposit' }] };
    };
    const scanner = () => new tx.ProgramEventScanner({ journal, rpc, chain: { receiptAt } as never, fetchConcurrency: 4,
      programAddress: engine.EROS_ENGINE_PROGRAM_ADDRESS, consumer: 'prefetch', startSlot: 5n });
    const seen: string[] = [];
    const processor = async (batch: { signature: string }) => { seen.push(batch.signature); };
    // The fourth transaction's receipt is from another slot: everything before it is delivered in order, then the scan stops.
    await assert.rejects(scanner().scan(processor), /missing or changed slots/);
    assert.deepEqual(seen, sigs.slice(0, 3));
    assert.equal(scanner().cursor()?.signature, sigs[2]);
    assert.ok(maxInFlight > 1 && maxInFlight <= 4, `receipts in flight: ${maxInFlight}`);
    // Repaired, the retry delivers the rest once, still in order.
    broken = '';
    assert.equal((await scanner().scan(processor)).transactions, 3);
    assert.deepEqual(seen, sigs);
  } finally { journal.close(); await rm(f.directory, { recursive: true, force: true }); }
});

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
  assert.equal(result.initialTokenAtoms - result.finalTokenAtoms, 200_000);
});
