import assert from 'node:assert/strict';
import { spawn, execFile, type ChildProcess } from 'node:child_process';
import { readFile, mkdir, writeFile } from 'node:fs/promises';
import { createServer } from 'node:net';
import { fileURLToPath } from 'node:url';
import { promisify } from 'node:util';
import { createPublicClient, createWalletClient, http, keccak256, toBytes, type Abi, type Address, type Hex } from 'viem';
import { privateKeyToAccount, generatePrivateKey } from 'viem/accounts';
import { foundry } from 'viem/chains';
import { createEvmChain } from '@eros/chain/evm';
import { observationDigest } from '../../../packages/pricefeed/src/wire.js';
import { engineAbi } from '../../../frontend/src/abi/engine.js';

const root = fileURLToPath(new URL('../../../', import.meta.url));
const delay = (ms: number) => new Promise<void>(done => setTimeout(done, ms));
export type TradeJourney = {
  depositedAtoms: bigint; allocatedAtoms: bigint;
  order: { lots: bigint; tick: number; isBid: boolean };
  orderPresentAfterCancel: boolean; freeAtomsAfterRelease: bigint; freeAtomsAfterWithdraw: bigint;
  initialTokenAtoms: bigint; finalTokenAtoms: bigint; confirmedTransactions: number;
  decodedEvents: number; subscriptionEvents: number; eventsAfterUnsubscribe: number; returnDataChecked?: boolean;
  computeUnits?: bigint[];
};

export async function runSolanaTradeJourney(): Promise<TradeJourney> {
  const { stdout } = await promisify(execFile)('cargo', ['+1.96.0', 'test', '--manifest-path', 'solana/Cargo.toml',
    '-p', 'eros-oracle-tests', '--test', 'cp09', '--', '--ignored', '--exact', 'cp09_real_validator_workflows', '--nocapture'], {
    cwd: root, env: { ...process.env, EROS_NATIVE_VALIDATOR: '1', CARGO_PROFILE_DEV_DEBUG: '0' },
    maxBuffer: 20 * 1024 * 1024, timeout: 600_000,
  });
  await mkdir(root + 'artifacts/port/CP09', { recursive: true });
  await writeFile(root + 'artifacts/port/CP09/solana-workflow.log', stdout);
  const line = stdout.split('\n').find(line => line.startsWith('CP09_RESULT:'));
  assert.ok(line, 'real-validator runner returned its public results');
  return JSON.parse(line.slice('CP09_RESULT:'.length), (_key, value) =>
    typeof value === 'string' && /^\d+$/.test(value) ? BigInt(value) : value) as TradeJourney;
}

async function port(): Promise<number> {
  const server = createServer();
  await new Promise<void>(done => server.listen(0, '127.0.0.1', done));
  const value = server.address();
  assert.ok(value && typeof value === 'object');
  await new Promise<void>((done, fail) => server.close(error => error ? fail(error) : done()));
  return value.port;
}
async function close(child: ChildProcess) {
  if (child.exitCode !== null || child.signalCode !== null) return;
  const exited = new Promise<void>(done => child.once('exit', () => done()));
  child.kill('SIGTERM');
  const timeout = setTimeout(() => child.kill('SIGKILL'), 5000);
  try { await exited; } finally { clearTimeout(timeout); }
}

