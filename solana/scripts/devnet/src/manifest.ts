// CP14 task 6: the public manifest from chain state. One address lookup table of every listed market's trading
// accounts (deployer authority), the trust inputs (program ids, the deployed builds' sha256 and size, the upgrade
// authority, from the run record), then the CP09 manifest CLI generates the manifest from chain and verifies it
// (program bytes against the pinned builds, every PDA and market account). Also writes `native-dex.json`, the native
// trade route's market list. Output: tmp/devnet/<cluster>/ (ignored); `--publish` copies the verified manifest to
// frontend/src/config/public-manifest.solana.json (devnet only).
import { address, getProgramDerivedAddress, type Address, type KeyPairSigner } from '@solana/kit';
import { getAddressLookupTableDecoder, getCreateLookupTableInstructionAsync, getExtendLookupTableInstruction } from '@solana-program/address-lookup-table';
import * as engine from '@eros/solana-clients/engine';
import { execFileSync } from 'node:child_process';
import { copyFileSync, mkdirSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { REPO, type Cluster } from './env.ts';
import { done, value, type DeploymentRecord } from './record.ts';
import type { Sender } from './chain.ts';
import { loadMarket, marketIdOf } from './market.ts';

const PROGRAMS = { engine: 'eros_engine', oracle: 'eros_oracle', venue: 'eros_venue', native: 'eros_native' } as const;

export async function manifest(cluster: Cluster, s: Sender, r: DeploymentRecord, deployer: KeyPairSigner, slugs: string[], publish: boolean) {
  if (!slugs.length) throw new Error('manifest <slug> [<slug>...]: the listed markets to include');
  const out = join(REPO, 'tmp', 'devnet', cluster);
  mkdirSync(out, { recursive: true, mode: 0o700 });
  const engineId = engine.EROS_ENGINE_PROGRAM_ADDRESS;
  const [ev] = await getProgramDerivedAddress({ programAddress: engineId, seeds: ['__event_authority'] });
  const rows = slugs.map((slug) => {
    loadMarket(slug);
    const t = `market:${slug}`;
    return { slug, id: marketIdOf(slug), market: address(value(r, `${t}:listed`, 'engineMarket')),
      book: address(value(r, `${t}:accounts`, 'book')), traders: address(value(r, `${t}:accounts`, 'traders')),
      observations: address(value(r, `${t}:accounts`, 'observations')), reserve: address(value(r, `${t}:accounts`, 'reserve')),
      vault: address(value(r, `${t}:vault`, 'vault')), registration: address(value(r, `${t}:books`, 'registration')) };
  });
  const altAddresses = [...new Set([engineId, ev, ...rows.flatMap((m) => [m.market, m.traders, m.observations, m.reserve, m.book])])] as Address[];
  const altStep = `alt:${slugs.join(',')}`;
  if (!r.steps[altStep]) {
    let alt: Address | undefined;
    const sigs: string[] = [];
    for (let attempt = 0; !alt; attempt++) {
      // The recent slot must be in the finalized bank's SlotHashes: step back from the finalized slot on a skip.
      const slot = await s.rpc.getSlot({ commitment: 'finalized' }).send();
      const create = await getCreateLookupTableInstructionAsync({ authority: deployer.address, payer: deployer, recentSlot: slot - 1n - BigInt(attempt) });
      try { sigs.push((await s.send(deployer, [create], 'create lookup table')).signature); alt = create.accounts[0].address; }
      catch (e) { if (attempt >= 5) throw e; }
    }
    for (let k = 0; k < altAddresses.length; k += 20)
      sigs.push((await s.send(deployer, [getExtendLookupTableInstruction({ address: alt, authority: deployer, payer: deployer,
        addresses: altAddresses.slice(k, k + 20) })], 'extend lookup table')).signature);
    done(r, altStep, sigs, { alt, addresses: altAddresses.length });
  }
  const alt = address(value(r, altStep, 'alt'));
  // A transaction may only use a table from the slot after its last extension.
  const info = await s.rpc.getAccountInfo(alt, { encoding: 'base64', commitment: 'finalized' }).send();
  const table = getAddressLookupTableDecoder().decode(Buffer.from(info.value!.data[0], 'base64'));
  await s.waitFinalized(table.lastExtendedSlot + 1n);

  const genesisHash = await s.rpc.getGenesisHash().send();
  const programs = Object.fromEntries(Object.entries(PROGRAMS).map(([k, name]) => [k, {
    address: value(r, `program:${name}`, 'programId'), buildSha256: value(r, `program:${name}`, 'sha256'),
    buildBytes: Number(value(r, `program:${name}`, 'bytes')), upgradeAuthority: value(r, `program:${name}`, 'upgradeAuthority') }]));
  const trustPath = join(out, 'trust.json'), selectionPath = join(out, 'selection.json'), manifestPath = join(out, 'public-manifest.solana.json');
  writeFileSync(trustPath, JSON.stringify({ cluster: cluster === 'devnet' ? 'devnet' : 'localnet', genesisHash, programs, altAddresses: [alt] }, null, 2) + '\n');
  writeFileSync(selectionPath, JSON.stringify({ marketIds: rows.map((m) => Buffer.from(m.id).toString('hex')), altAddresses: [alt] }) + '\n');
  const cli = join(REPO, 'solana/scripts/manifest.ts');
  // The deployed builds (CP14 task 1), not target/deploy: the verifier compares them with the ProgramData bytes.
  const artifacts = join(REPO, 'tmp', 'devnet', 'build');
  // The RPC URL may carry an API key: errors name the command without it. The public devnet RPC answers bursts with
  // HTTP 429, so a rate-limited run is retried (up to 5 times, 30 s apart); any other failure stops.
  const run = (args: string[], inherit: boolean): string => {
    for (let attempt = 1; ; attempt++) {
      try {
        return execFileSync(process.execPath, [cli, ...args], { stdio: inherit ? ['ignore', 'inherit', 'pipe'] : 'pipe' })?.toString().trim() ?? '';
      } catch (e) {
        const err = String((e as { stderr?: Buffer }).stderr ?? '');
        if (/Too Many Requests|429/.test(err) && attempt < 5) { console.error(`  … RPC rate limit (${args[0]}); retry ${attempt}/4 in 30 s`); execFileSync('sleep', ['30']); continue; }
        throw new Error(`manifest ${args[0]} failed (RPC URL withheld):\n${err.split(s.url).join('<rpc>').slice(-2000)}`);
      }
    }
  };
  run(['generate', '--rpc', s.url, '--trust', trustPath, '--selection', selectionPath, '--artifacts', artifacts, '--out', manifestPath], true);
  const verified = run(['verify', '--rpc', s.url, '--trust', trustPath, '--manifest', manifestPath], false);
  if (verified !== 'manifest verified') throw new Error(`manifest verifier: ${verified}`);
  console.error(`  ✓ ${verified}: ${manifestPath}`);
  writeFileSync(join(out, 'native-dex.json'), JSON.stringify({ genesisHash, markets: rows.map((m) => ({ marketId: Buffer.from(m.id).toString('hex'),
    engine: m.market, vault: m.vault, registration: m.registration })) }, null, 2) + '\n');
  if (publish) {
    if (cluster !== 'devnet') throw new Error('--publish is for the devnet manifest only');
    copyFileSync(manifestPath, join(REPO, 'frontend/src/config/public-manifest.solana.json'));
    console.error('  ✓ copied to frontend/src/config/public-manifest.solana.json');
  }
}
