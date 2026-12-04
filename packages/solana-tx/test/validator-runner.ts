import assert from 'node:assert/strict';
import { spawn, type ChildProcess } from 'node:child_process';
import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { DatabaseSync } from 'node:sqlite';
import { fileURLToPath } from 'node:url';
import { address, getBase64Encoder, getTransactionDecoder, isSolanaError,
  SOLANA_ERROR__JSON_RPC__SERVER_ERROR_SEND_TRANSACTION_PREFLIGHT_FAILURE,
  SOLANA_ERROR__TRANSACTION_ERROR__SIGNATURE_FAILURE,
  type Base64EncodedWireTransaction } from '@solana/kit';
import * as engine from '@eros/solana-clients/engine';
import { ProgramEventScanner, SolanaTxJournal, assessSolRunway, priorityFeeQuote, roleFeeBudgets,
  sizeComputeUnits, type IdempotentEventProcessor, type TxRecord } from '../src/index.js';
import { fixtureService, TEST_BUDGET, type Fixture } from './fixture.js';
import { startFaultProxy } from './fault-proxy.js';

let input = '';
for await (const chunk of process.stdin) input += chunk.toString();
const fixture: Fixture = JSON.parse(input);
const directory = await mkdtemp(join(tmpdir(), 'eros-cp10-foundations-'));
const path = join(directory, 'transactions.sqlite');
const proxy = await startFaultProxy(fixture.rpcUrl);
const delay = (ms: number) => new Promise<void>(resolve => setTimeout(resolve, ms));
async function until<T>(description: string, read: () => Promise<T | undefined | false>, timeout = 120_000): Promise<T> {
  const end = Date.now() + timeout;
  while (Date.now() < end) { const value = await read(); if (value !== undefined && value !== false) return value; await delay(200); }
  throw new Error(`Timed out: ${description}`);
}
async function stop(child: ChildProcess) {
  if (child.exitCode !== null || child.signalCode !== null) return;
  const exit = new Promise<void>(resolve => child.once('close', () => resolve()));
  child.kill('SIGKILL'); await exit;
}
let current = await fixtureService(fixture, path, proxy.url);
let child: ChildProcess | undefined;
try {
  const initialBalance = (await current.rpc.getTokenAccountBalance(address(fixture.token), { commitment: 'finalized' }).send()).value.amount;
  const anchor = (await current.rpc.getSignaturesForAddress(engine.EROS_ENGINE_PROGRAM_ADDRESS,
    { commitment: 'finalized', limit: 1 }).send())[0];
  assert.ok(anchor, 'the deployed engine has a finalized setup transaction');
  current.journal.close();

  // Lose the send reply after the real validator receives the exact signed wire,
  // then SIGKILL the actual sending process before it can checkpoint a receipt.
  proxy.setFault(call => call.method === 'sendTransaction' ? 'hang-after' : undefined);
  const childEnv = { ...process.env };
  delete childEnv.NODE_TEST_CONTEXT;
  child = spawn(process.execPath, ['--import', fileURLToPath(new URL('../node_modules/tsx/dist/loader.mjs', import.meta.url)),
    fileURLToPath(new URL('./crash-worker.ts', import.meta.url))], { stdio: ['pipe', 'pipe', 'pipe'],
    env: childEnv });
  let childError = '';
  child.stderr!.on('data', data => { childError += data.toString(); });
  child.stdout!.resume();
  child.stdin!.end(JSON.stringify({ fixture, path, rpcUrl: proxy.url }));
  await until('the validator accepted the in-flight send before process death', async () => {
    if (child!.exitCode !== null) throw new Error(`Crash worker exited early: ${childError}`);
    const sent = proxy.calls.find(call => call.method === 'sendTransaction' && call.forwarded);
    if (sent) assert.equal(typeof (sent.response as { result?: unknown }).result, 'string', 'the real RPC accepted a signature');
    return sent;
  });
  await stop(child); child = undefined;
  const stoppedAt = Date.now();
  proxy.setFault();
  const killedJournal = new DatabaseSync(path, { readOnly: true });
  try {
    const readLease = () => killedJournal.prepare('SELECT scope,token,until_ms FROM leases WHERE scope=?').get('transactions');
    const lease = readLease();
    assert.ok(lease, 'SIGKILL leaves the worker lease in the journal');
    assert.ok(Number(lease.until_ms) <= stoppedAt + 1_000, 'the killed worker retains its configured 1s lease');
    await until('the killed worker lease expires', async () => {
      assert.deepEqual(readLease(), lease, 'the lease identity and deadline remain unchanged before takeover');
      return Date.now() >= Number(lease.until_ms);
    });
  } finally { killedJournal.close(); }
  current = await fixtureService(fixture, path, proxy.url);
  const crashPending = current.journal.get('accepted-before-crash');
  assert.equal(crashPending?.status, 'pending');
  assert.equal(crashPending?.attempts.length, 1);
  assert.deepEqual(current.journal.reserved(), { transactions: 1n, feeLamports: 5_000n });
  assert.equal(current.journal.pendingFeeLamports(), 5_000n);
  const settle = async (id: string): Promise<TxRecord> => until('finalized transaction receipt', async () => {
    const value = await current.service.resume(id);
    if (value.status === 'finalized') { assert.equal(value.outcome, 'succeeded'); assert.ok(value.receipt); return value; }
    assert.equal(value.receipt, undefined, 'pending/confirmed never has a successful final receipt');
    return undefined;
  });
  const first = await settle('accepted-before-crash');
  assert.equal(first.signature, crashPending!.signature);
  assert.equal(first.attempts.length, 1, 'the crashed operation never signs a replacement');

  // A simulation must not hand the RPC a second executable, unjournaled
  // deposit. Attempting to broadcast the captured probe must fail at the real
  // validator's signature verification, before execution or a fee is charged.
  const probe = proxy.calls.find(call => call.method === 'simulateTransaction');
  assert.ok(probe);
  await assert.rejects(current.rpc.sendTransaction(probe.params[0] as Base64EncodedWireTransaction,
    { encoding: 'base64', preflightCommitment: 'confirmed' }).send(),
  error => isSolanaError(error, SOLANA_ERROR__JSON_RPC__SERVER_ERROR_SEND_TRANSACTION_PREFLIGHT_FAILURE) &&
    isSolanaError(error.cause, SOLANA_ERROR__TRANSACTION_ERROR__SIGNATURE_FAILURE) &&
    error.context.unitsConsumed === 0n && error.context.fee === null);

  // The second send never reaches the validator. Repeated attempts must reuse
  // exactly its signed wire. Only true finalized block-height expiry permits
  // the service to check every prior signature and sign a replacement.
  proxy.setFault(call => call.method === 'sendTransaction' ? 'before' : undefined);
  const dropped = await current.service.submit({ id: 'dropped-until-expiry', instructions: [current.deposit] });
  assert.equal(dropped.status, 'pending');
  await current.service.resume(dropped.id);
  const sent = proxy.calls.filter(call => call.method === 'sendTransaction' && call.params[0] === dropped.wire);
  assert.ok(sent.length >= 2); assert.ok(sent.every(call => !call.forwarded));
  current.journal.close();
  current = await fixtureService(fixture, path, proxy.url);
  assert.equal(current.journal.get(dropped.id)!.wire, dropped.wire);
  assert.deepEqual(current.journal.reserved(), { transactions: 2n, feeLamports: 10_000n });
  assert.equal(current.journal.pendingFeeLamports(), 5_000n);
  await until('actual blockhash expiration', async () =>
    await current.rpc.getBlockHeight({ commitment: 'finalized' }).send() > dropped.lastValidBlockHeight, 150_000);
  proxy.setFault();
  const beforeRebuild = proxy.calls.length;
  const rebuilt = await current.service.resume(dropped.id);
  assert.equal(rebuilt.attempts.length, 2);
  assert.notEqual(rebuilt.signature, dropped.signature);
  assert.equal(rebuilt.attempts[0].outcome, 'expired');
  const recoveryCalls = proxy.calls.slice(beforeRebuild);
  const historyCheck = recoveryCalls.findIndex(call => call.method === 'getSignatureStatuses' &&
    (call.params[1] as { searchTransactionHistory?: boolean })?.searchTransactionHistory === true);
  const newBuild = recoveryCalls.findIndex(call => call.method === 'getLatestBlockhash');
  assert.ok(historyCheck >= 0 && newBuild > historyCheck, 'historical signature recheck precedes replacement construction');
  assert.ok(recoveryCalls.some(call => call.method === 'minimumLedgerSlot'));
  const second = await settle(dropped.id);
  assert.equal(second.attempts.length, 2);
  const simulations = proxy.calls.filter(call => call.method === 'simulateTransaction');
  assert.equal(simulations.length, 3, 'one unsigned estimate per signed attempt, including the replacement');
  for (const simulation of simulations) {
    assert.equal((simulation.params[1] as { sigVerify?: boolean }).sigVerify, false);
    const transaction = getTransactionDecoder().decode(getBase64Encoder().encode(simulation.params[0] as string));
    assert.ok(Object.values(transaction.signatures).every(value => value === null), 'simulation carries no executable signatures');
  }
  const balance = (await current.rpc.getTokenAccountBalance(address(fixture.token), { commitment: 'finalized' }).send()).value.amount;
  assert.equal(BigInt(initialBalance) - BigInt(balance), 200_000n, 'each non-idempotent operation applies once');
  assert.equal(current.journal.reserved().transactions, 3n, 'all signed attempts retain their original fee reservation');
  assert.equal(current.journal.reserved().feeLamports, 15_000n);
  assert.equal(current.journal.pendingFeeLamports(), 0n);
  const damaged = new DatabaseSync(path);
  try {
    const reservation = damaged.prepare('SELECT signature,fee FROM reservations LIMIT 1').get()!;
    damaged.prepare('UPDATE reservations SET fee=? WHERE signature=?').run('0', reservation.signature);
    assert.throws(() => current.journal.reserved(), /reservation journal integrity failure/,
      'a separate fee row cannot reset the budget while signed attempt history remains');
    damaged.prepare('UPDATE reservations SET fee=? WHERE signature=?').run(reservation.fee, reservation.signature);
  } finally { damaged.close(); }
  assert.equal(current.journal.reserved().transactions, 3n);
  const beforeBudgetRefusal = proxy.calls.filter(call => call.method === 'sendTransaction').length;
  await assert.rejects(current.service.submit({ id: 'over-budget', instructions: [current.deposit] }), /budget exhausted/);
  assert.equal(proxy.calls.filter(call => call.method === 'sendTransaction').length, beforeBudgetRefusal);

  // Real receipts and small pages. The processor commits its own idempotency
  // record then crashes before the scanner cursor commits, forcing a delivery
  // replay on restart without applying the deposit projection twice.
  const appliedFile = join(directory, 'projection.json');
  await writeFile(appliedFile, '[]', { mode: 0o600 });
  let crash = true, duplicateDeliveries = 0;
  const processEvents: IdempotentEventProcessor = async delivery => {
    const applied: string[] = JSON.parse(await readFile(appliedFile, 'utf8'));
    for (const { id, event } of delivery.events) {
      if (event.name !== 'Deposit') continue;
      if (applied.includes(id)) duplicateDeliveries++;
      else applied.push(id);
    }
    await writeFile(appliedFile, JSON.stringify(applied));
    if (crash) { crash = false; throw new Error('injected processor restart after durable effect'); }
  };
  const scannerOptions = { rpc: current.rpc, chain: current.chain, journal: current.journal,
    programAddress: engine.EROS_ENGINE_PROGRAM_ADDRESS, consumer: 'deposit-projection', pageSize: 1,
    initialCursor: { signature: anchor.signature, slot: anchor.slot } };
  const scanner = new ProgramEventScanner(scannerOptions);
  await assert.rejects(scanner.scan(processEvents), /injected processor restart/);
  current.journal.close();
  current = await fixtureService(fixture, path, proxy.url);
  const resumed = new ProgramEventScanner({ ...scannerOptions, ...current });
  const scanResult = await resumed.scan(processEvents);
  assert.ok(scanResult.transactions >= 2);
  assert.equal(JSON.parse(await readFile(appliedFile, 'utf8')).length, 2);
  assert.equal(duplicateDeliveries, 1);
  assert.equal((await resumed.scan(processEvents)).transactions, 0, 'a persisted cursor skips already processed history');
  assert.ok(proxy.calls.filter(call => call.method === 'getSignaturesForAddress' && (call.params[1] as { limit?: number }).limit === 1).length >= 4);
  assert.throws(() => new SolanaTxJournal({ path, identity: { ...current.journal.identity, role: 'different-role' }, budget: TEST_BUDGET }), /changed/);

  // Hand arithmetic, folded into the same operator workflow: 100001 CU with
  // 10% margin rounds to 110002; a 5500-lamport cap leaves 500 for priority.
  assert.equal(sizeComputeUnits(100_001n, 1_000n), 110_002);
  assert.deepEqual(priorityFeeQuote({ recent: [5_000n, 9_000n], computeUnitLimit: 100_000, baseFeeLamports: 5_000n,
    availableFeeLamports: 5_500n, maxPriorityFeeMicroLamports: 7_000n }), { microLamports: 5_000n, feeLamports: 5_500n });
  const [role] = roleFeeBudgets([{ role: 'publisher', address: current.signer.address, maxFeeLamports: 5_500n,
    transactionsPerHour: 10n, reserveLamports: 10_000n }]);
  const runway = assessSolRunway({ budget: role, balanceLamports: 70_500n, config: { launchMinutes: 120n, alertMinutes: 30n } });
  assert.equal(runway.minutes, 60n); assert.equal(runway.level, 'low'); assert.equal(runway.topUpForLaunchLamports, 55_000n);
  // W2 owns publication semantics; reuse this deployment instead of creating a
  // second transport/crash suite or a second observation publication path.
  const publisherModule = fileURLToPath(new URL('../../pricefeed/dist/test/solana-publisher-workflow.js', import.meta.url));
  const { exerciseSolanaPublisherFixture } = await import(publisherModule);
  const publisher = await exerciseSolanaPublisherFixture(fixture);
  console.log('CP09_RESULT:' + JSON.stringify({ passed: first.outcome === 'succeeded' && second.outcome === 'succeeded', trade: {
    signatures: [first.signature, second.signature], initialTokenAtoms: Number(initialBalance), finalTokenAtoms: Number(balance),
    signedAttempts: current.journal.reserved().transactions, scannedTransactions: scanResult.transactions, duplicateDeliveries,
    publisher: { signatures: publisher.signatures, accepted: publisher.accepted } } },
    (_key, value) => typeof value === 'bigint' ? value.toString() : value));
} finally {
  if (child) await stop(child);
  current.journal.close();
  await proxy.close();
  await rm(directory, { recursive: true, force: true });
}
