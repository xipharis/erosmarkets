// CP14 deployment tool: deploys and initialises the Eros Solana programs on devnet (tasks 2-3), or rehearses the
// same sequence on a local validator. Idempotent: every step is recorded (tmp/devnet/<cluster>/record.json, public
// values only) and re-checked on chain, so an interrupted run resumes.
//
//   node --import tsx deploy.ts <command> --cluster local|devnet [--rpc URL] [--send]
//   commands: keys | plan | programs | core | native | verify | all | report | market <slug> | manifest <slug>... [--publish]
//
// Nothing is sent to devnet without --send. Mainnet is refused (CLAUDE.md: not authorized).
import {
  address, createNoopSigner, generateKeyPairSigner, getAddressEncoder, getBase58Encoder,
  getProgramDerivedAddress, lamports, type Address, type Instruction, type KeyPairSigner, type TransactionSigner,
} from '@solana/kit';
import { getCreateAccountInstruction, getTransferSolInstruction, SYSTEM_PROGRAM_ADDRESS } from '@solana-program/system';
import { getInitializeMint2Instruction, getMintSize, TOKEN_PROGRAM_ADDRESS } from '@solana-program/token';
import { getExtendProgramInstruction, LOADER_V3_PROGRAM_ADDRESS } from '@solana-program/loader-v3';
import * as engine from '@eros/solana-clients/engine';
import * as oracle from '@eros/solana-clients/oracle';
import * as venue from '@eros/solana-clients/venue';
import * as native from '@eros/solana-clients/native';
import { Connection } from '@solana/web3.js';
import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { existsSync, readFileSync, statSync } from 'node:fs';
import { join } from 'node:path';
import { parseArgs } from 'node:util';
import { CLUSTERS, DECISIONS, REPO, ROLES, SOLANA, deployerKeyPath, ensureKey, ensureBufferKey, setCluster, bufferKeyPath, keyBytes, rpcUrl, signer, type Cluster, type Role } from './src/env.ts';
import { done, loadRecord, value, type DeploymentRecord } from './src/record.ts';
import { sender, type Sender } from './src/chain.ts';
import { report } from './src/report.ts';
import { services, cancelOrders } from './src/services.ts';
import { listMarket } from './src/market.ts';
import { manifest } from './src/manifest.ts';
import { createMultisig, executeEarlyMustFail, governed, keypair, readMultisig, squadsFor, type GovernedAction, type Squads } from './src/squads.ts';

const { values: flags, positionals } = parseArgs({
  allowPositionals: true,
  options: {
    cluster: { type: 'string', default: 'local' }, rpc: { type: 'string' }, send: { type: 'boolean', default: false },
    'priority-micro-lamports': { type: 'string', default: '0' }, publish: { type: 'boolean', default: false },
  },
});
const command = positionals[0] ?? 'plan';
const cluster = flags.cluster as Cluster;
if (!(cluster in CLUSTERS)) throw new Error(`--cluster must be one of ${Object.keys(CLUSTERS).join(', ')}`);
const url = rpcUrl(cluster, flags.rpc);
setCluster(cluster);

const PROGRAMS = [
  { name: 'eros_engine', id: engine.EROS_ENGINE_PROGRAM_ADDRESS },
  { name: 'eros_oracle', id: oracle.EROS_ORACLE_PROGRAM_ADDRESS },
  { name: 'eros_native', id: native.EROS_NATIVE_PROGRAM_ADDRESS },
  { name: 'eros_venue', id: venue.EROS_VENUE_PROGRAM_ADDRESS },
] as const;
/** CP14 task 1 output: the verifiable builds (oracle with the testnet faucet), apart from target/deploy. */
const BUILD_DIR = join(REPO, 'tmp', 'devnet', 'build');
/** Monad testnet deploy inputs reused for devnet (oracle/deployments/params.monad-testnet.json). */
const MONAD_PARAMS = JSON.parse(readFileSync(join(REPO, 'oracle/deployments/params.monad-testnet.json'), 'utf8'));