export async function runEvmTradeJourney(): Promise<TradeJourney> {
  assert.match((await promisify(execFile)('anvil', ['--version'])).stdout, /Version: 1\.8\.3/);
  const rpcUrl = `http://127.0.0.1:${await port()}`;
  const child = spawn('anvil', ['--network', 'monad', '--hardfork', 'monad:MonadTen', '--chain-id', '31337',
    '--host', '127.0.0.1', '--port', new URL(rpcUrl).port, '--gas-limit', '30000000', '--code-size-limit', '131072', '--silent'],
    { stdio: ['ignore', 'pipe', 'pipe'] });
  let logs = '';
  child.stdout!.on('data', data => { logs += data.toString(); });
  child.stderr!.on('data', data => { logs += data.toString(); });
  let stopSubscription: (() => Promise<void>) | undefined;
  try {
    const publicClient = createPublicClient({ chain: foundry, transport: http(rpcUrl), pollingInterval: 50 });
    for (let i = 0; ; i++) {
      try { if (await publicClient.getChainId() === 31337) break; } catch { /* Await owned Anvil startup. */ }
      assert.ok(i < 100 && child.exitCode === null, `Anvil startup failed: ${logs}`);
      await delay(100);
    }
    const accounts = await createWalletClient({ chain: foundry, transport: http(rpcUrl) }).getAddresses();
    const controller = accounts[0], trader = accounts[1];
    const walletClient = createWalletClient({ account: controller, chain: foundry, transport: http(rpcUrl) });
    const admin = createEvmChain({ publicClient, walletClient });
    const chain = createEvmChain({ publicClient, walletClient: createWalletClient({ account: trader, chain: foundry, transport: http(rpcUrl) }) });
    assert.deepEqual(await chain.reads({ identity: true }), { chain: 'evm', chainId: 31337 });
    async function artifact(name: string, source = name) {
      return JSON.parse(await readFile(`${root}contracts/out/${source}.sol/${name}.json`, 'utf8')) as { abi: Abi; bytecode: { object: Hex } };
    }
    async function deploy(name: string, args: readonly unknown[], source = name) {
      const code = await artifact(name, source);
      const hash = await walletClient.deployContract({ account: controller, abi: code.abi, bytecode: code.bytecode.object, args, gas: 29_000_000n });
      const receipt = await publicClient.waitForTransactionReceipt({ hash });
      assert.equal(receipt.status, 'success'); assert.ok(receipt.contractAddress);
      return { address: receipt.contractAddress, abi: code.abi };
    }
    const token = await deploy('TestnetRiskCollateral', [controller], 'TestnetRiskFixtures');
    const vault = await deploy('CollateralVault', [token.address, controller]);
    const authority = await deploy('TestnetResolutionAuthority', [controller], 'TestnetRiskFixtures');
    const index = privateKeyToAccount(generatePrivateKey());
    // An EVM epoch ends at the next whole hour; the INDEX window below warps 310 s. Start just after a whole hour (as
    // scripts/integration/local-stack.py does before its rollover) so the journey never crosses epoch.end, whatever the
    // wall-clock time of the run.
    const anvil = (method: string, params: unknown[] = []) => fetch(rpcUrl, { method: 'POST',
      headers: { 'content-type': 'application/json' }, body: JSON.stringify({ jsonrpc: '2.0', id: 1, method, params }) });
    await anvil('evm_setNextBlockTimestamp', [Number(((await publicClient.getBlock()).timestamp / 3600n + 1n) * 3600n + 1n)]);
    await anvil('evm_mine');
    const listedAt = (await publicClient.getBlock()).timestamp;
    const hash = (s: string) => keccak256(toBytes(s));
    const listing = {
      marketId: hash('cp09-market'), token: token.address, registry: controller, resolutionAuthority: authority.address,
      monitor: controller, governance: controller, listedAt, scheduledT: listedAt + 864000n,
      sourceHash: hash('cp09-source'), rulesHash: hash('cp09-rules'),
      invalidRule: { fallbackListed: true, captureGraceSecs: 3600n, fallbackPriceWad: 500_000_000_000_000_000n, voidSecs: 2592000n },
      template: 0, deploymentCapX: 1n, maxTraders: 1024, indexSourceId: hash('cp09-index'), indexSigner: index.address,
      indexRulesHash: hash('cp09-index-rules'), depthNLots: 500n, maxSpreadWad: 50_000_000_000_000_000n,
      bootstrapBandWad: 50_000_000_000_000_000n, minOrderLots: 1n, maxOrderLots: 4294967296n,
      maxLiqLotsPerBlock: 0n, fundingEnabled: false,
    };
    const engine = { ...await deploy('BookRiskEngine', [vault.address, controller, listing]), abi: engineAbi };
    const write = async (adapter: typeof chain, contract: { address: Address; abi: Abi }, functionName: string, args: readonly unknown[] = []) => {
      const built = await adapter.buildTx({ ...contract, functionName, args });
      return { result: built.result, receipt: await adapter.confirm(await adapter.send(built)) };
    };
    await write(admin, vault, 'registerEngine', [engine.address]);
    await write(admin, token, 'mint', [controller, 10_000_000_000n]);
    await write(admin, token, 'mint', [trader, 2_000_000n]);
    await write(admin, token, 'approve', [vault.address, 10_000_000_000n]);
    await write(admin, vault, 'deposit', [10_000_000_000n]);
    await write(admin, vault, 'allocate', [engine.address, 10_000_000_000n, true]);
    await write(admin, engine, 'activateMarket');
    // Production-profile Anvil needs a complete 300-second INDEX window. The
    // existing publisher signs independently chosen constant 0.5 fixture samples.
    const start = (await publicClient.getBlock()).timestamp;
    await anvil('evm_setNextBlockTimestamp', [Number(start + 310n)]);
    for (let i = 0n; i <= 31n; i++) {
      const at = start + i * 10n;
      const o = { marketId: listing.marketId, sourceId: listing.indexSourceId, sequence: i + 1n,
        observedAt: at, publishedAt: at, priceWad: 500_000_000_000_000_000n,
        impactBidWad: 490_000_000_000_000_000n, impactAskWad: 510_000_000_000_000_000n,
        bidDepthLots: 500n, askDepthLots: 500n, sourceRulesHash: listing.indexRulesHash };
      const signature = await index.sign({ hash: observationDigest(o, 31337n, engine.address) });
      await write(admin, engine, 'submitObservation', [o, signature]);
    }
    const balance = () => chain.reads({ ...token, functionName: 'balanceOf', args: [trader] }) as Promise<bigint>;
    const free = () => chain.reads({ ...vault, functionName: 'freeAtoms', args: [trader] }) as Promise<bigint>;
    const initialTokenAtoms = await balance();
    let subscriptionEvents = 0;
    const stop = await chain.subscribeEvents(engine, () => { subscriptionEvents++; });
    stopSubscription = stop;
    await delay(150);
    let confirmedTransactions = 0, decodedEvents = 0, engineLogs = 0;
    const transact = async (contract: { address: Address; abi: Abi }, name: string, args: readonly unknown[] = []) => {
      const response = await write(chain, contract, name, args);
      confirmedTransactions++; decodedEvents += response.receipt.events.length;
      engineLogs += (response.receipt.raw as { logs: { address: Address }[] }).logs
        .filter(log => log.address.toLowerCase() === engine.address.toLowerCase()).length;
      return response;
    };
    await transact(token, 'approve', [vault.address, 1_000_000n]);
    await transact(vault, 'deposit', [1_000_000n]);
    const depositedAtoms = initialTokenAtoms - await balance();
    assert.equal(await free(), 1_000_000n);
    const beforeAllocation = await free();
    await transact(vault, 'allocate', [engine.address, 1_000_000n, false]);
    const allocatedAtoms = beforeAllocation - await free();
    assert.equal(await free(), 0n);
    const placed = await transact(engine, 'placeOrder', [{ kind: 2, isBuy: true, reduceOnly: false,
      tick: 500, size: 2n, maxFills: 8, expiryBlock: 0 }]);
    const id = placed.result as number;
    assert.ok(id > 0);
    const placedEvent = placed.receipt.events.find(event => event.name === 'OrderPlaced');
    assert.ok(placedEvent, 'confirmed transaction emitted OrderPlaced');
    assert.equal(placedEvent.data.id, id, 'confirmed order ID agrees with the simulation return');
    type Order = { size: bigint; tick: number; flags: number };
    const order = await chain.reads({ ...engine, functionName: 'getOrder', args: [id] }) as Order;
    await transact(engine, 'cancel', [id]);
    const cancelled = await chain.reads({ ...engine, functionName: 'getOrder', args: [id] }) as Order;
    await transact(engine, 'release', [1_000_000n]);
    const freeAtomsAfterRelease = await free();
    await transact(vault, 'withdraw', [1_000_000n]);
    for (let i = 0; subscriptionEvents < engineLogs && i < 200; i++) await delay(50);
    await stop();
    const before = subscriptionEvents;
    await write(admin, engine, 'requestReduceOnly', [hash('cleanup-check')]);
    await delay(150);
    return { depositedAtoms, allocatedAtoms,
      order: { lots: order.size, tick: order.tick, isBid: (order.flags & 1) !== 0 },
      orderPresentAfterCancel: cancelled.size !== 0n, freeAtomsAfterRelease, freeAtomsAfterWithdraw: await free(),
      initialTokenAtoms, finalTokenAtoms: await balance(), confirmedTransactions, decodedEvents,
      subscriptionEvents: before, eventsAfterUnsubscribe: subscriptionEvents - before };
  } finally {
    await stopSubscription?.();
    await close(child);
    await mkdir(root + 'artifacts/port/CP09', { recursive: true });
    await writeFile(root + 'artifacts/port/CP09/anvil.log', logs);
  }
}
