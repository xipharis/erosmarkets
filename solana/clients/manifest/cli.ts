import { createHash } from 'node:crypto';
import { readFile, writeFile } from 'node:fs/promises';
import { resolve } from 'node:path';
import { address, createSolanaRpc } from '@solana/kit';
import { z } from 'zod';
import { generateSolanaManifest, verifySolanaManifest, type ManifestTrust, type ProgramName } from './index.js';
import { parseSolanaManifest, solanaManifestSchema } from './schema.js';

const programPin = solanaManifestSchema.shape.programs.shape.engine.pick({
  address: true, buildSha256: true, buildBytes: true, upgradeAuthority: true,
});
const trustSchema = z.strictObject({
  cluster: solanaManifestSchema.shape.cluster,
  genesisHash: solanaManifestSchema.shape.genesisHash,
  programs: z.strictObject({ engine: programPin, oracle: programPin, venue: programPin, native: programPin }),
  altAddresses: z.array(solanaManifestSchema.shape.programs.shape.engine.shape.address),
});
const selectionSchema = z.strictObject({
  marketIds: z.array(solanaManifestSchema.shape.markets.element.shape.marketId).min(1),
  altAddresses: z.array(solanaManifestSchema.shape.programs.shape.engine.shape.address),
});

/** Node-only CLI; the browser-safe /manifest entrypoint never imports this module. */
export async function runManifestCli(args: readonly string[], solanaRoot: string): Promise<void> {
  const [command, ...rest] = args;
  if (command === 'schema') {
    if (rest.length > 1 || (rest.length === 1 && rest[0] !== '--check')) throw new Error('usage: manifest schema [--check]');
    const value = z.toJSONSchema(solanaManifestSchema);
    const text = JSON.stringify({ ...value, $id: 'urn:eros:solana:manifest:2', title: 'Eros Solana deployment manifest v2' }, null, 2) + '\n';
    const path = resolve(solanaRoot, 'manifest.schema.json');
    if (rest[0] === '--check') {
      if (await readFile(path, 'utf8').catch(() => '') !== text) throw new Error('MANIFEST_SCHEMA_DRIFT');
    } else await writeFile(path, text);
    console.log(rest[0] === '--check' ? 'manifest schema current' : path);
    return;
  }
  if (command !== 'generate' && command !== 'verify') throw new Error('usage: manifest generate|verify|schema');
  const flags = new Map<string, string>();
  const allowed = command === 'generate' ? ['--rpc', '--trust', '--selection', '--artifacts', '--out'] : ['--rpc', '--trust', '--manifest'];
  for (let i = 0; i < rest.length; i += 2) {
    const flag = rest[i]!, value = rest[i + 1];
    if (!allowed.includes(flag) || flags.has(flag) || !value || value.startsWith('--')) throw new Error('MANIFEST_CLI_ARGUMENTS_INVALID');
    flags.set(flag, value);
  }
  for (const flag of allowed) if (!flags.has(flag)) throw new Error(`MANIFEST_CLI_ARGUMENT_REQUIRED:${flag}`);
  const rawTrust = trustSchema.parse(JSON.parse(await readFile(flags.get('--trust')!, 'utf8')));
  const trusted: ManifestTrust = { ...rawTrust, altAddresses: rawTrust.altAddresses.map(key => address(key)), programs: Object.fromEntries(Object.entries(rawTrust.programs).map(([name, pin]) =>
    [name, { ...pin, address: address(pin.address), upgradeAuthority: pin.upgradeAuthority === null ? null : address(pin.upgradeAuthority) }])) as ManifestTrust['programs'] };
  const rpc = createSolanaRpc(flags.get('--rpc')!);
  if (command === 'verify') {
    const manifest = parseSolanaManifest(JSON.parse(await readFile(flags.get('--manifest')!, 'utf8')));
    await verifySolanaManifest(manifest, { rpc, trusted });
    console.log('manifest verified');
    return;
  }
  // Never call an arbitrary on-chain hash a verified build hash: compare the
  // independent trust receipt with the actual local artifacts before discovery.
  for (const name of Object.keys(trusted.programs) as ProgramName[]) {
    const artifact = await readFile(resolve(flags.get('--artifacts')!, `eros_${name}.so`));
    const pin = trusted.programs[name];
    if (artifact.length !== pin.buildBytes || createHash('sha256').update(artifact).digest('hex') !== pin.buildSha256) {
      throw new Error(`MANIFEST_BUILD_ARTIFACT_MISMATCH:${name}`);
    }
  }
  const selection = selectionSchema.parse(JSON.parse(await readFile(flags.get('--selection')!, 'utf8')));
  const manifest = await generateSolanaManifest({ rpc, trusted, cluster: trusted.cluster,
    marketIds: selection.marketIds.map(id => new Uint8Array(Buffer.from(id, 'hex'))),
    altAddresses: selection.altAddresses.map(key => address(key)) });
  const out = resolve(flags.get('--out')!);
  await writeFile(out, JSON.stringify(manifest, null, 2) + '\n');
  console.log(out);
}