const enc = getAddressEncoder();
const pda = async (program: Address, ...seeds: (string | Uint8Array)[]) => (await getProgramDerivedAddress({ programAddress: program, seeds }))[0];
const programData = (id: Address) => pda(LOADER_V3_PROGRAM_ADDRESS, Uint8Array.from(enc.encode(id)));
const eventAuthority = (program: Address) => pda(program, '__event_authority');
const u32le = (n: number) => { const b = new Uint8Array(4); new DataView(b.buffer).setUint32(0, n, true); return b; };
const sol = (l: bigint) => `${(Number(l) / 1e9).toFixed(4)} SOL`;

function guardCluster(genesis: string) {
  const want = CLUSTERS[cluster].genesisHash;
  if (want && genesis !== want) throw new Error(`RPC genesis ${genesis} is not ${cluster} (${want}); refusing`);
  // Mainnet-beta genesis: never authorized.
  if (genesis === '5eykt4UsFv8P8NJdTREpY1vzqKqZKvdpKuc147dw2N9d') throw new Error('MAINNET_NOT_AUTHORIZED');
}

async function main() {
  if (command === 'keys') {
    for (const role of ROLES) if (ensureKey(cluster, role)) console.log(`generated ${role}`);
    for (const role of ROLES) console.log(`${role.padEnd(20)} ${(await signer(cluster, role)).address}`);
    return;
  }
  const s = sender(url, BigInt(flags['priority-micro-lamports']!));
  const genesis = await s.rpc.getGenesisHash().send();
  guardCluster(genesis);
  const sending = flags.send || cluster === 'local';
  const r = loadRecord(cluster, genesis);
  const k = Object.fromEntries(await Promise.all(ROLES.map(async (role) => [role, await signer(cluster, role)] as const))) as Record<Role, KeyPairSigner>;
  const conn = new Connection(url, 'finalized');
  const squads = squadsFor(keypair(keyBytes(cluster, 'squads-create')).publicKey,
    (['squads-1', 'squads-2', 'squads-3'] as const).map((role) => keypair(keyBytes(cluster, role))));
  const vault = address(squads.vault.toBase58());
  const ctx: Ctx = { s, r, k, conn, squads, vault, genesis, sending };

  if (command === 'plan') return plan(ctx);
  if (command === 'report') return report(cluster, s, r, conn, squads);
  if (!sending) throw new Error(`${cluster}: add --send to send transactions (run "plan" first)`);
  if (command === 'manifest') return manifest(cluster, s, r, k.deployer, positionals.slice(1), flags.publish!);
  if (command === 'cancel-orders') {
    const [slug, role] = [positionals[1], positionals[2] as Role];
    if (!slug || !(ROLES as readonly string[]).includes(role)) throw new Error('cancel-orders <slug> <role>');
    return cancelOrders({ s, r, k, conn, squads, deployerKey: keyBytes(cluster, 'deployer'),
      step: (name, check, run) => step(r, name, check, run) }, cluster, slug, role);
  }
  if (command === 'services') {
    const slug = positionals[1];
    if (!slug) throw new Error('services <slug>');
    return services({ s, r, k, conn, squads, deployerKey: keyBytes(cluster, 'deployer'),
      // Services confirm their transactions from history (getTransaction), so they need a history RPC (--rpc).
      step: (name, check, run) => step(r, name, check, run) }, cluster, slug, url);
  }
  if (command === 'market') {
    const slug = positionals[1];
    if (!slug) throw new Error('market <slug>: one of solana/scripts/devnet/markets/*.json');
    return listMarket({ s, r, k, conn, squads, deployerKey: keyBytes(cluster, 'deployer'),
      step: (name, check, run) => step(r, name, check, run) }, slug);
  }
  if (command === 'programs' || command === 'all') await programs(ctx);
  if (command === 'core' || command === 'all') await core(ctx);
  if (command === 'native' || command === 'all') await nativeInit(ctx);
  if (command === 'verify' || command === 'all') await verify(ctx);
  if (!['programs', 'core', 'native', 'verify', 'all'].includes(command)) throw new Error(`unknown command ${command}`);
}

