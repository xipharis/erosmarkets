#!/usr/bin/env node
// Invoke through scripts/native-market/solana-ops.sh. Its help lists arguments and signer roles.
import { followPolicy, loadFollow, nextFair, perpPositionLots, saveFollow } from '../../src/native/spot-follow.js';
import { isAbsolute, relative, resolve } from 'node:path';
import { readFileSync, realpathSync } from 'node:fs';
import { setTimeout as sleep } from 'node:timers/promises';
import { DexChain, readKeypair } from '../../src/native/dex-chain.js';
import { envUint, NativeKeeper, quotes, breaker, durableNativeTransport } from '../../src/native/dex-keeper.js';
import { publish, listingRules } from '../../src/native/dex-publisher.js';
import { SpotDesk } from '../../src/native/dex-spot.js';
import { json } from '../../src/math.js';
import { createSolanaRpc } from '@solana/kit';
import { readSolanaRoleSigner } from '@eros/solana-tx';
import { parseSolanaManifest, verifySolanaManifest, type ManifestTrust } from '@eros/solana-clients/manifest';
import { parseSolanaFeeBudget } from '../../src/solana-service.js';
import { parseDexManifest } from '../../src/native/dex-history.js';
import { solanaServiceError } from '@eros/chain/solana';

/** The original quote: one level of `lots` on each side, `half` ticks from the centre. */
const single = (half: bigint, lots: bigint) => ({ bidTicks: half, askTicks: half, lots, levels: 1n, levelTicks: 1n });
try {
const [cmd, engine, ...args] = process.argv.slice(2);
// Additive service target. The existing explicit commands remain selectable.
if (cmd === 'cp10-keeper') {
  if (!engine || args.length) throw new Error('CP10_NATIVE_PRIVATE_CONFIG_REQUIRED');
  const cfg = JSON.parse(readFileSync(engine, 'utf8')) as { deploymentManifestPath: string; trustPath: string;
    nativeManifestPath: string; marketId: string; rpcUrl: string; stateDir: string; intervalMs: number;
    roles: Record<string, { keypairPath: string; budget: unknown }>; spotQuotes?: { fairTick: string; halfTicks: string; lots: string } };
  const repo = resolve(import.meta.dirname, '../../../../..');
  if (!Number.isSafeInteger(cfg.intervalMs) || cfg.intervalMs < 1 || cfg.intervalMs > 2_147_483_647) throw new Error('INVALID_NATIVE_INTERVAL');
  const manifest = parseSolanaManifest(JSON.parse(readFileSync(cfg.deploymentManifestPath, 'utf8')));
  await verifySolanaManifest(manifest, { rpc: createSolanaRpc(cfg.rpcUrl), trusted: JSON.parse(readFileSync(cfg.trustPath, 'utf8')) as ManifestTrust });
  const native = parseDexManifest(JSON.parse(readFileSync(cfg.nativeManifestPath, 'utf8')));
  if (native.genesisHash !== manifest.genesisHash) throw new Error('NATIVE_MANIFEST_GENESIS_MISMATCH');
  const binding = native.markets.find(m => m.marketId === cfg.marketId);
  if (!binding) throw new Error('NATIVE_MARKET_NOT_IN_MANIFEST');
  process.env.SOLANA_NATIVE_MANIFEST = cfg.nativeManifestPath;
  process.env.SOLANA_NATIVE_RPC = cfg.rpcUrl;
  const chain = await DexChain.connect(binding.engine, true, repo);
  const roles = [];
  for (const [name, spec] of Object.entries(cfg.roles)) {
    if (!['keeper', 'maker', 'monitor'].includes(name) || !isAbsolute(spec.keypairPath)) throw new Error('INVALID_NATIVE_ROLE');
    const path = realpathSync(spec.keypairPath), rel = relative(realpathSync(repo), path);
    if (rel === '' || !rel.startsWith('../') && !isAbsolute(rel)) throw new Error('SOLANA_KEYS_MUST_BE_OUTSIDE_REPOSITORY');
    await readSolanaRoleSigner({ path, role: 'native-' + name });
    roles.push({ name, keypair: readKeypair(path), budget: parseSolanaFeeBudget(spec.budget) });
  }
  const payer = roles.find(role => role.name === 'keeper')?.keypair;
  const maker = roles.find(role => role.name === 'maker')?.keypair;
  const monitor = roles.find(role => role.name === 'monitor')?.keypair;
  if (!payer || !maker) throw new Error('NATIVE_KEEPER_AND_MAKER_REQUIRED');
  const spot = chain.engine.equals((await import('../../src/native/dex-chain.js')).pda(chain.nativeId, 'spot_anchor', chain.marketId));
  if (monitor && !spot && !(await chain.engineState(true)).monitor.equals(monitor.publicKey)) throw new Error('NATIVE_MONITOR_ROLE_MISMATCH');
  const durable = await durableNativeTransport(chain, cfg.stateDir, roles), desk = new SpotDesk(chain, payer);
  const keeper = spot ? undefined : new NativeKeeper(chain, payer, maker, monitor);
  let stopped = false;
  const stop = () => { stopped = true; };
  process.once('SIGTERM', stop); process.once('SIGINT', stop);
  try {
    while (!stopped) {
      const result = keeper ? await keeper.pass(() => desk.crank()) : await desk.crank();
      if (spot && cfg.spotQuotes) {
        const q = cfg.spotQuotes;
        if (![q.fairTick, q.halfTicks, q.lots].every(v => /^(0|[1-9]\d*)$/.test(v))) throw new Error('INVALID_SPOT_QUOTE');
        await new SpotDesk(chain, maker).quoteSpot(BigInt(q.fairTick), single(BigInt(q.halfTicks), BigInt(q.lots)));
      }
      console.log(json(result));
      if (keeper && 'marketClosed' in result && result.marketClosed) break;
      if (!stopped) await sleep(cfg.intervalMs);
    }
  } finally { durable.close(); process.removeListener('SIGTERM', stop); process.removeListener('SIGINT', stop); }
  process.exit(0);
}
const usage = `solana-ops.sh COMMAND ENGINE [arguments]
  create-markets YES_KEYPAIR NO_KEYPAIR      governance creates and registers both books, retry with the same files
  rules SOURCE_ID_HEX DEPTH_LOTS SPREAD_WAD  print immutable OpenBook source-rules hash before listing
  publish [rounds] [interval-ms]            publisher signs the finalized YES book, 0 rounds runs continuously
  arb split-sell|buy-merge CLAIMS           execute an entire profitable complete-set trade atomically
  spot-quotes FAIR_TICK HALF_TICKS LOTS     replace post-only YES and NO quotes on a dedicated maker wallet
  spot-follow STATE OPEN_TICK BID_TICKS LEVEL_LOTS LEVELS LEVEL_TICKS
                                           a ladder on both books (best YES ask at the centre, NO ask at 1 − centre, so the two
                                           buy prices sum to 1), centred where net YES demand (spot + perp makers) moved it
  cancel-spot                              cancel both books and settle free balances
  split|merge ATOMS / redeem YES_ATOMS NO_ATOMS / sync
  crank                                    consume pending fills and out events on both registered books
  quotes                                   re-quote the perp around its guarded INDEX
  breaker                                  report restriction, clear only with SOLANA_MONITOR_KEYPAIR
  keeper [rounds] [interval-ms]             crank, roll, activate, liquidate, check breaker, quote and sample
  cp10-keeper PRIVATE_CONFIG                verified manifest/trust and durable role-separated keeper
SOLANA_NATIVE_MANIFEST is a JSON file with genesisHash and markets[{marketId,engine,vault,registration}].
marketId is 64 lower-case hex digits. Other keys are base58. SOLANA_NATIVE_RPC defaults to loopback.
SOLANA_KEYPAIR is the fee payer, governance for create-markets, trader for arb or spot-quotes.
SOLANA_PUBLISHER_KEYPAIR and SOLANA_MAKER_KEYPAIR select the respective signing roles.
keeper requires SOLANA_KEEPER_STATE_DIRECTORY and SOLANA_KEEPER_FEE_BUDGET (JSON).
Store keypair files outside the repository. All writes require a local-validator endpoint.`;
if (!cmd || cmd === '--help' || cmd === 'help') { console.log(usage); process.exit(0); }
if (!engine) throw new Error(usage);
const counts = new Map<string, [number, number]>([
  ['create-markets',[2,2]], ['rules',[3,3]], ['publish',[0,2]], ['arb',[2,2]], ['spot-quotes',[3,3]], ['spot-follow',[6,6]], ['cancel-spot',[0,0]],
  ['split',[1,1]], ['merge',[1,1]], ['redeem',[2,2]], ['sync',[0,0]], ['crank',[0,0]], ['quotes',[0,0]], ['breaker',[0,0]], ['keeper',[0,2]]
]);
const range = counts.get(cmd);
if (!range || args.length < range[0] || args.length > range[1]) throw new Error(usage);
const uint = (s: string | undefined) => {
  if (s === undefined || !/^(0|[1-9]\d*)$/.test(s)) throw new Error('Unsigned decimal argument required');
  return BigInt(s);
};
const root = resolve(import.meta.dirname, '../../../../..');
const c = await DexChain.connect(engine, cmd !== 'rules', root);
if (cmd === 'rules') {
  if (!/^[a-f0-9]{64}$/.test(args[0]!)) throw new Error('Source ID must be 32 bytes of lowercase hex');
  console.log(await listingRules(c, Buffer.from(args[0]!, 'hex'), uint(args[1]), uint(args[2])));
} else {
  const payer = readKeypair(process.env.SOLANA_KEYPAIR);
  const desk = new SpotDesk(c, payer);
  const monitor = process.env.SOLANA_MONITOR_KEYPAIR ? readKeypair(process.env.SOLANA_MONITOR_KEYPAIR) : undefined;
  let output: unknown;
  switch (cmd) {
    case 'create-markets': output = await desk.createMarkets(readKeypair(args[0]), readKeypair(args[1])); break;
    case 'arb':
      if (args[0] !== 'split-sell' && args[0] !== 'buy-merge') throw new Error(usage);
      output = await desk.arbitrage(args[0], uint(args[1])); break;
    case 'spot-quotes': output = await desk.quoteSpot(uint(args[0]), single(uint(args[1]), uint(args[2]))); break;
    case 'spot-follow': {
      // Perp makers: SOLANA_PERP_MAKERS is a comma-separated list of their keypair files (only the public keys are used).
      const perpOwners = (process.env.SOLANA_PERP_MAKERS ?? '').split(',').filter(Boolean).map(f => readKeypair(f).publicKey.toBase58());
      const state = await c.engineState(), k = state.keys;
      const perp = await perpPositionLots(c.rpc.rpcEndpoint, { market: k.market.toBase58(), traders: k.traders!.toBase58(),
        observations: k.observations!.toBase58(), reserve: k.reserve!.toBase58() }, perpOwners);
      const held = await desk.heldNetLots() + perp;
      const shape = { bidTicks: uint(args[2]), askTicks: 0n, lots: uint(args[3]), levels: uint(args[4]), levelTicks: uint(args[5]) };
      const next = nextFair(loadFollow(args[0]!), held, followPolicy(uint(args[1]), shape, uint(process.env.MIN_TICK ?? '30')));
      const txs = await desk.quoteSpot(next.fair, shape);
      saveFollow(args[0]!, next); // only after the quotes are placed, so a failed round is retried from the same state
      output = { fair: next.fair, move: next.move, demandLots: next.demandLots, heldLots: held, perpLots: perp, txs };
      break;
    }
    case 'cancel-spot': output = await desk.quoteSpot(0n, undefined); break;
    case 'split': case 'merge': case 'redeem': {
      const { collateral } = await c.vaultState();
      await desk.ensureTokenAccounts(collateral);
      output = await c.send(payer, [c.setIx(cmd, payer.publicKey, collateral, uint(args[0]), cmd === 'redeem' ? uint(args[1]) : undefined)]);
      break;
    }
    case 'sync': output = await c.send(payer, [c.ix('native', 'sync_resolution', { market: c.engine })]); break;
    case 'crank': output = await desk.crank(); break;
    case 'breaker': output = await breaker(c, payer, monitor); break;
    case 'quotes': output = await quotes(c, readKeypair(process.env.SOLANA_MAKER_KEYPAIR), true); break;
    case 'publish': case 'keeper': {
      const rounds = uint(args[0] ?? '1'), interval = uint(args[1] ?? (cmd === 'publish' ? '5000' : '90000'));
      if (interval < 1n || interval > 2147483647n) throw new Error('Interval must fit the Node timer');
      const signer = cmd === 'publish' ? readKeypair(process.env.SOLANA_PUBLISHER_KEYPAIR) : undefined;
      const keeper = cmd === 'keeper' ? new NativeKeeper(c, payer, readKeypair(process.env.SOLANA_MAKER_KEYPAIR), monitor) : undefined;
      const directory = process.env.SOLANA_KEEPER_STATE_DIRECTORY, rawBudget = process.env.SOLANA_KEEPER_FEE_BUDGET;
      if (keeper && (!directory || !rawBudget)) throw new Error('SOLANA_KEEPER_STATE_DIRECTORY_AND_FEE_BUDGET_REQUIRED');
      const durable = keeper && directory && rawBudget ? await durableNativeTransport(c, directory,
        [{ name: 'keeper', keypair: payer }, { name: 'maker', keypair: keeper.maker },
          ...(monitor ? [{ name: 'monitor', keypair: monitor }] : [])]
          .map(role => ({ ...role, budget: parseSolanaFeeBudget(JSON.parse(rawBudget)) }))) : undefined;
      let failures = 0;
      try {
      for (let i = 0n; !rounds || i < rounds; i++) {
        try {
          const result = keeper ? await keeper.pass(() => desk.crank()) :
            await publish(c, signer!, payer, envUint('MINIMUM_HEADROOM_MS', '5000'));
          console.log(json(result)); failures = 0;
          if ('marketClosed' in result && result.marketClosed) break;
        } catch (e) {
          const message = e instanceof Error ? e.message : String(e);
          if (/IDENTITY|QUARANTINED|BALANCE_TOO_LOW/.test(message) || ++failures >= 5 || (rounds && i + 1n === rounds)) throw e;
          console.error(json({ withheld: message }));
        }
        if (!rounds || i + 1n < rounds) await sleep(Number(interval));
      }
      } finally { durable?.close(); }
      break;
    }
  }
  if (output !== undefined) console.log(json(output));
}
} catch (error) {
  console.error(JSON.stringify({ error: solanaServiceError(error) }));
  process.exitCode = 1;
}
