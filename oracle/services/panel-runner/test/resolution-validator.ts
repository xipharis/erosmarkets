import assert from 'node:assert/strict'
import { execFileSync, spawn, type ChildProcess } from 'node:child_process'
import { closeSync, openSync, readFileSync, writeFileSync } from 'node:fs'
import { createServer } from 'node:net'
import { join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { setTimeout as sleep } from 'node:timers/promises'
import { address, createSolanaRpc } from '@solana/kit'
import { createSolanaChain } from '@eros/chain/solana'
import { ProgramEventScanner, SolanaTxJournal, SolanaTxService } from '@eros/solana-tx'
import * as oracle from '@eros/solana-clients/oracle'
import * as engine from '@eros/solana-clients/engine'
import { keccak256, toBytes } from 'viem'
import { TEST_BUDGET } from '../../../../packages/solana-tx/test/fixture.js'
import { serviceSigner } from '../../local-integration/src/solana-runtime.js'
import { SolanaRegistry, bytesToHex, marketBytes, oracleProgram, pda, u32 } from '../../local-integration/src/solana-registry.js'
import { SolanaResolutionListener } from '../../../workflows/listen/solana.js'
import { creSimulationTrigger } from '../../../workflows/listen/solana-simulation.js'
import { solanaCaseChain } from '../../committee-console/src/backend/solana-chain.js'
import { buildCase } from '../../committee-console/src/backend/case.js'
import { EvidenceStore } from '../../committee-console/src/backend/store.js'
import { proposalFromCase } from '../../committee-console/src/sign/bundle.js'
import { signSolanaBundle, collectSolanaBundle, submitSolanaBundle, type SolanaBundle } from '../../committee-console/src/sign/solana.js'

const directory = resolve(process.argv[2]!), root = fileURLToPath(new URL('../../../../', import.meta.url))
const fixture = JSON.parse(readFileSync(join(directory, 'fixture.json'), 'utf8'))
const portServer = createServer()
await new Promise<void>(resolve => portServer.listen(0, '127.0.0.1', resolve))
const port = (portServer.address() as { port: number }).port
await new Promise<void>(resolve => portServer.close(() => resolve()))
const rpcUrl = `http://127.0.0.1:${port}`
const accountFiles = JSON.parse(execFileSync('python3', ['-c', `import base64,json,pathlib,sys
root=pathlib.Path(sys.argv[1]); files=[]
for record in json.load(open(root/'genesis.json')):
 record['account']['data']=[base64.b64encode(bytes(record['account']['data'])).decode(),'base64']
 path=root/(record['pubkey']+'.account'); path.write_text(json.dumps(record)); files += [str(path)]
print(json.dumps(files))`, directory], { encoding: 'utf8' })) as string[]
const args = ['--quiet', '--reset', '--bind-address', '127.0.0.1', '--rpc-port', String(port), '--ledger', join(directory, 'ledger')]
for (const name of ['oracle', 'engine', 'venue']) args.push('--bpf-program', fixture[name], join(root, 'solana/target/deploy', `eros_${name}.so`))
args.push('--bpf-program', fixture.forwarder, join(root, 'solana/target/deploy/mock_forwarder.so'))
for (const path of accountFiles) args.push('--account', path.split('/').at(-1)!.replace('.account', ''), path)
const log = openSync(join(directory, 'validator.log'), 'w', 0o600)
const validator = spawn('solana-test-validator', args, { stdio: ['ignore', log, log] }); closeSync(log)
let worker: ChildProcess | undefined, journal: SolanaTxJournal | undefined
async function stop(child: ChildProcess) { if (child.exitCode !== null || child.signalCode !== null) return; const done = new Promise<void>(resolve => child.once('close', () => resolve())); child.kill('SIGKILL'); await done }
async function until<T>(read: () => Promise<T | undefined>, timeout = 90_000): Promise<T> {
  const deadline = Date.now() + timeout
  while (Date.now() < deadline) { const result = await read(); if (result !== undefined) return result; await sleep(100) }
  throw new Error('Resolution validator workflow timed out')
}
try {
  const rpc = createSolanaRpc(rpcUrl)
  await until(async () => { if (validator.exitCode !== null) throw new Error(readFileSync(join(directory, 'validator.log'), 'utf8')); try { await rpc.getVersion().send(); return true } catch { return undefined } })
  const signer = await serviceSigner({ path: join(directory, 'payer.json'), role: 'resolution-test-relayer', expectedAddress: address(fixture.payer) })
  const genesisHash = await rpc.getGenesisHash().send(), chain = createSolanaChain({ rpcUrl, signer, commitment: 'finalized' })
  const registry = new SolanaRegistry(chain, rpc)
  // Independent hand expectation from the public API, with the registered hash checked by the service reader.
  const feed = (await registry.text(bytesToHex(Uint8Array.from(fixture.cre.id)))).feed
  assert.equal(feed.target, '1'); assert.equal(feed.valuePath, 'userId'); assert.equal(feed.finalValue, '1')
  let panelSignature: string | undefined
  for (const stage of ['prepared', 'pending', 'confirmed', 'finalized']) {
    const env = { ...process.env }; delete env.NODE_TEST_CONTEXT
    worker = spawn(process.execPath, ['--import', join(root, 'oracle/node_modules/tsx/dist/loader.mjs'), fileURLToPath(new URL('./resolution-worker.ts', import.meta.url))],
      { stdio: ['pipe', 'pipe', 'pipe'], env })
    let output = '', error = ''
    worker.stdout!.on('data', data => { output += data.toString() }); worker.stderr!.on('data', data => { error += data.toString() })
    worker.stdin!.end(JSON.stringify({ directory, rpcUrl, stage }))
    const observed = await until(async () => {
      if (worker!.exitCode !== null) throw new Error(`Panel worker exited: ${error}`)
      const line = output.split('\n').find(line => line.startsWith('{'))
      return line ? JSON.parse(line) as { stage: string; complete: boolean; signature?: string } : undefined
    })
    assert.equal(observed.stage, stage); assert.equal(observed.complete, stage === 'finalized')
    if (observed.signature) { panelSignature ??= observed.signature; assert.equal(observed.signature, panelSignature) }
    await stop(worker); worker = undefined
  }
  const accepted = await chain.receiptAt(panelSignature!, 'finalized')
  assert.equal(accepted!.events.filter(e => e.programAddress === oracleProgram && e.name === 'PanelResultAccepted').length, 1)
  journal = new SolanaTxJournal({ path: join(directory, 'resolution-transactions.sqlite'), identity: { genesisHash, role: 'resolution-test', payer: signer.address }, budget: TEST_BUDGET })
  const tx = new SolanaTxService({ chain, rpc, signer, journal })
  const scanner = (consumer: string) => new ProgramEventScanner({ chain, rpc, journal: journal!, programAddress: oracleProgram, consumer, startSlot: 0n })
  // The committee uses the existing case/TTL/staleness policy and actual CP07 ed25519 precompile.
  const panelId = bytesToHex(Uint8Array.from(fixture.panel.id))
  const cases = solanaCaseChain(registry, scanner('committee'), { path: join(directory, 'cases.json'), scope: genesisHash })
  const c = await buildCase(panelId, cases, new EvidenceStore(directory))
  assert.equal(c.state, 'EarlyReview'); assert.equal(c.reviewable, true)
  const uri = 'eros-snapshot:cp10-committee-real-validator'
  let bundle: SolanaBundle = { version: 1, chain: 'solana', genesisHash, program: oracleProgram, clusterTag: bytesToHex((await registry.config()).clusterTag),
    proposal: proposalFromCase(c, { outcome: 'YES', evidenceHash: keccak256(toBytes('committee evidence')), evidenceURI: uri, noteHash: keccak256(toBytes('committee note')), now: await registry.now() }), evidenceURI: uri, signatures: [] }
  for (const index of [1, 0]) bundle = await signSolanaBundle(bundle, await serviceSigner({ path: join(directory, `committee-${index}.json`), role: `committee-${index}`, expectedAddress: address(fixture.committee[index]) }))
  assert.equal((await collectSolanaBundle(bundle, registry, genesisHash)).enough, true)
  let reviewed = await submitSolanaBundle(bundle, { registry, genesisHash, tx, journal })
  reviewed = await until(async () => { reviewed = await tx.resume(reviewed.id); return reviewed.status === 'finalized' ? reviewed : undefined })
  assert.equal(reviewed.outcome, 'succeeded'); assert.equal((await registry.resolution(panelId)).state, 7)
  // Emit an actual request after genesis, then deliver it through the real HTTP-trigger workflow and official forwarder.
  const creId = bytesToHex(Uint8Array.from(fixture.cre.id)), marketId = marketBytes(creId)
  const request = oracle.getRequestResolutionInstruction({ config: (await oracle.findConfigPda())[0], core: (await oracle.findCorePda({ marketId }))[0],
    resolution: (await oracle.findResolutionPda({ marketId }))[0], globals: await pda(oracleProgram, 'globals', u32(1)), resolutionSigner: (await oracle.findResolutionSignerPda())[0],
    engineGlobal: (await engine.findGlobalPda())[0], engineMarket: address(fixture.cre.market), engineTraders: address(fixture.cre.traders), engineObservations: address(fixture.cre.observations),
    engineReserve: address(fixture.cre.reserve), engineEventAuthority: await pda(engine.EROS_ENGINE_PROGRAM_ADDRESS, '__event_authority'), engineProgram: engine.EROS_ENGINE_PROGRAM_ADDRESS,
    eventAuthority: await pda(oracleProgram, '__event_authority'), program: oracleProgram })
  let requested = await tx.submit({ id: 'cre-request', instructions: [request] })
  requested = await until(async () => { requested = await tx.resume(requested.id); return requested.status === 'finalized' ? requested : undefined })
  assert.equal(requested.outcome, 'succeeded')
  writeFileSync(join(directory, 'project.yaml'), `local-sim:\n  rpcs:\n    - chain-name: solana-devnet\n      url: ${rpcUrl}\n`)
  writeFileSync(join(directory, 'cre-base.json'), JSON.stringify({ chainSelectorName: 'solana-devnet', isTestnet: true, simulation: true, authorizedKeys: [],
    httpTimeout: '10s', computeLimit: 300000, authSecrets: [] })) // Existing CP07 simulation CU allowance.
  let calls = 0
  const trigger = creSimulationTrigger({ registry, signer: signer.address, keypair: join(directory, 'payer.json'), dir: directory,
    config: { creProject: directory, creWorkflow: join(root, 'oracle/workflows/resolution/solana'), creConfig: join(directory, 'cre-base.json'), creTarget: 'local-sim' } })
  const listener = () => new SolanaResolutionListener({ path: join(directory, 'requests.json'), scope: genesisHash, program: oracleProgram, reader: registry,
    // The workflow must read the registry's authenticated allowlist, ignoring this tampered HTTP field.
    async trigger(payload) { calls++; await trigger({ ...payload, allowList: [] }) } })
  const intake = scanner('cre')
  await intake.scan(delivery => listener().intake(delivery))
  assert.equal(listener().pending().length, 1)
  await listener().process()
  await until(async () => (await registry.resolution(creId)).state === 7 ? true : undefined)
  await listener().process()
  await intake.scan(delivery => listener().intake(delivery))
  await listener().process()
  assert.equal(calls, 1); assert.equal(listener().pending().length, 0)
  const result = await registry.resolution(creId)
  assert.equal(result.proposed, 1); assert.equal(result.path, 1)
  assert.equal(bytesToHex(result.valueHash), keccak256(toBytes('1')))
  console.log('CP10_RESOLUTION_RESULT:' + JSON.stringify({ panelAccepted: 1, restartedStages: 4, committeeSignatures: 2, creInvocations: calls,
    creOutcome: result.proposed, realValidator: true, realCreCli: true, productionDon: 'unverified' }))
} finally { if (worker) await stop(worker); journal?.close(); await stop(validator) }
