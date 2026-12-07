import { execFile } from 'node:child_process'
import { existsSync, mkdirSync, readFileSync, realpathSync, symlinkSync, writeFileSync } from 'node:fs'
import { join, relative, resolve } from 'node:path'
import { parseEnv, promisify } from 'node:util'
import { generatePrivateKey } from 'viem/accounts'
import { createNoopSigner, getAddressEncoder, type Address } from '@solana/kit'
import { getOnReportInstruction, findSimRelayerPda, findTextPda } from '@eros/solana-clients/oracle'
import { SolanaRegistry, marketBytes, oracleProgram, pda, u32 } from '../../services/local-integration/src/solana-registry.js'
import type { SolanaCrePayload } from './solana.js'

export type CreSimulationConfig = { creProject: string; creWorkflow: string; creConfig: string; creEnvFile?: string; creSecretsFile?: string; creTarget: string; creBin?: string }

/** Keep CLI settings and its checked entrypoint in one private project; import the shipped implementation once. */
export function creWorkflowLauncher(config: CreSimulationConfig, directory: string) {
  if (!/^[a-zA-Z0-9_-]+$/.test(config.creTarget)) throw new Error('Invalid CRE target')
  const launch = join(directory, 'cre-workflow')
  mkdirSync(launch, { recursive: true, mode: 0o700 })
  writeFileSync(join(launch, 'project.yaml'), readFileSync(join(config.creProject, 'project.yaml')), { mode: 0o600 })
  writeFileSync(join(launch, 'main.ts'), `import { main as workflow } from ${JSON.stringify(resolve(config.creWorkflow, 'main'))}\nexport async function main() { await workflow() }\n`, { mode: 0o600 })
  writeFileSync(join(launch, 'tsconfig.json'), readFileSync(resolve(config.creWorkflow, '../tsconfig.json')), { mode: 0o600 })
  const modules = realpathSync(resolve(config.creWorkflow, '../node_modules')), link = join(launch, 'node_modules')
  if (!existsSync(link)) symlinkSync(modules, link, 'dir')
  else if (realpathSync(link) !== modules) throw new Error('CRE launcher dependency directory mismatch')
  const secrets = config.creSecretsFile ? relative(launch, resolve(config.creSecretsFile)) : ''
  writeFileSync(join(launch, 'workflow.yaml'), `${config.creTarget}:\n  user-workflow:\n    workflow-name: eros-solana-resolution\n  workflow-artifacts:\n    workflow-path: ./main.ts\n    config-path: ""\n    secrets-path: ${JSON.stringify(secrets)}\n`, { mode: 0o600 })
  return launch
}

/** The official CLI owns report signing and forwarder delivery; this never calls on_report directly. */
export function creSimulationTrigger(o: { registry: SolanaRegistry; signer: Address; keypair: string; dir: string; config: CreSimulationConfig }) {
  const exec = promisify(execFile)
  return async (payload: SolanaCrePayload) => {
    const oracle = await o.registry.config(), resolution = await o.registry.resolution(payload.marketId)
    const trust = await o.registry.trustSet(resolution.trustSetId)
    if (!oracle.simMode || trust.cfg.production) throw new Error('Local CRE simulation cannot submit for a production trust set')
    const base = JSON.parse(readFileSync(o.config.creConfig, 'utf8'))
    const authority = await pda(oracle.simForwarder, 'forwarder', getAddressEncoder().encode(oracle.simForwarderState), getAddressEncoder().encode(oracleProgram))
    const accounts = getOnReportInstruction({ forwarderState: oracle.simForwarderState, forwarderAuthority: createNoopSigner(authority),
      config: await pda(oracleProgram, 'oracle'), core: await pda(oracleProgram, 'market_core', marketBytes(payload.marketId)),
      resolution: await pda(oracleProgram, 'resolution', marketBytes(payload.marketId)), trustSet: await pda(oracleProgram, 'trust_set', u32(resolution.trustSetId)),
      eventAuthority: await pda(oracleProgram, '__event_authority'), program: oracleProgram, metadata: new Uint8Array(), report: new Uint8Array() }).accounts
      .map(account => ({ key: account.address, writable: (account.role & 1) !== 0 }))
    accounts.push({ key: (await findSimRelayerPda({ relayer: o.signer }))[0], writable: false })
    const payloadPath = join(o.dir, 'request.json'), configPath = join(o.dir, 'workflow-config.json')
    writeFileSync(payloadPath, JSON.stringify(payload), { mode: 0o600 })
    writeFileSync(configPath, JSON.stringify({ ...base, receiver: oracleProgram, simulation: true,
      markets: { [payload.marketId]: { accounts, text: (await findTextPda({ marketId: marketBytes(payload.marketId) }))[0] } } }), { mode: 0o600 })
    const launch = creWorkflowLauncher(o.config, o.dir)
    const args = ['workflow', 'simulate', launch, '--target', o.config.creTarget,
      '--project-root', resolve(o.config.creProject),
      '--config', configPath, '--http-payload', payloadPath, '--trigger-index', '0', '--limits', 'default', '--non-interactive', '--broadcast']
    const result = await exec(o.config.creBin ?? 'cre', args, { cwd: resolve(o.config.creProject),
      env: { ...process.env, ...(o.config.creEnvFile ? parseEnv(readFileSync(o.config.creEnvFile, 'utf8')) : {}),
        // CLI initialization requires an ECDSA identity even for Solana; it is disposable and never funds a chain transaction.
        CRE_SOLANA_PRIVATE_KEY: resolve(o.keypair), CRE_ETH_PRIVATE_KEY: generatePrivateKey().slice(2) }, timeout: 180_000 })
    writeFileSync(join(o.dir, 'last-simulation.log'), result.stdout + result.stderr, { mode: 0o600 })
  }
}
