import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { execFile } from 'node:child_process';
import { mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';
import { promisify } from 'node:util';
import {
  parseSolanaManifest,
  verifySolanaManifest,
  type GenerateManifestInput,
  type ManifestTrust,
  type SolanaManifest,
} from '../dist/manifest/index.js';

// Helper module (not a test file): the CP09 validator runner calls this once
// after a real deployment and market creation; no RPC is mocked here.
export async function runManifestRoundTrip(input: GenerateManifestInput, paths: {
  rpcUrl: string; artifactsDir: string; outputPath: string;
}): Promise<SolanaManifest> {
  const temp = await mkdtemp(join(tmpdir(), 'eros-cp09-manifest-'));
  let manifest: SolanaManifest;
  try {
    const trustPath = join(temp, 'trusted.json'), selectionPath = join(temp, 'selection.json');
    await writeFile(trustPath, JSON.stringify(input.trusted));
    await writeFile(selectionPath, JSON.stringify({ marketIds: input.marketIds.map(id => Buffer.from(id).toString('hex')), altAddresses: input.altAddresses }));
    const script = fileURLToPath(new URL('../../scripts/manifest.ts', import.meta.url));
    await promisify(execFile)(process.execPath, [script, 'generate', '--rpc', paths.rpcUrl, '--trust', trustPath,
      '--selection', selectionPath, '--artifacts', paths.artifactsDir, '--out', paths.outputPath]);
    manifest = parseSolanaManifest(JSON.parse(await readFile(paths.outputPath, 'utf8')));
    const verified = await promisify(execFile)(process.execPath, [script, 'verify', '--rpc', paths.rpcUrl,
      '--trust', trustPath, '--manifest', paths.outputPath]);
    assert.equal(verified.stdout.trim(), 'manifest verified');
  } finally { await rm(temp, { recursive: true, force: true }); }
  await test('manifest_round_trip_verifies_real_deployment_and_rejects_tampering', async t => {
    assert.equal(manifest.chain, 'solana');
    assert.equal(manifest.cluster, 'localnet');
    assert.equal(manifest.genesisHash, input.trusted.genesisHash);
    assert.equal(manifest.markets.length, input.marketIds.length);
    assert.ok(manifest.pdas.nativeConfig);
    assert.ok(manifest.markets[0]!.outcomes);
    assert.equal(manifest.markets[0]!.outcomes!.yes.decimals, 6);
    assert.equal(manifest.markets[0]!.outcomes!.no.decimals, 6);
    assert.ok(manifest.addressLookupTables.length, 'the workflow must create a real lookup table');
    assert.deepEqual(manifest.addressLookupTables.map(table => table.address), input.trusted.altAddresses);

    // Trust-pin rows keep the candidate equal to the wrong pin, so only the
    // comparison with the deployed ProgramData can reject them. The short pin
    // ends just before the artifact's last non-zero byte and hashes exactly the
    // bytes before it, so only the "tail must be zero" rule rejects it.
    const elf = await readFile(join(paths.artifactsDir, 'eros_engine.so'));
    let short = elf.length - 1;
    while (elf[short] === 0) short--;
    const shortSha = createHash('sha256').update(elf.subarray(0, short)).digest('hex');
    type Case = [string, (value: SolanaManifest, trusted: ManifestTrust) => void, string];
    const cases: Case[] = [
      ['program id', m => { m.programs.engine.address = m.programs.oracle.address; }, 'MANIFEST_PROGRAM_ID_MISMATCH:engine'],
      ['candidate build hash', m => { m.programs.engine.buildSha256 = '00'.repeat(32); }, 'MANIFEST_PROGRAM_HASH_MISMATCH:engine'],
      ['pinned length leaves non-zero ELF tail', (m, t) => {
        m.programs.engine.buildBytes = t.programs.engine.buildBytes = short;
        m.programs.engine.buildSha256 = t.programs.engine.buildSha256 = shortSha;
      }, 'MANIFEST_PROGRAM_HASH_MISMATCH:engine'],
      ['pinned upgrade authority differs from chain', (m, t) => { m.programs.engine.upgradeAuthority = t.programs.engine.upgradeAuthority = t.programs.oracle.address; },
        'MANIFEST_UPGRADE_AUTHORITY_MISMATCH:engine'],
      ['PDA', m => { m.pdas.global = m.pdas.registry; }, 'MANIFEST_PDA_MISMATCH:global'],
      ['mint decimals', m => { m.mints.collateral.decimals = 9; }, 'MANIFEST_MINT_DECIMALS_MISMATCH:collateral'],
      ['genesis', m => { m.genesisHash = m.programs.engine.address; }, 'MANIFEST_GENESIS_MISMATCH'],
      ['cluster label', m => { m.cluster = 'devnet'; }, 'MANIFEST_CLUSTER_MISMATCH'],
      ['upgrade authority', m => { m.programs.engine.upgradeAuthority = m.programs.oracle.address; }, 'MANIFEST_UPGRADE_AUTHORITY_MISMATCH:engine'],
      ['verification block', m => { m.verifiedAt.blockhash = m.programs.engine.address; }, 'MANIFEST_VERIFICATION_BLOCK_MISMATCH'],
      ['deployment slot', m => { m.deploySlot = (BigInt(m.deploySlot) + 1n).toString(); }, 'MANIFEST_DEPLOY_SLOT_MISMATCH'],
      ['verification before deployment', m => { m.deploySlot = (BigInt(m.verifiedAt.slot) + 1n).toString(); }, 'MANIFEST_VERIFICATION_SLOT_PRECEDES_DEPLOYMENT'],
      ['market binding', m => { m.markets[0]!.marketCore = m.pdas.registry; }, 'MANIFEST_PDA_MISMATCH:marketCore'],
      ['configuration', m => { m.configuration.clusterTag = '00'.repeat(32); }, 'MANIFEST_CONFIGURATION_MISMATCH:clusterTag'],
      ['security authority', m => { m.configuration.guardian = m.programs.engine.address; }, 'MANIFEST_CONFIGURATION_MISMATCH:guardian'],
      ['verification after current slot', m => { m.verifiedAt.slot = (BigInt(m.verifiedAt.slot) + 1_000_000n).toString(); }, 'MANIFEST_VERIFICATION_BLOCK_MISMATCH'],
      ['ALT identity', m => { m.addressLookupTables[0]!.address = m.programs.engine.address; }, 'MANIFEST_ALT_IDENTITY_MISMATCH'],
      ['ALT omission', m => { m.addressLookupTables = []; }, 'MANIFEST_ALT_IDENTITY_MISMATCH'],
    ];
    for (const [name, mutate, message] of cases) {
      await t.test(name, async () => {
        const changed = structuredClone(manifest), trusted = structuredClone(input.trusted);
        mutate(changed, trusted);
        await assert.rejects(verifySolanaManifest(changed, { rpc: input.rpc, trusted }), { message });
      });
    }
    // SD-04: pin and candidate agree on a wrong ELF hash, so only the deployed ProgramData can reject it.
    await t.test('manifest_verifier_rejects_program_hash_mismatch', async () => {
      const changed = structuredClone(manifest), trusted = structuredClone(input.trusted);
      changed.programs.engine.buildSha256 = trusted.programs.engine.buildSha256 = '00'.repeat(32);
      await assert.rejects(verifySolanaManifest(changed, { rpc: input.rpc, trusted }), { message: 'MANIFEST_PROGRAM_HASH_MISMATCH:engine' });
    });
    // SD-42: routine governance (trust-set rotation, globals publish, lister
    // change, ALT extension, collateral mint authority) must not invalidate a
    // published manifest; these fields are an uncompared snapshot.
    await t.test('manifest_operational_snapshot_is_not_compared', async () => {
      const changed = structuredClone(manifest), market = changed.markets[0]!, table = changed.addressLookupTables[0]!;
      changed.configuration.activeTrustSetId += 1;
      changed.configuration.globalsVersion += 1;
      changed.configuration.lister = changed.programs.engine.address;
      market.trustSetId += 1;
      market.globalsVersion += 1;
      table.addresses = [];
      table.authority = null;
      table.lastExtendedSlot = '0';
      changed.mints.collateral.mintAuthority = null;
      changed.mints.collateral.freezeAuthority = changed.programs.engine.address;
      await verifySolanaManifest(changed, input);
    });
  });
  return manifest;
}