type Ctx = { s: Sender; r: DeploymentRecord; k: Record<Role, KeyPairSigner>; conn: Connection; squads: Squads;
  vault: Address; genesis: string; sending: boolean };

/** Prints what would be deployed and what it costs; sends nothing. */
async function plan({ s, r, k, vault, genesis }: Ctx) {
  console.log(`cluster ${cluster}  genesis ${genesis}  rpc ${new URL(url).host}`);
  console.log(`deployer ${k.deployer.address}  balance ${sol(await s.balance(k.deployer.address))}`);
  console.log(`squads vault (oracle governance) ${vault}`);
  let need = 0n;
  for (const p of PROGRAMS) {
    const so = join(BUILD_DIR, `${p.name}.so`);
    const deployed = await s.exists(p.id);
    const bytes = existsSync(so) ? BigInt(statSync(so).size) : 0n;
    const rent = await s.rpc.getMinimumBalanceForRentExemption(bytes + 45n).send();
    console.log(`${p.name.padEnd(12)} ${p.id}  ${deployed ? 'deployed' : existsSync(so) ? `${bytes} bytes, rent ${sol(rent)} (+ same again as a temporary buffer)` : 'BUILD MISSING'}`);
    if (!deployed) need += rent;
  }
  console.log(`program rent still to lock: ${sol(need)}; finished steps: ${Object.keys(r.steps).join(', ') || 'none'}`);
}

// ---------------------------------------------------------------- task 2: programs
async function programs({ s, r, k }: Ctx) {
  for (const p of PROGRAMS) {
    const so = join(BUILD_DIR, `${p.name}.so`);
    if (!existsSync(so)) throw new Error(`${so} missing: run the verifiable builds first (task 1)`);
    const elf = readFileSync(so);
    // Devnet refuses new SBPF v0-v2 deployments (SIMD-0500); anchor build and the verifiable build use v3.
    const sbpf = elf.readUInt32LE(48);
    if (sbpf !== 3) throw new Error(`${p.name}: build is SBPF v${sbpf} (e_flags); devnet needs v3 (rebuild with --arch v3)`);
    const sha256 = createHash('sha256').update(elf).digest('hex');
    const step = `program:${p.name}`;
    if (await s.exists(p.id)) {
      const live = r.steps[step]?.values.sha256;
      if (live && live !== sha256) throw new Error(`${p.name} is deployed from ${live}; build is ${sha256}. Upgrading is a separate, explicit step.`);
      console.error(`  = ${p.name} already deployed`);
      continue;
    }
    const keypairFile = join(SOLANA, 'target', 'deploy', `${p.name}-keypair.json`);
    // Peak cost: the buffer and the program data both hold the full program's rent until the buffer is closed.
    const rent = await s.rpc.getMinimumBalanceForRentExemption(BigInt(statSync(so).size) + 45n).send();
    const have = (await s.rpc.getBalance(k.deployer.address, { commitment: 'finalized' }).send()).value;
    const needed = rent * 2n + 50_000_000n;
    if (have < needed) throw new Error(`${p.name}: deployer has ${sol(have)} (finalized), the deploy needs ${sol(needed)} at its peak. Fund ${k.deployer.address} and rerun.`);
    // A buffer key kept with the other keys: an interrupted deploy resumes with it (or its rent is reclaimed with
    // `solana program close`), and the CLI never prints a recovery seed phrase into logs.
    const bufferRole = `buffer-${p.name}`;
    ensureBufferKey(bufferRole);
    const out = execFileSync('solana', ['program', 'deploy', so, '--program-id', keypairFile, '--buffer', bufferKeyPath(bufferRole),
      '--keypair', deployerKeyPath(cluster), '--upgrade-authority', deployerKeyPath(cluster), '--url', url,
      '--commitment', 'finalized', '--max-sign-attempts', '60', '--use-rpc', '--output', 'json',
      ...(flags['priority-micro-lamports'] !== '0' ? ['--with-compute-unit-price', flags['priority-micro-lamports']!] : [])],
    { encoding: 'utf8', stdio: ['ignore', 'pipe', 'inherit'] });
    const j = JSON.parse(out) as { programId: string; signature?: string };
    if (j.programId !== p.id) throw new Error(`deployed ${j.programId}, expected ${p.id}`);
    console.error(`  ✓ deployed ${p.name} ${p.id}`);
    done(r, step, j.signature ? [j.signature] : [], { programId: p.id, programData: await programData(p.id), sha256,
      bytes: statSync(so).size, upgradeAuthority: k.deployer.address });
  }
}

