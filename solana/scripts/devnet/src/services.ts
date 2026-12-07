// CP14: the native market's services on this machine against devnet (owner, 2026-12-06: devnet writes behind
// EROS_ALLOW_DEVNET_WRITES=1). `deploy.ts services <slug>` funds the service roles (devnet SOL from the deployer, test
// USDC from the oracle faucet), and writes their private configs next to the keys (outside the repository):
//   - native keeper (pricefeed `solana-ops cp10-keeper`): crank both books, roll, activate, liquidate, breaker, perp quotes
//     and sampling, signed by keeper (fees), maker-buy (perp maker) and monitor;
//   - INDEX publisher (`solana-ops publish`): signs the finalized YES book with the listing's index signer, keeper pays;
//   - spot maker (`solana-ops spot-quotes`): maker-sell quotes both outcome books from split complete sets.
// `services.sh` runs them.
import { address, AccountRole, getAddressEncoder, type Address, type Instruction } from '@solana/kit';
import { getTransferSolInstruction } from '@solana-program/system';
import { findAssociatedTokenPda, getCreateAssociatedTokenIdempotentInstruction, TOKEN_PROGRAM_ADDRESS } from '@solana-program/token';
import * as oracle from '@eros/solana-clients/oracle';
import * as engine from '@eros/solana-clients/engine';
import { getProgramDerivedAddress } from '@solana/kit';
import { createHash } from 'node:crypto';
import { chmodSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { REPO, keysDir, type Cluster, type Role } from './env.ts';
import { value } from './record.ts';
import { marketIdOf, type MarketCtx } from './market.ts';

/** Devnet SOL each service role is topped up to, and test USDC (whole units) the makers receive once. */
const SOL_TARGET: Partial<Record<Role, bigint>> = { keeper: 3_000_000_000n, 'maker-buy': 2_000_000_000n, 'maker-sell': 2_000_000_000n,
  monitor: 500_000_000n, sampler: 500_000_000n,
  // About 0.0021 SOL per faucet call (token account rent + fee): 2 SOL covers ~900 first-time users.
  'faucet-payer': 2_000_000_000n };
const USDC_UNITS: Partial<Record<Role, bigint>> = { 'maker-buy': 50_000n, 'maker-sell': 20_000n };
const USDC_DECIMALS = 6n;
/** The perp makers' engine margin for this market: maker-buy of its 50,000 test USDC; maker-sell of its 20,000 (the
 *  rest backs its OpenBook spot quotes). */
const MAKER_MARGIN_UNITS: Partial<Record<Role, bigint>> = { 'maker-buy': 40_000n, 'maker-sell': 15_000n };
/** Spot quotes on both outcome books, centred at 50% (a neutral demo price, not a forecast; the owner can change it here).
 *  Thin demo ladder (owner, 2026-12-07): per side 10 levels of 1 claim, 2 ticks apart; the best YES ask is the centre and
 *  the best NO ask 1 − centre, so Buy YES + Buy NO = $1, and the best bids sit 2 ticks lower. A 5-claim buy walks the
 *  ladder 1 cent and the centre follows it (2 ticks per claim of net demand). */
const SPOT = { fairTick: '500', bidTicks: '2', levelLots: '1000', levels: '10', levelTicks: '2' };
/** The same per-role budget as the CP13 stack. */
export const BUDGET = { computeUnitMarginBps: '1000', maxPriorityFeeMicroLamports: '0', maxFeeLamports: '100000',
  totalFeeLamports: '1000000000', maxTransactions: '100000', minBalanceLamports: '1' };

async function faucetIx(usdc: Address, destination: Address, amount: bigint): Promise<Instruction> {
  const data = new Uint8Array(16);
  data.set(createHash('sha256').update('global:faucet').digest().subarray(0, 8), 0);
  new DataView(data.buffer).setBigUint64(8, amount, true);
  const id = oracle.EROS_ORACLE_PROGRAM_ADDRESS;
  return { programAddress: id, data, accounts: [
    { address: (await oracle.findConfigPda())[0], role: AccountRole.READONLY },
    { address: usdc, role: AccountRole.WRITABLE },
    { address: destination, role: AccountRole.WRITABLE },
    { address: (await getProgramDerivedAddress({ programAddress: id, seeds: ['faucet'] }))[0], role: AccountRole.READONLY },
    { address: TOKEN_PROGRAM_ADDRESS, role: AccountRole.READONLY },
  ] };
}

export async function services(c: MarketCtx, cluster: Cluster, slug: string, rpcUrl: string) {
  const { s, r, k } = c, d = k.deployer;
  if (r.steps[`market:${slug}:active`] === undefined) throw new Error(`market ${slug} is not active yet: run "market ${slug}" first`);
  const usdc = address(value(r, 'usdc-mint', 'mint'));
  for (const [role, target] of Object.entries(SOL_TARGET) as [Role, bigint][]) {
    const have = await s.balance(k[role].address);
    if (have < target / 2n) {
      const x = await s.send(d, [getTransferSolInstruction({ source: d, destination: k[role].address, amount: target - have })], `fund ${role}`);
      console.log(`  ✓ ${role}: ${Number(target - have) / 1e9} SOL  ${x.signature}`);
    } else console.log(`  = ${role}: ${Number(have) / 1e9} SOL`);
  }
  await c.step(`services:${slug}:usdc`, async () => r.steps[`services:${slug}:usdc`] !== undefined, async () => {
    const signatures: string[] = [];
    for (const [role, units] of Object.entries(USDC_UNITS) as [Role, bigint][]) {
      const [ata] = await findAssociatedTokenPda({ owner: k[role].address, mint: usdc, tokenProgram: TOKEN_PROGRAM_ADDRESS });
      signatures.push((await s.send(d, [getCreateAssociatedTokenIdempotentInstruction({ payer: d, ata, owner: k[role].address, mint: usdc }),
        await faucetIx(usdc, ata, units * 10n ** USDC_DECIMALS)], `faucet ${role}`)).signature);
    }
    return { signatures, values: Object.fromEntries(Object.entries(USDC_UNITS).map(([role, n]) => [role, String(n)])) };
  });

  // The perp maker's engine margin (as the CP13 stack): deposit, then allocate to this market, which creates its trader
  // row. Accounts come from the verified manifest (run `manifest <slug>` first).
  const dev0 = join(REPO, 'tmp', 'devnet', cluster);
  const man = JSON.parse(readFileSync(join(dev0, 'public-manifest.solana.json'), 'utf8')) as { markets: { marketId: string; engine: string; book: string; traders: string; observations: string; reserve: string }[] };
  const row = man.markets.find((x) => x.marketId === Buffer.from(marketIdOf(slug)).toString('hex'));
  if (!row) throw new Error(`market ${slug} is not in the manifest: run "manifest ${slug}" first`);
  // Deposit, then allocate (two resumable steps). Allocation needs a live, fresh INDEX (the engine refuses with BadState
  // before the first publication), so on a fresh market start services.sh first, then rerun this command.
  const program = engine.EROS_ENGINE_PROGRAM_ADDRESS;
  const eventAuthority = (await getProgramDerivedAddress({ programAddress: program, seeds: ['__event_authority'] }))[0];
  const [global] = await engine.findGlobalPda();
  const enc = getAddressEncoder();
  for (const [role, units] of Object.entries(MAKER_MARGIN_UNITS) as [Role, bigint][]) {
    const owner = k[role], atoms = units * 10n ** USDC_DECIMALS;
    const [vaultAccount] = await engine.findVaultAccountPda({ owner: owner.address });
    const [ownerToken] = await findAssociatedTokenPda({ owner: owner.address, mint: usdc, tokenProgram: TOKEN_PROGRAM_ADDRESS });
    const [traderIndex] = await getProgramDerivedAddress({ programAddress: program,
      seeds: ['trader', Uint8Array.from(enc.encode(address(row.engine))), Uint8Array.from(enc.encode(owner.address))] });
    // Devnet's first run recorded maker-buy's deposit and allocation as one step (maker-margin, 2026-12-06).
    const legacy = role === 'maker-buy' && r.steps[`services:${slug}:maker-margin`] !== undefined;
    const tag = role === 'maker-buy' ? 'maker' : role;
    await c.step(`services:${slug}:${tag}-deposit`, async () => legacy || await s.exists(vaultAccount), async () => {
      const dep = await s.send(owner, [engine.getDepositInstruction({ global, collateralVault: (await engine.findCollateralVaultPda())[0],
        vaultToken: (await engine.findVaultTokenPda())[0], mint: usdc, ownerToken, vaultAccount, owner, eventAuthority, program, atoms })], `${role} deposit`);
      return { signatures: [dep.signature], values: { atoms: String(atoms) } };
    });
    try {
      await c.step(`services:${slug}:${tag}-allocate`, async () => legacy || await s.exists(traderIndex), async () => {
        const alloc = await s.send(owner, [engine.getAllocateInstruction({ market: address(row.engine), traders: address(row.traders),
          observations: address(row.observations), reserve: address(row.reserve), program, eventAuthority, owner,
          traderIndex, global, vaultAccount, atoms })], `${role} allocate`);
        return { signatures: [alloc.signature], values: { atoms: String(atoms), traderIndex } };
      });
    } catch (e) {
      if (!/Custom":"?6018/.test(String(e))) throw e;
      console.error(`  … ${role} allocate waits for a live INDEX (BadState): start services.sh ${slug}, then rerun "services ${slug}"`);
    }
  }

  // Private configs: next to the keys, mode 600; they name key files, never key bytes.
  const keys = keysDir(cluster), dir = join(keys, 'services', slug), dev = join(REPO, 'tmp', 'devnet', cluster);
  mkdirSync(dir, { recursive: true, mode: 0o700 }); chmodSync(dir, 0o700);
  const key = (role: Role) => join(keys, `${role}.json`);
  const marketId = Buffer.from(marketIdOf(slug)).toString('hex');
  const write = (name: string, v: unknown) => { const f = join(dir, name); writeFileSync(f, JSON.stringify(v, null, 2) + '\n', { mode: 0o600 }); chmodSync(f, 0o600); return f; };
  write('native-keeper.json', { deploymentManifestPath: join(dev, 'public-manifest.solana.json'), trustPath: join(dev, 'trust.json'),
    nativeManifestPath: join(dev, 'native-dex.json'), marketId, rpcUrl, stateDir: join(dir, 'state-keeper'), intervalMs: 30_000,
    roles: { keeper: { keypairPath: key('keeper'), budget: BUDGET }, maker: { keypairPath: key('maker-buy'), budget: BUDGET },
      monitor: { keypairPath: key('monitor'), budget: BUDGET } } });
  // market-ops (oracle/services/market-ops solana-main): keeper, both perp makers and the sampler, every 2 s (as CP13).
  write('market-ops.json', { version: 1, manifestPath: join(dev, 'public-manifest.solana.json'), trustPath: join(dev, 'trust.json'),
    rpcUrl, stateDir: join(dir, 'state-market-ops'), markets: 'all', intervalMs: 2_000,
    roles: { keeper: { keypairPath: key('keeper'), budget: BUDGET }, makerBuy: { keypairPath: key('maker-buy'), budget: BUDGET },
      makerSell: { keypairPath: key('maker-sell'), budget: BUDGET }, sampler: { keypairPath: key('sampler'), budget: BUDGET } } });
  // services.sh reads this file for everything the shell commands need (paths and engine address; no secrets).
  write('services.env.json', { rpcUrl, marketId, nativeManifest: join(dev, 'native-dex.json'),
    keeper: key('keeper'), publisher: key('index-publisher'), spotMaker: key('maker-sell'), monitor: key('monitor'),
    stateDir: join(dir, 'state'), budget: BUDGET, spot: SPOT });
  console.log(`  ✓ service configs in ${dir}`);
}

/** One-time cleanup when a maker changes service (CP10 native keeper → market-ops): cancel every resting engine order of
 *  `role` on this market, so the new service tracks all of its own orders. */
export async function cancelOrders(c: MarketCtx, cluster: Cluster, slug: string, role: Role) {
  const man = JSON.parse(readFileSync(join(REPO, 'tmp', 'devnet', cluster, 'public-manifest.solana.json'), 'utf8')) as { markets: { marketId: string; engine: string; book: string; traders: string; observations: string; reserve: string }[] };
  const row = man.markets.find((x) => x.marketId === Buffer.from(marketIdOf(slug)).toString('hex'));
  if (!row) throw new Error(`market ${slug} is not in the manifest`);
  const owner = c.k[role], program = engine.EROS_ENGINE_PROGRAM_ADDRESS, enc = getAddressEncoder();
  const [traderIndex] = await getProgramDerivedAddress({ programAddress: program,
    seeds: ['trader', Uint8Array.from(enc.encode(address(row.engine))), Uint8Array.from(enc.encode(owner.address))] });
  const eventAuthority = (await getProgramDerivedAddress({ programAddress: program, seeds: ['__event_authority'] }))[0];
  const t = await c.s.send(owner, [engine.getCancelAllInstruction({ market: address(row.engine), traders: address(row.traders),
    observations: address(row.observations), reserve: address(row.reserve), program, eventAuthority, owner,
    book: address(row.book), traderIndex })], `${role} cancel_all`);
  console.log(`  ✓ ${role}: all resting orders cancelled  ${t.signature}`);
}
