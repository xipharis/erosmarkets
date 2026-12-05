// Node 24 NDJSON transport for the CP08 Rust lifecycle. Only the validator spawned here is writable.
import { spawn, execFileSync, type ChildProcess } from 'node:child_process';
import assert from 'node:assert/strict';
import { createHash, randomInt } from 'node:crypto';
import { createSocket, type Socket } from 'node:dgram';
import { appendFileSync, closeSync, existsSync, mkdirSync, mkdtempSync, openSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { createServer as createHttpServer } from 'node:http';
import { createServer, type Server } from 'node:net';
import { homedir, tmpdir } from 'node:os';
import { basename, join, resolve } from 'node:path';
import { createInterface } from 'node:readline';
import { setTimeout as sleep } from 'node:timers/promises';

type Clock = { slot: number; unixTimestamp: number };
type Account = { owner: string; executable: boolean; lamports: number | bigint; rentEpoch: number | bigint; data: [string, string] };
type Commitment = 'confirmed' | 'finalized';
type Service = { op: 'service'; command: string; args: string[]; payer: number[]; publisher: number[]; maker: number[]; funding?: string;
  binding: { engine: string; vault: string; registration: string; marketId: string } };
type Input =
  | Service
  | { op: 'cp09'; fixture: Record<string, unknown> }
  | { op: 'cp11'; request: Record<string, unknown> }
  | { op: 'start'; payer: string; upgrade: string }
  | { op: 'fund'; address: string; lamports: number | bigint }
  | { op: 'send'; transaction: string; accounts: string[]; label?: string }
  | { op: 'advance'; unixTimestamp: number }
  | { op: 'context' | 'close' };
const solana = resolve(import.meta.dirname, '..');
const packages = createRequire(join(solana, '../packages/pricefeed/package.json'));
const { PublicKey, SYSVAR_CLOCK_PUBKEY } = packages('@solana/web3.js');
const { exclusiveProcessLock } = packages('@eros/solana-tx');
const clockKey: string = SYSVAR_CLOCK_PUBKEY.toBase58();
const paths = (process.env.PATH ?? '').split(':').concat(join(homedir(), '.local/share/solana/install/active_release/bin'));
const host = '127.0.0.1';
process.umask(0o077);

// RPC lamports/rentEpoch include u64::MAX. Rust's serde_json must receive the original JSON integer.
const exactJson = JSON as typeof JSON & { rawJSON: (source: string) => unknown };
function parse(text: string) {
  return JSON.parse(text, (_key: string, value: unknown, context?: { source?: string }) =>
    typeof value === 'number' && Number.isInteger(value) && !Number.isSafeInteger(value) && context?.source
      ? BigInt(context.source) : value);
}
function json(value: unknown): string {
  return JSON.stringify(value, (_key, item) => typeof item === 'bigint' ? exactJson.rawJSON(item.toString()) : item);
}
function hash(bytes: Buffer) { return createHash('sha256').update(bytes).digest('hex'); }
function pubkey(value: string): string {
  if (typeof value !== 'string' || new PublicKey(value).toBase58() !== value) throw new Error('invalid public key');
  return value;
}
function binary(name: string): string {
  const file = paths.map(dir => join(dir, name)).find(candidate => existsSync(candidate));
  if (!file) throw new Error(`missing ${name}`);
  const version = execFileSync(file, ['--version'], { encoding: 'utf8' }).trim();
  if (!version.split(/\s+/).includes('4.1.2')) throw new Error(`expected Agave 4.1.2, found ${version}`);
  record({ binary: file, version });
  return file;
}

let work = '', ledger = '', evidence = '', rpcUrl = '', genesisHash = '', validator = '', ledgerTool = '';
let common: string[] = [], child: ChildProcess | undefined, exited: Promise<void> | undefined;
let releasePorts: (() => void) | undefined;
let lastSignature = '', lastSlot = 0, previousBlockhash = '', sysvarOwner = '', previousWarpSlot = 0;
const observed = new Set<string>();
function record(event: object) {
  if (evidence) appendFileSync(join(evidence, 'receipts.jsonl'), json(event) + '\n');
}
function logDescriptor() { return openSync(join(evidence, 'validator.log'), 'a', 0o600); }
async function freePort() {
  const locks = join(tmpdir(), 'eros-native-validator-ports');
  mkdirSync(locks, { recursive: true, mode: 0o700 });
  for (let attempt = 0; attempt < 12; attempt++) {
    // Disjoint 40-port blocks stay owned across stop/snapshot/relaunch gaps.
    const port = attempt === 0 ? 16999 : randomInt(21000 / 40, 50000 / 40) * 40;
    const held: (Server | Socket)[] = [];
    let release: (() => void) | undefined;
    try {
      release = exclusiveProcessLock(join(locks, port + '.sqlite'));
      for (const offset of [0, 1, 2, 3, ...Array.from({ length: 32 }, (_, i) => i + 8)]) {
        const server = createServer();
        await new Promise<void>((ok, bad) => server.once('error', bad).listen(port + offset, host, ok));
        held.push(server);
        const udp = createSocket('udp4');
        try { await new Promise<void>((ok, bad) => udp.once('error', bad).bind(port + offset, host, ok)); }
        catch (error) { udp.close(); throw error; }
        held.push(udp);
      }
      releasePorts = release; release = undefined;
      return port;
    } catch { /* Try another private TCP/UDP range. */ }
    finally { release?.(); await Promise.all(held.map(server => new Promise<void>(ok => server.close(() => ok())))); }
  }
  throw new Error('no free loopback validator range');
}
async function rpc(method: string, params: unknown[] = []) {
  const response = await fetch(rpcUrl, { method: 'POST', headers: { 'content-type': 'application/json' },
    body: json({ jsonrpc: '2.0', id: 1, method, params }), signal: AbortSignal.timeout(12_000) });
  const data = parse(await response.text());
  if (!response.ok || data.error) throw new Error(`${method}: ${json(data.error ?? response.status)}`);
  return data.result;
}
async function until<T>(label: string, read: () => Promise<T | null>, timeout = 75_000): Promise<T> {
  const end = Date.now() + timeout;
  let detail = '';
  while (Date.now() < end) {
    if (!child || child.exitCode !== null || child.signalCode !== null) throw new Error(`validator stopped during ${label}, see ${evidence}`);
    try {
      const result = await read();
      if (result !== null) return result;
    } catch (error) { detail = String(error); }
    await sleep(200);
  }
  throw new Error(`timed out waiting for ${label} ${detail}`);
}
async function launch(extra: string[]) {
  const args = common.concat(extra);
  record({ command: [validator, ...args] });
  const fd = logDescriptor();
  try { child = spawn(validator, args, { cwd: work, stdio: ['ignore', fd, fd] }); }
  finally { closeSync(fd); }
  exited = new Promise<void>(done => { child!.once('exit', () => done()); child!.once('error', () => done()); });
  await until('validator health', async () => await rpc('getHealth') === 'ok' ? true : null);
}
async function stop() {
  if (!child) return;
  for (const [signal, duration] of [['SIGINT', 12_000], ['SIGTERM', 8_000], ['SIGKILL', 5_000]] as const) {
    if (child.exitCode !== null || child.signalCode !== null) break;
    child.kill(signal);
    await Promise.race([exited, sleep(duration, undefined, { ref: false })]);
  }
  if (child.exitCode === null && child.signalCode === null) throw new Error('owned validator did not exit');
  child = undefined;
}
async function close() {
  await stop();
  if (work) { rmSync(work, { recursive: true, force: true }); work = ''; }
  releasePorts?.(); releasePorts = undefined;
}
async function accounts(keys: string[], commitment: Commitment, minContextSlot = 0): Promise<(Account | null)[]> {
  const result: (Account | null)[] = [];
  for (let i = 0; i < keys.length; i += 100) {
    const chunk = keys.slice(i, i + 100);
    const reply = await rpc('getMultipleAccounts', [chunk, { commitment, minContextSlot, encoding: 'base64' }]);
    if (reply.value.length !== chunk.length) throw new Error('incomplete account read');
    result.push(...reply.value);
  }
  return result;
}
async function clock(commitment: Commitment = 'confirmed'): Promise<Clock> {
  const result = await rpc('getAccountInfo', [clockKey, { commitment, encoding: 'base64' }]);
  const data = Buffer.from(result.value.data[0], 'base64');
  if (data.length !== 40) throw new Error('invalid Clock sysvar');
  sysvarOwner = result.value.owner;
  return { slot: Number(data.readBigUInt64LE()), unixTimestamp: Number(data.readBigInt64LE(32)) };
}
async function confirmed(signature: string, commitment: Commitment) {
  const status = await until(`${commitment} transaction ${signature}`, async () => {
    const [value] = (await rpc('getSignatureStatuses', [[signature], { searchTransactionHistory: true }])).value;
    return value?.confirmationStatus === 'finalized' || (commitment === 'confirmed' && value?.confirmationStatus === 'confirmed') ? value : null;
  });
  return status;
}
async function balances(slot: number) {
  const keys = [...observed].sort();
  const values = await accounts(keys, 'finalized', slot);
  // Include exact lamports for every account and all stable account data (including SPL balances).
  // Clock, SlotHashes and the other runtime-maintained sysvars advance during a genuine warp.
  return hash(Buffer.from(json(values.map((a, i) => !a ? [keys[i], null] :
    [keys[i], a.owner, a.lamports, a.executable, a.owner === sysvarOwner ? null : hash(Buffer.from(a.data[0], 'base64'))]))));
}
async function advance(targetTime: number) {
  if (!Number.isSafeInteger(targetTime)) throw new Error('invalid target timestamp');
  const current = await clock();
  const seconds = targetTime - current.unixTimestamp;
  if (seconds <= 0) return current;
  // After a warp, live votes can leave unixTimestamp unchanged while slots advance normally.
  if (!previousWarpSlot && seconds <= 60) {
    const after = await until('ordinary confirmed Clock', async () => {
      const c = await clock();
      return c.unixTimestamp >= targetTime ? c : null;
    }, seconds * 1000 + 45_000);
    record({ op: 'advance', ordinary: true, before: current, targetTime, after });
    return after;
  }
  if (lastSignature) {
    const status = await confirmed(lastSignature, 'finalized');
    await until('voted root containing prior transaction', async () =>
      (await rpc('getVoteAccounts')).current.some((v: { rootSlot: number }) => v.rootSlot >= status.slot) ? true : null);
  }
  if (previousWarpSlot) {
    // Agave 4.1.2's synthetic warp bank has a default leader. Replay from a later ordinary full archive.
    const archive = await until('ordinary finalized full snapshot after previous warp', async () => {
      const { full } = await rpc('getHighestSnapshotSlot');
      const rooted = await clock('finalized');
      return Number.isSafeInteger(full) && full > previousWarpSlot && rooted.slot >= full ? { full, rooted } : null;
    }, 180_000);
    record({ previousWarpSlot, ordinaryFullSnapshot: archive.full, finalizedClock: archive.rooted });
  }
  const before = await clock('finalized');
  const epoch = await rpc('getEpochInfo', [{ commitment: 'finalized' }]);
  const extraSlots = Number((BigInt(targetTime - before.unixTimestamp) * 5n + 1n) / 2n); // Agave's default 400ms/slot.
  const target = before.slot + extraSlots;
  if (target >= 2 ** 32 || target >= epoch.absoluteSlot - epoch.slotIndex + epoch.slotsInEpoch) throw new Error('warp outside the private epoch');
  const beforeHash = await balances(before.slot);
  await stop();
  // Shutdown may finish an automatic archive newer than the RPC slot captured
  // above. Replay to the stopped ledger's root, never backwards from that archive.
  const args = ['--ledger', ledger, 'create-snapshot', 'ROOT', ledger];
  record({ command: [ledgerTool, ...args], before, lastSignature, lastSlot, target, targetTime, accounts: observed.size, beforeHash });
  const fd = logDescriptor();
  try {
    const tool = spawn(ledgerTool, args, { cwd: work, stdio: ['ignore', fd, 'pipe'], timeout: 120_000 });
    tool.stderr!.on('data', data => { appendFileSync(join(evidence, 'validator.log'), data); process.stderr.write(data); });
    let failure: Error | undefined;
    tool.once('error', error => { failure = error; });
    const exitCode = await new Promise<number | null>(done => tool.once('close', done));
    record({ op: 'create-snapshot', exitCode, signal: tool.signalCode, error: failure?.message });
    process.stderr.write(`agave-ledger-tool create-snapshot exited ${exitCode} (signal ${tool.signalCode})\n`);
    if (failure || exitCode !== 0) throw new Error(`create-snapshot exited ${exitCode} (signal ${tool.signalCode}): ${failure?.message ?? evidence}`);
  }
  finally { closeSync(fd); }
  await launch(['--warp-slot', String(target)]);
  if (await rpc('getGenesisHash') !== genesisHash) throw new Error('genesis changed on restart');
  // An ordinary bank after a repeated warp can overshoot by hours. Rust receives its measured
  // Clock and every transaction still has to satisfy the programs' original deadlines.
  const after = await until('ordinary finalized post-warp Clock at requested time', async () => {
    const c = await clock('finalized');
    return c.slot > target && c.unixTimestamp >= targetTime ? c : null;
  });
  const afterHash = await balances(after.slot);
  record({ targetTime, target, after, genesisHash, accounts: observed.size, beforeHash, afterHash });
  if (afterHash !== beforeHash) throw new Error('prior account balances or state changed during warp');
  previousWarpSlot = target;
  // The prior signature was finalized before the rooted snapshot, and the
  // restored account state is verified above. Its old RPC history need not
  // survive the warp; subsequent writes establish a new signature barrier.
  lastSignature = ''; lastSlot = after.slot;
  return after;
}

// Run the shipped CLI on this private ledger. Copy every changed account back to the Rust
// mirror, including accounts created by the SDK; no transaction or RPC response is mocked.
async function service(req: Service) {
  if (lastSignature) await confirmed(lastSignature, 'finalized');
  const { DexChain } = await import('../../packages/pricefeed/dist/src/native/dex-chain.js');
  const manifest = join(work, 'native.json');
  writeFileSync(manifest, json({ genesisHash, markets: [req.binding] }));
  const feeBudget = JSON.stringify({ computeUnitMarginBps: '1000', maxPriorityFeeMicroLamports: '0',
    maxFeeLamports: '50000', totalFeeLamports: '1000000', maxTransactions: '20', minBalanceLamports: '0' });
  const keeperState = join(work, 'keeper-state', req.binding.marketId);
  const env = { ...process.env, SOLANA_NATIVE_RPC: rpcUrl, SOLANA_NATIVE_MANIFEST: manifest,
    SOLANA_PUBLISHER_STATE_DIRECTORY: join(work, 'publisher-state'),
    SOLANA_PUBLISHER_FEE_BUDGET: feeBudget,
    ...(req.command === 'keeper' ? { SOLANA_KEEPER_STATE_DIRECTORY: keeperState, SOLANA_KEEPER_FEE_BUDGET: feeBudget } : {}),
    MINIMUM_HEADROOM_MS: '1', LOTS: '10' };
  for (const [role, bytes] of [['SOLANA_KEYPAIR', req.payer], ['SOLANA_PUBLISHER_KEYPAIR', req.publisher],
    ['SOLANA_MAKER_KEYPAIR', req.maker]] as const) {
    const file = join(work, role + '.json');
    writeFileSync(file, json(bytes), { mode: 0o600 });
    env[role] = file;
  }
  // The account set is immutable while publish runs: only the engine observation accounts
  // can change. The finalized before/after byte comparison pins Rust to the same DEX data.
  Object.assign(process.env, env);
  const c = await DexChain.connect(req.binding.engine, true, join(solana, '..'));
  const signatures: string[] = [];
  const { Keypair } = packages('@solana/web3.js');
  const { getAssociatedTokenAddressSync, createTransferInstruction } = packages('@solana/spl-token');
  const owner = Keypair.fromSecretKey(Uint8Array.from(req.payer));
  const { collateral } = await c.vaultState();
  const tokens = [collateral, c.yes, c.no].map(m => getAssociatedTokenAddressSync(m, owner.publicKey));
  if (req.funding) {
    const { SpotDesk } = await import('../../packages/pricefeed/dist/src/native/dex-spot.js');
    await new SpotDesk(c, owner).ensureTokenAccounts(collateral);
    const source = new PublicKey(req.funding);
    const balance = await c.rpc.getTokenAccountBalance(source);
    signatures.push(await c.send(owner, [createTransferInstruction(source, tokens[0], owner.publicKey, BigInt(balance.value.amount))]));
  }
  const registered = await c.registered();
  const { decodeDexMarket } = await import('../../packages/pricefeed/dist/src/native/dex.js');
  const market = await c.rpc.getAccountInfo(registered.yes, 'finalized');
  assert.ok(market);
  const header = decodeDexMarket({ key: registered.yes, ...market });
  const keys = [registered.yes, header.bids, header.asks].map(k => k.toBase58());
  const before = await accounts(keys, 'finalized');
  const output = execFileSync(process.execPath, [join(solana, '../packages/pricefeed/dist/scripts/native-spot/solana-ops.js'),
    req.command, req.binding.engine, ...req.args], { env, encoding: 'utf8', timeout: 120_000 });
  const result = parse(output.trim());
  assert.ok(!json(result).includes('"error"'), output);
  function collect(value: unknown) {
    if (typeof value === 'string' && /^[1-9A-HJ-NP-Za-km-z]{80,90}$/.test(value)) signatures.push(value);
    else if (Array.isArray(value)) value.forEach(collect);
    else if (value && typeof value === 'object') Object.values(value).forEach(collect);
  }
  collect(result);
  assert.ok(signatures.length, `service ${req.command} submitted no transaction: ${output}`);
  if (req.command === 'keeper') {
    const { DatabaseSync } = await import('node:sqlite');
    const journalSignatures = new Set<string>();
    for (const role of ['keeper', 'maker']) {
      const journal = new DatabaseSync(join(keeperState, role + '.sqlite'), { readOnly: true });
      try {
        for (const row of journal.prepare('SELECT body FROM operations').all()) {
          const operation = JSON.parse(String(row.body));
          assert.equal(operation.status, 'finalized');
          assert.equal(operation.outcome, 'succeeded');
          journalSignatures.add(operation.attempts[operation.winningAttempt].transaction.signature);
        }
      } finally { journal.close(); }
    }
    for (const signature of signatures) assert.ok(journalSignatures.has(signature), 'native keeper receipt lacks a finalized W1 journal operation');
    record({ op: 'keeper-durable-journal', operations: journalSignatures.size, signatures });
  }
  const changed = new Set<string>();
  let packet: string | undefined;
  for (const signature of signatures) {
    const status = await confirmed(signature, 'finalized');
    assert.equal(status.err, null);
    lastSignature = signature; lastSlot = status.slot;
    const tx = await rpc('getTransaction', [signature, { commitment: 'finalized', encoding: 'jsonParsed', maxSupportedTransactionVersion: 0 }]);
    assert.equal(tx.meta.err, null);
    assert.ok(Number.isSafeInteger(tx.meta.computeUnitsConsumed) && tx.meta.computeUnitsConsumed <= 1_260_000,
      `service ${req.command} must retain 10% CU headroom`);
    for (const key of tx.transaction.message.accountKeys) if (key.writable) { changed.add(key.pubkey); observed.add(key.pubkey); }
    for (const ix of tx.transaction.message.instructions) {
      if (ix.programId !== c.engineId.toBase58() || !ix.data) continue;
      const anchor = packages('@coral-xyz/anchor');
      const bytes = Buffer.from(anchor.utils.bytes.bs58.decode(ix.data));
      const disc = c.engineIdl.instructions.find(i => i.name === 'submit_observation')!.discriminator;
      if (bytes.subarray(0, 8).equals(Buffer.from(disc))) packet = bytes.subarray(8).toString('hex');
    }
    record({ op: 'service', command: req.command, signature, slot: status.slot, computeUnitsConsumed: tx.meta.computeUnitsConsumed });
  }
  if (req.command === 'publish') {
    assert.equal(result.status, 'COLLECTING');
    assert.equal(packet?.length, 560);
    const after = await accounts(keys, 'finalized', lastSlot);
    assert.deepEqual(after, before, 'publisher DEX accounts changed during the finalized read');
  }
  if (req.command === 'crank') {
    const output = execFileSync(process.execPath, ['--import', 'tsx', '--input-type=module', '-e',
      `import { dexTrades } from './src/server/dex-trades.ts';
       console.log(JSON.stringify(await dexTrades(process.argv[1])));`, req.binding.engine],
      { cwd: join(solana, '../frontend'), env, encoding: 'utf8', timeout: 120_000 });
    const history = parse(output.trim());
    assert.equal(history.complete, true);
    for (const [outcome, tick] of [['yes', '610'], ['no', '380']])
      assert.ok(history.trades.some(t => t.outcome === outcome && t.tick === tick && t.lots === '1000' && t.execution && t.recorded));
    record({ op: 'dex-trades', trades: history.trades.length, complete: history.complete });
  }
  const addresses = [...changed];
  return { result, packet, tokens: tokens.map(k => k.toBase58()), snapshot: { keys, accounts: before }, keys: addresses,
    accounts: await accounts(addresses, 'finalized', lastSlot), clock: await clock() };
}

async function handle(req: Input) {
  if (req.op === 'close') { await close(); record({ op: 'close', lastSignature, lastSlot }); return {}; }
  if (req.op === 'start') {
    if (work) throw new Error('validator already started');
    const payer = pubkey(req.payer), upgrade = pubkey(req.upgrade);
    work = mkdtempSync(join(tmpdir(), 'eros-cp08-validator-'));
    ledger = join(work, 'ledger');
    evidence = join(solana, '../artifacts/port/CP08/runner', basename(work));
    mkdirSync(evidence, { recursive: true });
    validator = binary('solana-test-validator'); ledgerTool = binary('agave-ledger-tool');
    const port = await freePort();
    rpcUrl = `http://${host}:${port}`;
    common = ['--quiet', '--ledger', ledger, '--bind-address', host, '--rpc-port', String(port), '--slots-per-epoch', '2000000',
      // One private epoch holds the CP06 scenarios' 7-day warp (2.5 slots/s); a warp may not leave the epoch.
      '--mint', payer, '--faucet-port', String(port + 2), '--gossip-port', String(port + 3), '--dynamic-port-range', `${port + 8}-${port + 39}`];
    // Opt-in (CP12 dev stack): the test validator keeps only 10,000 shreds (~150 busy slots) by default, too few for an
    // indexer to follow; the dev stack raises it. Unset for every test run, so test behaviour is unchanged.
    const shreds = process.env.EROS_VALIDATOR_LEDGER_SHREDS;
    if (shreds !== undefined) {
      if (!/^[1-9]\d{0,8}$/.test(shreds)) throw new Error('EROS_VALIDATOR_LEDGER_SHREDS must be a positive shred count');
      common.push('--limit-ledger-size', shreds);
    }
    for (const name of ['eros_native', 'eros_engine', 'eros_oracle', 'eros_venue']) {
      const id = pubkey(parse(readFileSync(join(solana, 'idl', name + '.json'), 'utf8')).address);
      const file = join(solana, 'target/deploy', name + '.so');
      record({ program: name, id, file, sha256: hash(readFileSync(file)) });
      common.push('--upgradeable-program', id, file, upgrade);
    }
    const pin = parse(readFileSync(join(solana, 'tests/fixtures/openbook-pin.json'), 'utf8'));
    const file = join(solana, 'tests/fixtures/openbook_v2.so');
    const bytes = readFileSync(file);
    const sha256 = hash(bytes);
    const builds: { sha256: string; bytes: number }[] = Object.values(pin.executables);
    if (!builds.some(p => p.bytes === bytes.length && p.sha256 === sha256)) throw new Error('OpenBook binary pin mismatch');
    record({ program: pin.dex, id: pin.program_id, file, sha256 });
    common.push('--bpf-program', pubkey(pin.program_id), file);
    // Opt-in (CP13 local stack): genesis programs and accounts that cannot be created by a transaction, e.g. the CRE
    // CLI's mock forwarder state at the address the CLI pins. Unset for every test run, so test behaviour is unchanged.
    const extra = process.env.EROS_VALIDATOR_GENESIS;
    if (extra) {
      const g = parse(readFileSync(extra, 'utf8')) as { programs: { id: string; file: string }[]; accounts: { pubkey: string; file: string }[] };
      for (const p of g.programs) { record({ program: p.file, id: pubkey(p.id), sha256: hash(readFileSync(p.file)) }); common.push('--bpf-program', p.id, p.file); }
      for (const a of g.accounts) common.push('--account', pubkey(a.pubkey), a.file);
    }
    await launch([]);
    genesisHash = await rpc('getGenesisHash');
    observed.add(payer);
    const result = { rpcUrl, genesisHash, clock: await clock(), artifact: evidence };
    record({ op: req.op, ...result });
    return result;
  }
  if (!child) throw new Error('validator is not running');
  if (req.op === 'cp09') {
    if (lastSignature) {
      const status = await confirmed(lastSignature, 'finalized');
      if (status.err) throw new Error('Fixture setup transaction failed before runner handoff');
    }
    // Reuse the owned validator and established deployment helpers, then hand off
    // tested operations to the shipped TS packages. Keys travel only over stdin.
    const runnerEnv = { ...process.env };
    // The outer node:test process uses a binary IPC reporter. This separately
    // executed runner reports ordinary TAP and its public JSON result on stdout.
    delete runnerEnv.NODE_TEST_CONTEXT;
    const runner = spawn(process.execPath, [
      '--import', join(solana, 'tests/cp09/node_modules/tsx/dist/loader.mjs'),
      process.env.EROS_CP10_RUNNER ?? join(solana, 'tests/cp09/runner.ts'),
    ], { cwd: solana, env: runnerEnv, stdio: ['pipe', 'pipe', 'pipe'] });
    let output = '';
    runner.stdout.on('data', data => {
      output += data.toString(); appendFileSync(join(evidence, 'cp09.log'), data);
    });
    runner.stderr.on('data', data => {
      process.stderr.write(data); appendFileSync(join(evidence, 'cp09.log'), data);
    });
    // CP13: a long-running runner may warp the clock (POST /advance {unixTimestamp}) while this op is in progress.
    // Loopback only; requests are served one at a time, as the NDJSON loop would.
    let queue = Promise.resolve();
    const control = createHttpServer((request, response) => {
      let body = '';
      request.on('data', data => { body += data; });
      request.on('end', () => { queue = queue.then(async () => {
        try {
          if (request.method !== 'POST' || request.url !== '/advance') throw new Error('not found');
          const after = await advance(Number(parse(body).unixTimestamp));
          response.writeHead(200, { 'content-type': 'application/json' }).end(json({ clock: after }));
        } catch (error) { response.writeHead(500, { 'content-type': 'application/json' }).end(json({ error: String(error) })); }
      }); });
    });
    await new Promise<void>(ok => control.listen(0, host, ok));
    runner.stdin.end(json({ ...req.fixture, rpcUrl, genesisHash,
      artifact: evidence, clock: await clock(), advanceUrl: `http://${host}:${(control.address() as { port: number }).port}/advance` }));
    const code = await new Promise<number | null>((ok, bad) => {
      runner.once('error', bad); runner.once('close', ok);
    }).finally(() => new Promise<void>(ok => control.close(() => ok())));
    const result = output.split('\n').find(line => line.startsWith('CP09_RESULT:'));
    if (code !== 0 || !result) throw new Error(`CP09 TypeScript workflows exited ${code}: ${output}`);
    const value = parse(result.slice('CP09_RESULT:'.length));
    record({ op: 'cp09', ...value });
    return value;
  }
  if (req.op === 'cp11') {
    // CP11: the indexer against this validator. Wait for the scenario's last transaction to finalize, then run the
    // indexer runner with the validator's RPC; it reports public results only.
    let untilSlot = lastSlot;
    if (lastSignature) {
      const status = await confirmed(lastSignature, 'finalized');
      if (status.err) throw new Error('Scenario transaction failed before indexer handoff');
      untilSlot = status.slot;
    }
    const runnerEnv = { ...process.env };
    delete runnerEnv.NODE_TEST_CONTEXT;
    const runner = spawn(process.execPath, [
      '--import', join(solana, 'indexer/node_modules/tsx/dist/loader.mjs'),
      join(solana, 'indexer/test/support/cp11-runner.ts'),
    ], { cwd: join(solana, 'indexer'), env: runnerEnv, stdio: ['pipe', 'pipe', 'pipe'] });
    let output = '';
    runner.stdout.on('data', data => { output += data.toString(); appendFileSync(join(evidence, 'cp11.log'), data); });
    runner.stderr.on('data', data => { process.stderr.write(data); appendFileSync(join(evidence, 'cp11.log'), data); });
    runner.stdin.end(json({ untilSlot, ...req.request, rpcUrl }));
    const code = await new Promise<number | null>((ok, bad) => { runner.once('error', bad); runner.once('close', ok); });
    const result = output.split('\n').find(line => line.startsWith('CP11_RESULT:'));
    if (code !== 0 || !result) throw new Error(`CP11 indexer runner exited ${code}: ${output.slice(-2000)}`);
    const value = parse(result.slice('CP11_RESULT:'.length));
    record({ op: 'cp11', mode: (req.request as { mode?: string }).mode, untilSlot });
    return { result: value, clock: await clock() };
  }
  if (req.op === 'service') return service(req);
  if (req.op === 'advance') return { clock: await advance(req.unixTimestamp), genesisHash };
  if (req.op === 'context') {
    const value = await until('fresh confirmed blockhash', async () => {
      const { value } = await rpc('getLatestBlockhash', [{ commitment: 'confirmed' }]);
      return value.blockhash === previousBlockhash ? null : value;
    });
    previousBlockhash = value.blockhash;
    return { ...value, clock: await clock() };
  }
  if (req.op === 'fund') {
    const address = pubkey(req.address);
    const signature: string = await rpc('requestAirdrop', [address, req.lamports, { commitment: 'confirmed' }]);
    const status = await confirmed(signature, 'confirmed');
    if (status.err) throw new Error(`airdrop ${signature}: ${json(status.err)}`);
    lastSignature = signature; lastSlot = status.slot; observed.add(address);
    const [account] = await accounts([address], 'confirmed', lastSlot);
    if (!account) throw new Error('airdrop produced no account');
    record({ op: req.op, address, amount: req.lamports, signature, slot: lastSlot, lamports: account.lamports });
    return { signature, account, clock: await clock() };
  }
  if (req.op !== 'send') throw new Error('unknown operation');
  const keys = req.accounts.map(pubkey);
  const signature: string = await rpc('sendTransaction', [req.transaction, { encoding: 'base64', skipPreflight: true, preflightCommitment: 'confirmed' }]);
  const status = await confirmed(signature, 'confirmed');
  lastSignature = signature; lastSlot = status.slot;
  const tx = await until('confirmed transaction metadata', () => rpc('getTransaction', [signature, {
    commitment: 'confirmed', encoding: 'json', maxSupportedTransactionVersion: 0 }]));
  const { err, logMessages, returnData, computeUnitsConsumed } = tx.meta;
  const receipt = { signature, slot: tx.slot, logs: logMessages ?? [], computeUnitsConsumed, returnData: returnData ?? null };
  record({ op: req.op, label: req.label, err, ...receipt });
  if (err || status.err) throw new Error(`transaction ${signature}: ${json(err ?? status.err)} ${json(logMessages)}`);
  for (const key of keys) observed.add(key);
  return { ...receipt, accounts: await accounts(keys, 'confirmed', tx.slot), clock: await clock() };
}

const input = createInterface({ input: process.stdin, crlfDelay: Infinity });
for (const signal of ['SIGINT', 'SIGTERM'] as const) process.once(signal, () => void close().finally(() => process.exit(1)));
try {
  for await (const line of input) {
    try {
      const request: Input = parse(line);
      const result = await handle(request);
      process.stdout.write(json({ ok: true, ...result }) + '\n');
      if (request.op === 'close') break;
    } catch (error) {
      const message = String(error);
      record({ error: message });
      process.stdout.write(json({ ok: false, error: message }) + '\n');
    }
  }
} finally { input.close(); await close(); }
// SDK connections used by service setup may retain WebSocket reconnect timers.
// The owned validator and temporary ledger are already closed before this process exits.
process.stdout.end(() => process.exit(0));