// ---------------------------------------------------------------- task 3: initialise
async function step(r: DeploymentRecord, name: string, check: () => Promise<boolean>, run: () => Promise<{ signatures: string[]; values: Record<string, unknown> }>) {
  if (r.steps[name] && await check()) { console.error(`  = ${name}`); return; }
  if (await check()) { console.error(`  = ${name} (found on chain, recording)`); done(r, name, [], {}); return; }
  const out = await run();
  done(r, name, out.signatures, out.values);
}

async function core(ctx: Ctx) {
  const { s, r, k, conn, squads, vault } = ctx;
  const d = k.deployer;
  const send = (ixs: readonly Instruction[], label: string, payer: TransactionSigner = d) => s.send(payer, ixs, label);

  // The multisig governing the oracle (SD-31): 2-of-3, 300 s time lock, no config authority (changes need a
  // governed config transaction). Its vault pays rent for governed account creation, so it is funded.
  await step(r, 'squads', async () => (await conn.getAccountInfo(squads.multisigPda, 'finalized')) !== null, async () => {
    const sig = await createMultisig(conn, keypair(keyBytes(cluster, 'deployer')), keypair(keyBytes(cluster, 'squads-create')),
      squads, DECISIONS.squadsThreshold, DECISIONS.squadsTimeLockSeconds);
    return { signatures: sig ? [sig] : [], values: { multisig: squads.multisigPda.toBase58(), vault,
      members: squads.members.map((m) => m.publicKey.toBase58()).join(','), threshold: DECISIONS.squadsThreshold,
      timeLockSeconds: DECISIONS.squadsTimeLockSeconds } };
  });
  await step(r, 'squads-vault-funded', async () => r.steps['squads-vault-funded'] !== undefined || (await s.balance(vault)) >= 200_000_000n, async () => {
    const t = await send([getTransferSolInstruction({ source: d, destination: vault, amount: lamports(250_000_000n) })], 'fund squads vault (rent for governed accounts)');
    return { signatures: [t.signature], values: { lamports: 250_000_000 } };
  });

  // Squads members pay proposal rent and their own approval fees (the program takes the proposal rent from the
  // creating member), so each holds a little SOL.
  await step(r, 'squads-members-funded', async () => r.steps['squads-members-funded'] !== undefined, async () => {
    const t = await send(squads.members.map((m) => getTransferSolInstruction({ source: d, destination: address(m.publicKey.toBase58()),
      amount: lamports(50_000_000n) })), 'fund squads members (0.05 SOL each)');
    return { signatures: [t.signature], values: { lamportsEach: 50_000_000 } };
  });

  // Test USDC: 6 decimals, mint authority = the oracle faucet PDA (testnet build), so anyone can mint test funds
  // through `faucet` and nobody holds a mint key.
  const faucetAuthority = await pda(oracle.EROS_ORACLE_PROGRAM_ADDRESS, 'faucet');
  await step(r, 'usdc-mint', async () => r.steps['usdc-mint'] !== undefined && await s.exists(address(value(r, 'usdc-mint', 'mint'))), async () => {
    const mint = await generateKeyPairSigner();
    const space = BigInt(getMintSize());
    const t = await send([
      getCreateAccountInstruction({ payer: d, newAccount: mint, space, programAddress: TOKEN_PROGRAM_ADDRESS,
        lamports: await s.rpc.getMinimumBalanceForRentExemption(space).send() }),
      getInitializeMint2Instruction({ mint: mint.address, decimals: DECISIONS.usdcDecimals, mintAuthority: faucetAuthority, freezeAuthority: null }),
    ], 'create test USDC mint');
    return { signatures: [t.signature], values: { mint: mint.address, decimals: DECISIONS.usdcDecimals, mintAuthority: faucetAuthority } };
  });
  const usdc = address(value(r, 'usdc-mint', 'mint'));
  const clusterTag = getBase58Encoder().encode(ctx.genesis);
  if (clusterTag.length !== 32) throw new Error('cluster tag must be 32 bytes');

  // The oracle. Governance is fixed here: the Squads vault from the start (no later hand-over).
  const oracleId = oracle.EROS_ORACLE_PROGRAM_ADDRESS;
  const oracleConfig = (await oracle.findConfigPda())[0];
  await step(r, 'oracle-init', () => s.exists(oracleConfig), async () => {
    const t = await send([await oracle.getInitializeOracleInstructionAsync({ payer: d, upgradeAuthority: d,
      programData: await programData(oracleId), usdc, args: { governance: vault, guardian: d.address, lister: d.address,
        factory: address('11111111111111111111111111111111'), creChainSelector: DECISIONS.creChainSelector, clusterTag } })], 'oracle initialize');
    return { signatures: [t.signature], values: { config: oracleConfig, governance: vault, guardian: d.address, lister: d.address,
      clusterTag: Buffer.from(clusterTag).toString('hex'), creChainSelector: DECISIONS.creChainSelector } };
  });

  // The engine. Governance and backstop allocator: the deployer (owner, devnet). Treasury: the Squads vault.
  const engineId = engine.EROS_ENGINE_PROGRAM_ADDRESS;
  const global = (await engine.findGlobalPda())[0];
  await step(r, 'engine-init', () => s.exists(global), async () => {
    const treasuryVault = (await engine.findVaultAccountPda({ owner: vault }))[0];
    const t = await send([await engine.getInitializeGlobalInstructionAsync({ payer: d, upgradeAuthority: d,
      programData: await programData(engineId), mint: usdc, treasuryVault, args: { governance: d.address, treasury: vault,
        registry: (await oracle.findRegistrySignerPda())[0], resolutionAuthority: (await oracle.findResolutionSignerPda())[0],
        backstopAllocator: d.address, pricingProfile: 1, clusterTag } })], 'engine initialize_global');
    return { signatures: [t.signature], values: { global, governance: d.address, treasury: vault, treasuryVault, backstopAllocator: d.address } };
  });

  // The Eros optimistic venue (SD-?? eros-venue): arbiter key, minimum bond 1 test USDC, half of a lost bond burned.
  const venueConfig = (await venue.findVenuePda())[0];
  await step(r, 'venue-init', () => s.exists(venueConfig), async () => {
    const t = await send([await venue.getInitializeVenueInstructionAsync({ payer: d, upgradeAuthority: d,
      programData: await programData(venue.EROS_VENUE_PROGRAM_ADDRESS), bondMint: usdc, arbiter: k.arbiter.address,
      minimumBond: DECISIONS.venueMinimumBondAtoms, burnedBondBps: 5_000 })], 'venue initialize');
    return { signatures: [t.signature], values: { venue: venueConfig, arbiter: k.arbiter.address, minimumBond: DECISIONS.venueMinimumBondAtoms, burnedBondBps: 5_000 } };
  });

  // Governed oracle set-up through the multisig, in one batch (one time-lock wait).
  const gov = createNoopSigner(vault);
  const ev = await eventAuthority(oracleId);
  const g = MONAD_PARAMS.globals as Record<string, number>;
  const committee = [k['committee-1'], k['committee-2'], k['committee-3']].map((x) => x.address)
    .sort((a, b) => Buffer.compare(Buffer.from(enc.encode(a)), Buffer.from(enc.encode(b))));
  const trustSet = await pda(oracleId, 'trust_set', u32le(1));
  const treasury = (await oracle.findTreasuryPda())[0];
  const globalsV1 = {
    minHorizonSecs: g.minHorizonSecs!, maxListingHorizon: g.maxListingHorizon!, maxVoidSecs: g.maxVoidSecs!, l2MinSecs: g.l2MinSecs!,
    l2MaxSecs: g.l2MaxSecs!, bufferMinSecs: g.bufferMinSecs!, bufferMaxSecs: g.bufferMaxSecs!, l1TimeoutMinSecs: g.l1TimeoutMinSecs!,
    l1TimeoutMaxSecs: g.l1TimeoutMaxSecs!, tMinSecs: g.tMinSecs!, bondBpsFloor: g.bondBpsFloor!, highConfFloorBps: g.highConfFloorBps!,
    maxClaimBytes: g.maxClaimBytes!, dvmRoundSecs: g.dvmRoundSecs!, dvmMaxRolls: g.dvmMaxRolls!, reviewTargetSecs: g.reviewTargetSecs!,
    voidSlackSecs: g.voidSlackSecs!, retryWindowSecs: g.retryWindowSecs!, earlyTtlSecs: g.earlyTtlSecs!,
    minRequestIntervalSecs: g.minRequestIntervalSecs!, heartbeatMaxAgeSecs: g.heartbeatMaxAgeSecs!, deltaPmaxBps: g.deltaPmaxBps!,
    nMin: g.nMin!, reviewLimitAtoms: BigInt(g.reviewLimitAtoms!), proposerRewardAtoms: BigInt(g.proposerRewardAtoms!) };
  const actions: (GovernedAction & { step: string; check: () => Promise<boolean> })[] = [
    { step: 'oracle-globals-v1', label: 'set_globals v1', check: async () => s.exists(await pda(oracleId, 'globals', u32le(1))),
      instructions: [await oracle.getSetGlobalsInstructionAsync({ governance: gov, globals: await pda(oracleId, 'globals', u32le(1)),
        eventAuthority: ev, program: oracleId, g: globalsV1 })] },
    { step: 'oracle-globals-v2', label: 'set_globals v2 (sports timing, owner 2026-12-06)', check: async () => s.exists(await pda(oracleId, 'globals', u32le(2))),
      instructions: [await oracle.getSetGlobalsInstructionAsync({ governance: gov, globals: await pda(oracleId, 'globals', u32le(2)),
        eventAuthority: ev, program: oracleId, g: { ...globalsV1, ...DECISIONS.globalsV2 } })] },
    { step: 'oracle-factory', label: 'set_factory engine', check: async () => (await readOracle()).factory === engine.EROS_ENGINE_PROGRAM_ADDRESS,
      instructions: [await oracle.getSetFactoryInstructionAsync({ governance: gov, eventAuthority: ev, program: oracleId, factory: engineId })] },
    { step: 'oracle-sim-forwarder', label: 'set_sim_forwarder (CRE devnet simulation)',
      check: async () => (await readOracle()).simForwarder === DECISIONS.creSimForwarder,
      instructions: [await oracle.getSetSimForwarderInstructionAsync({ governance: gov, eventAuthority: ev, program: oracleId,
        forwarder: address(DECISIONS.creSimForwarder), forwarderState: address(DECISIONS.creSimForwarderState) })] },
    { step: 'oracle-sim-relayer', label: 'set_sim_relayer (CRE transmitter)',
      check: async () => s.exists((await oracle.findSimRelayerPda({ relayer: k['cre-relayer'].address }))[0]),
      instructions: [await oracle.getSetSimRelayerInstructionAsync({ governance: gov, eventAuthority: ev, program: oracleId,
        relayer: k['cre-relayer'].address, allowed: true })] },
    { step: 'oracle-trust-set-1', label: 'create_trust_set v1 (simulation)', check: () => s.exists(trustSet),
      instructions: [await oracle.getCreateTrustSetInstructionAsync({ governance: gov, trustSet,
        watchdog: (await oracle.findWatchdogPda({ watchdogKey: k.watchdog.address }))[0], venueConfig, eventAuthority: ev, program: oracleId,
        t: { forwarder: address(DECISIONS.creSimForwarder), forwarderState: address(DECISIONS.creSimForwarderState), production: false,
          workflowIds: [new Uint8Array(32), new Uint8Array(32)], workflowOwner: new Uint8Array(20),
          workflowName: new TextEncoder().encode((MONAD_PARAMS.cre.workflowName as string).padEnd(10, '\0').slice(0, 10)),
          runnerAttestor: k.attestor.address, committee, threshold: DECISIONS.committeeThreshold, watchdog: k.watchdog.address,
          venue: venue.EROS_VENUE_PROGRAM_ADDRESS } })] },
    { step: 'oracle-trust-set-1-active', label: 'activate_trust_set v1', check: async () => (await readOracle()).activeTrustSetId === 1,
      instructions: [await oracle.getActivateTrustSetInstructionAsync({ governance: gov, trustSet, eventAuthority: ev, program: oracleId })] },
    { step: 'oracle-treasury', label: 'initialize_treasury', check: () => s.exists(treasury),
      instructions: [await oracle.getInitializeTreasuryInstructionAsync({ governance: gov, usdc })] },
    { step: 'oracle-limits', label: 'set_limits', check: async () => {
        if (!(await s.exists(treasury))) return false;
        const info = await s.rpc.getAccountInfo(treasury, { encoding: 'base64', commitment: 'finalized' }).send();
        const t = oracle.getTreasuryDecoder().decode(Buffer.from(info.value!.data[0], 'base64'));
        return t.maxPerMarket === BigInt(MONAD_PARAMS.treasuryLimits.maxPerMarketAtoms) && t.maxOpenDisputes === MONAD_PARAMS.treasuryLimits.maxOpenDisputes;
      },
      instructions: [await oracle.getSetLimitsInstructionAsync({ governance: gov, eventAuthority: ev, program: oracleId,
        maxPerMarket: BigInt(MONAD_PARAMS.treasuryLimits.maxPerMarketAtoms), maxOpenDisputes: MONAD_PARAMS.treasuryLimits.maxOpenDisputes })] },
  ];
  async function readOracle() {
    const info = await s.rpc.getAccountInfo(oracleConfig, { encoding: 'base64', commitment: 'finalized' }).send();
    const c = oracle.getOracleConfigDecoder().decode(Buffer.from(info.value!.data[0], 'base64'));
    return c;
  }
  const extra: Record<string, Record<string, unknown>> = {
    'oracle-globals-v2': { ...DECISIONS.globalsV2 },
    'oracle-trust-set-1': { trustSet, committee: committee.join(','), threshold: DECISIONS.committeeThreshold, attestor: k.attestor.address,
      watchdog: k.watchdog.address, forwarder: DECISIONS.creSimForwarder, forwarderState: DECISIONS.creSimForwarderState, production: false },
  };
  const pending = [];
  for (const a of actions) {
    if (!(await a.check())) { pending.push(a); continue; }
    console.error(`  = ${a.step}`);
    if (!r.steps[a.step]) done(r, a.step, [], { foundOnChain: true, ...extra[a.step] });
    else if (extra[a.step] && Object.keys(extra[a.step]!).some((key) => r.steps[a.step]!.values[key] === undefined)) {
      // Recorded by an earlier run without its details: add them (the signatures stay as recorded).
      const rec = r.steps[a.step]!;
      done(r, a.step, rec.signatures, { ...rec.values, ...extra[a.step] });
    }
  }
  // The trust set must exist before activation, and the treasury before limits: order is preserved in one batch.
  const results = await governed(conn, keypair(keyBytes(cluster, 'deployer')), squads, pending, DECISIONS.squadsTimeLockSeconds);
  for (const [i, o] of results.entries()) {
    const a = pending[i]!;
    if (!(await a.check())) throw new Error(`${a.step}: executed but not visible on chain`);
    done(r, a.step, o.signatures, { squadsTransactionIndex: o.index, ...extra[a.step] });
  }
}

