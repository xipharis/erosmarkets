import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { execFile } from 'node:child_process';
import { mkdir, readFile, writeFile } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import { promisify } from 'node:util';
import { test } from 'node:test';
import { address, createKeyPairSignerFromBytes, createSolanaRpc, getU256Encoder, getAddressEncoder, type Address } from '@solana/kit';
import { createSolanaChain } from '@eros/chain/solana';
import * as engine from '@eros/solana-clients/engine';
import * as oracle from '@eros/solana-clients/oracle';
import * as venue from '@eros/solana-clients/venue';
import * as native from '@eros/solana-clients/native';
import type { ManifestTrust } from '@eros/solana-clients/manifest';
import { LOADER_V3_PROGRAM_ADDRESS, getExtendProgramInstruction } from '@solana-program/loader-v3';
import { runManifestRoundTrip } from '../../clients/test/manifest-roundtrip.ts';
import { acceptSdkPanelSignature, executeSolanaTradeJourney, pda, type SolanaFixture } from './solana-journey.js';

const root = fileURLToPath(new URL('../../../', import.meta.url));
let input = '';
for await (const chunk of process.stdin) input += chunk.toString();
const fixture: SolanaFixture = JSON.parse(input);
const rpc = createSolanaRpc(fixture.rpcUrl);
const payer = await createKeyPairSignerFromBytes(Uint8Array.from(fixture.payer));
const upgrade = await createKeyPairSignerFromBytes(Uint8Array.from(fixture.upgrade));
const governance = await createKeyPairSignerFromBytes(Uint8Array.from(fixture.governance));
const chain = createSolanaChain({ rpcUrl: fixture.rpcUrl, signer: payer, commitment: 'finalized' });
const program = native.EROS_NATIVE_PROGRAM_ADDRESS;
const id = Uint8Array.from(fixture.market.id);
const config = (await native.findConfigPda())[0];
async function initializeNativeVault() {
  const programData = await pda(LOADER_V3_PROGRAM_ADDRESS, Uint8Array.from(getAddressEncoder().encode(program)));
  // Real loader allocation padding must not be mistaken for ELF bytes or
  // trimmed from the artifact hash. Exercise it on this owned local deployment.
  const extend = getExtendProgramInstruction({ programDataAccount: programData, programAccount: program,
    payer, systemProgram: address('11111111111111111111111111111111'), additionalBytes: 10_240 });
  const extended = await chain.confirm(await chain.send(await chain.buildTx({ instructions: [extend] })));
  // Loader changes become executable in the following slot (DelayVisibility).
  for (let i = 0; await rpc.getSlot({ commitment: 'finalized' }).send() <= extended.block; i++) {
    assert.ok(i < 100, 'extended program becomes visible at finalized commitment');
    await new Promise<void>(done => setTimeout(done, 200));
  }
  const init = await native.getInitializeNativeInstructionAsync({ payer, upgradeAuthority: upgrade, program, programData,
    oracleProgram: oracle.EROS_ORACLE_PROGRAM_ADDRESS, collateral: address(fixture.mint), governance: governance.address });
  await chain.confirm(await chain.send(await chain.buildTx({ instructions: [init], computeUnitLimit: 1_260_000 })));
  const registryCore = await pda(oracle.EROS_ORACLE_PROGRAM_ADDRESS, 'market_core', id);
  const core = (await chain.reads({ address: registryCore, decoder: oracle.getMarketCoreDecoder(), expectedOwner: oracle.EROS_ORACLE_PROGRAM_ADDRESS })).data;
  const create = await native.getCreateOutcomeVaultInstructionAsync({ payer, governance, collateral: address(fixture.mint),
    marketId: id, rulesHash: core.rulesHash, scheduledT: core.tau, issuanceCap: getU256Encoder().encode(1_000_000_000_000n) });
  await chain.confirm(await chain.send(await chain.buildTx({ instructions: [create], computeUnitLimit: 1_260_000 })));
  const vault = (await native.findVaultPda({ marketId: id }))[0];
  const bind = native.getBindMarketInstruction({ config, vault, registryCore, market: address(fixture.market.market),
    eventAuthority: await pda(program, '__event_authority'), program });
  await chain.confirm(await chain.send(await chain.buildTx({ instructions: [bind], computeUnitLimit: 1_260_000 })));
}

const trade = await executeSolanaTradeJourney(fixture);
await initializeNativeVault();
let alt: Address | undefined;
await test('sdk_signatures_are_accepted_in_real_program_transaction', async () => {
  alt = await acceptSdkPanelSignature(fixture);
});
assert.ok(alt, 'the SDK signature workflow produced a real lookup table');
const addresses = { engine: engine.EROS_ENGINE_PROGRAM_ADDRESS, oracle: oracle.EROS_ORACLE_PROGRAM_ADDRESS,
  venue: venue.EROS_VENUE_PROGRAM_ADDRESS, native: native.EROS_NATIVE_PROGRAM_ADDRESS };
const programs = {} as ManifestTrust['programs'];
for (const name of Object.keys(addresses) as (keyof typeof addresses)[]) {
  const artifact = await readFile(`${root}solana/target/deploy/eros_${name}.so`);
  programs[name] = { address: addresses[name], buildSha256: createHash('sha256').update(artifact).digest('hex'),
    buildBytes: artifact.length, upgradeAuthority: upgrade.address };
}
const trusted: ManifestTrust = { cluster: 'localnet', genesisHash: fixture.genesisHash, programs, altAddresses: [alt] };
// Generated files stay under the ignored artifacts tree; tests never write tracked files.
const out = root + 'artifacts/port/CP09/';
await mkdir(out, { recursive: true });
const outputPath = out + 'public-manifest.solana.json';
const manifest = await runManifestRoundTrip({ rpc, cluster: 'localnet', trusted, marketIds: [id], altAddresses: [alt] }, {
  rpcUrl: fixture.rpcUrl, artifactsDir: root + 'solana/target/deploy', outputPath,
});
await test('oracle_cli_reads_real_manifest_deployment_through_adapter', async () => {
  const result = await promisify(execFile)('bun', [root + 'oracle/packages/oracle-cli/src/cli.ts', 'solana-read',
    '--input', outputPath, '--rpc', fixture.rpcUrl, '--market-id', Buffer.from(id).toString('hex')]);
  assert.equal(JSON.parse(result.stdout).data.state, 7);
  // An unverified manifest file must not redirect reads to another program.
  const tampered = out + 'tampered-oracle.solana.json';
  await writeFile(tampered, JSON.stringify({ ...manifest, programs: { ...manifest.programs, oracle: manifest.programs.engine } }));
  await assert.rejects(promisify(execFile)('bun', [root + 'oracle/packages/oracle-cli/src/cli.ts', 'solana-read',
    '--input', tampered, '--rpc', fixture.rpcUrl, '--market-id', Buffer.from(id).toString('hex')]),
  { code: 1, stderr: 'oracle-cli solana-read: MANIFEST_PROGRAM_ID_MISMATCH:oracle\n' });
});
console.log('CP09_RESULT:' + JSON.stringify({ passed: true, trade }, (_, value) => typeof value === 'bigint' ? value.toString() : value));
