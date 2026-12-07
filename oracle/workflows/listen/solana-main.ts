import { solanaServiceError } from '@eros/chain/solana'
import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { setTimeout as sleep } from 'node:timers/promises'
import { openSolanaService } from '../../services/local-integration/src/solana-runtime.js'
import { oracleProgram } from '../../services/local-integration/src/solana-registry.js'
import { SolanaResolutionListener } from './solana.js'
import { creSimulationTrigger, type CreSimulationConfig } from './solana-simulation.js'
import { creHttpTrigger, type CreHttpConfig } from './solana-http.js'

async function main() {
  const service = await openSolanaService('cre-listener')
  try {
    const config = JSON.parse(readFileSync(process.env.SOLANA_SERVICE_CONFIG!, 'utf8')) as CreSimulationConfig & { creTransport: 'simulation' | 'http'; creHttp?: CreHttpConfig }
    const oracle = await service.registry.config()
    if (!['simulation', 'http'].includes(config.creTransport) || (config.creTransport === 'simulation') !== oracle.simMode) throw new Error('CRE transport must match the oracle forwarder mode')
    if (config.creTransport === 'http' && !config.creHttp) throw new Error('CRE HTTP gateway, workflow ID and dedicated authorized caller key are required')
    const listener = new SolanaResolutionListener({ path: join(service.dir, 'requests.json'), scope: service.scope, program: oracleProgram, reader: service.registry,
      trigger: config.creTransport === 'http' ? creHttpTrigger(config.creHttp!) : creSimulationTrigger({ registry: service.registry, signer: service.signer.address, keypair: service.config.keypair, dir: service.dir, config }) })
    do {
      try {
        await service.scanner.scan(delivery => listener.intake(delivery))
        await listener.process()
      } catch (error) {
        console.error(solanaServiceError(error))
        if (process.env.RUN_ONCE === '1') { process.exitCode = 1; break }
      }
      if (process.env.RUN_ONCE === '1') { if (listener.pending().length) process.exitCode = 1; break }
      await sleep(service.config.pollMs)
    } while (!service.stop.signal.aborted)
  } finally { service.close() }
}

await main().catch(error => { console.error(solanaServiceError(error)); process.exitCode = 1 })