// The native outcome-token program (OpenBook YES/NO books are created per market). Governance: the deployer.
async function nativeInit({ s, r, k }: Ctx) {
  const d = k.deployer;
  const config = (await native.findConfigPda())[0];
  await step(r, 'native-init', () => s.exists(config), async () => {
    const pd = await programData(native.EROS_NATIVE_PROGRAM_ADDRESS);
    const usdc = address(value(r, 'usdc-mint', 'mint'));
    // The native program needs 10 KiB more than its build to initialize (cp12-native-spot.mts).
    const extend = await s.send(d, [getExtendProgramInstruction({ programDataAccount: pd, programAccount: native.EROS_NATIVE_PROGRAM_ADDRESS,
      payer: d, systemProgram: SYSTEM_PROGRAM_ADDRESS, additionalBytes: 10_240 })], 'extend eros_native by 10 KiB');
    await s.waitFinalized(extend.slot + 1n);
    const t = await s.send(d, [await native.getInitializeNativeInstructionAsync({ payer: d, upgradeAuthority: d,
      program: native.EROS_NATIVE_PROGRAM_ADDRESS, programData: pd, oracleProgram: oracle.EROS_ORACLE_PROGRAM_ADDRESS,
      collateral: usdc, governance: d.address })], 'native initialize');
    return { signatures: [extend.signature, t.signature], values: { config, governance: d.address, extendedBytes: 10_240 } };
  });
}

