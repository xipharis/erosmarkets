import { solanaServiceError } from '@eros/chain/solana'
import { existsSync, readFileSync } from 'node:fs'
import { join } from 'node:path'
import { address } from '@solana/kit'
import { takeSnapshot } from '@eros-oracle/snapshotter'
import { openSolanaService, serviceSigner } from '../../local-integration/src/solana-runtime.js'
import { oracleProgram } from '../../local-integration/src/solana-registry.js'
import { placeholderMaps, type CalibrationMap } from './calibration.js'
import { scanSnapshot } from './injection/index.js'
import { askPanel } from './models/index.js'
import { loadPrompts } from './prompts/index.js'
import { SolanaPanelRunner } from './solana-runner.js'
import { solanaPanelChain, solanaPanelInstructions } from './solana-chain.js'
import { SolanaPanelSubmissions } from './solana-submissions.js'

async function main() {
  const service = await openSolanaService('panel-runner')
  try {
    const cfg = JSON.parse(readFileSync(process.env.SOLANA_SERVICE_CONFIG!, 'utf8')) as { attestorKeypair: string; attestorAddress: string }
    const attestor = await serviceSigner({ path: cfg.attestorKeypair, role: 'panel-attestor', expectedAddress: address(cfg.attestorAddress) })
    if (attestor.address === service.signer.address) throw new Error('Panel relayer and attestor keys must have separate roles')
    const models = (process.env.PANEL_MODELS ?? '').split(',').map(m => m.trim()).filter(Boolean)
    if (!models.length) throw new Error('PANEL_MODELS is required')
    const maps: CalibrationMap[] = process.env.CALIBRATION ? JSON.parse(readFileSync(process.env.CALIBRATION, 'utf8')) : placeholderMaps(models)
    const chain = solanaPanelChain(service.registry, service.scanner, { path: join(service.dir, 'markets.json'), scope: service.scope })
    const solana = new SolanaPanelSubmissions({ path: join(service.dir, 'submissions.json'), scope: service.scope, program: oracleProgram,
      tx: service.tx, journal: service.journal, now: () => service.registry.now(), lookupTables: service.lookupTables, instructions: (p, uri) => solanaPanelInstructions(service.registry, attestor, p, uri) })
    // This entry runs under Node (`start:solana`); the shared model client and classifier default to Bun.sleep.
    const sleep = (ms: number) => new Promise<void>(resolve => setTimeout(resolve, ms))
    const runner = new SolanaPanelRunner({ chain, solana, models, maps, prompts: loadPrompts(), takeSnapshot,
      scan: (snapshot, prompt) => scanSnapshot(snapshot, prompt, { sleep }),
      askPanel: (m, call, items) => askPanel(m, call, items, { sleep }), snapshotDir: process.env.SNAPSHOT_DIR ?? join(service.dir, 'snapshots'),
      pagesFor: id => process.env.SOURCES && existsSync(process.env.SOURCES) ? JSON.parse(readFileSync(process.env.SOURCES, 'utf8'))[id.toLowerCase()] ?? [] : [],
      log: (level, message, data) => console[level === 'info' ? 'log' : level](JSON.stringify({ level, message, ...data })) })
    if (process.env.RUN_ONCE === '1') await runner.tick()
    else await runner.run(service.config.pollMs, service.stop.signal)
  } finally { service.close() }
}

await main().catch(error => { console.error(solanaServiceError(error)); process.exitCode = 1 })
