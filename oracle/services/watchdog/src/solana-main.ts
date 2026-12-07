import { solanaServiceError } from '@eros/chain/solana'
import { setTimeout as sleep } from 'node:timers/promises'
import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { loadGas } from '@eros-oracle/oracle-sdk'
import { openSolanaService } from '../../local-integration/src/solana-runtime.js'
import { snapshotLoader, WATCHDOG_MODEL } from './model.js'
import { solanaWatchdogChain } from './solana-chain.js'
import { Watchdog } from './watchdog.js'
import { assertLiveness, DISPUTE_MARGIN_SECS } from './timing.js'

async function main() {
  const service = await openSolanaService('watchdog')
  try {
    if (process.env.WATCHDOG_TESTNET_DISPUTE_MARGIN_SECS !== undefined) throw new Error('The Monad-specific dispute-margin override is not a Solana policy')
    const chain = solanaWatchdogChain({ ...service, path: join(service.dir, 'events.json') })
    for (const market of service.manifest.markets) assertLiveness(await chain.liveness(`0x${market.marketId}`), DISPUTE_MARGIN_SECS)
    const feedAuth = process.env.FEED_AUTH ? JSON.parse(readFileSync(process.env.FEED_AUTH, 'utf8')) as Record<string, { header: string; env: string }> : {}
    const pager = process.env.PAGER_WEBHOOK ? new URL(process.env.PAGER_WEBHOOK) : undefined
    const watchdog = new Watchdog({ chain, gas: loadGas(), disputeMarginSecs: DISPUTE_MARGIN_SECS,
      page: async event => {
        console.error(JSON.stringify({ level: 'page', ...event }))
        if (pager) await fetch(pager, { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify(event) })
          .catch(error => console.error(JSON.stringify({ level: 'error', message: 'pager webhook failed', error: solanaServiceError(error) })))
      },
      l1: { fallbacks: process.env.FALLBACKS ? JSON.parse(readFileSync(process.env.FALLBACKS, 'utf8')) : {},
        auth: ref => { const auth = feedAuth[ref.toLowerCase()]; return auth && process.env[auth.env] ? { header: auth.header, value: process.env[auth.env]! } : null } },
      model: { model: process.env.WATCHDOG_MODEL ?? WATCHDOG_MODEL, loadSnapshot: snapshotLoader({ dir: process.env.SNAPSHOT_DIR ?? join(service.dir, 'snapshots') }) },
      log: (level, message, data) => console[level === 'info' ? 'log' : level](JSON.stringify({ level, message, ...data })) })
    do {
      try {
        const result = await watchdog.tick()
        for (const checked of result.checked) if (checked.result?.action !== 'WAIT') chain.acknowledge(checked.proposal)
      } catch (error) {
        console.error(solanaServiceError(error))
        if (process.env.RUN_ONCE === '1') process.exitCode = 1
      }
      if (process.env.RUN_ONCE === '1') break
      await sleep(service.config.pollMs)
    } while (!service.stop.signal.aborted)
  } finally { service.close() }
}

await main().catch(error => { console.error(solanaServiceError(error)); process.exitCode = 1 })