// ---------------------------------------------------------------- SD-31 workflow test: treasury_governance_is_a_timelocked_multisig
async function verify({ r, conn, squads, vault }: Ctx) {
  const m = await readMultisig(conn, squads);
  const oracleCfg = r.steps['oracle-init']?.values.governance;
  const checks = {
    'oracle governance is the multisig vault': oracleCfg === vault,
    'threshold 2': m.threshold === DECISIONS.squadsThreshold,
    '3 members': m.members.length === DECISIONS.squadsMembers,
    'time lock 300 s': m.timeLock === DECISIONS.squadsTimeLockSeconds,
    'no config authority (autonomous)': m.configAuthority === '11111111111111111111111111111111',
  };
  for (const [name, ok] of Object.entries(checks)) console.log(`${ok ? 'PASS' : 'FAIL'}  ${name}`);
  if (r.steps['sd31-early-execute-rejected']) { console.log('PASS  early execution rejected (recorded)'); }
  else {
    // A governed no-op (set_limits to the same values) executed before the time lock must be rejected.
    const ev = await eventAuthority(oracle.EROS_ORACLE_PROGRAM_ADDRESS);
    const res = await executeEarlyMustFail(conn, keypair(keyBytes(cluster, 'deployer')), squads, { label: 'sd31 early', instructions: [
      await oracle.getSetLimitsInstructionAsync({ governance: createNoopSigner(vault), eventAuthority: ev, program: oracle.EROS_ORACLE_PROGRAM_ADDRESS,
        maxPerMarket: BigInt(MONAD_PARAMS.treasuryLimits.maxPerMarketAtoms), maxOpenDisputes: MONAD_PARAMS.treasuryLimits.maxOpenDisputes })] });
    console.log(`PASS  early execution rejected: ${res.error.split('\n')[0]}`);
    done(r, 'sd31-early-execute-rejected', [], { squadsTransactionIndex: res.index, error: res.error.split('\n')[0] });
  }
  if (Object.values(checks).some((ok) => !ok)) process.exitCode = 1;
}

main().catch((e) => {
  console.error(e instanceof Error ? e.message : e);
  // web3.js SendTransactionError and kit errors carry the program logs: print them (no secrets in logs).
  const logs = (e as { logs?: string[]; transactionLogs?: string[] }).logs ?? (e as { transactionLogs?: string[] }).transactionLogs;
  if (logs?.length) console.error(logs.slice(-30).join('\n'));
  if (e instanceof Error && e.cause) console.error('cause:', e.cause);
  process.exit(1);
});
