import { solanaServiceError } from '@eros/chain/solana'
import { createServer } from 'node:http'
import { address } from '@solana/kit'
import { openSolanaService } from './solana-runtime.js'
import { SolanaLocalReadModel } from './solana-read-model.js'

/** Browser origins allowed to call the read API unless READ_ALLOWED_ORIGINS is set. */
const defaultOrigins = ['http://localhost:3000', 'http://127.0.0.1:3000', 'http://localhost:3100', 'http://127.0.0.1:3100', 'http://localhost:5173', 'http://127.0.0.1:5173', 'http://localhost:8787', 'http://127.0.0.1:8787']

async function main() {
  const command = process.argv[2] ?? 'snapshot'
  if (!['snapshot', 'events', 'serve'].includes(command)) throw new Error('Usage: solana-main.ts [snapshot|events|serve]; upkeep, liquidator and sampler use the shared market-ops Solana entry')
  const s = await openSolanaService('local-integration')
  const json = (value: unknown) => JSON.stringify(value, (_key, item) => typeof item === 'bigint' ? item.toString() : item instanceof Uint8Array ? `0x${Buffer.from(item).toString('hex')}` : item)
  let model: SolanaLocalReadModel | undefined
  try {
    const readModel = model = new SolanaLocalReadModel(s)
    if (command === 'snapshot') console.log(json(await readModel.snapshot()))
    else if (command === 'events') console.log(json(await readModel.events(process.argv[3])))
    else {
      const origins = new Set(process.env.READ_ALLOWED_ORIGINS?.split(',').map(value => value.trim()) ?? defaultOrigins)
      const port = Number(process.env.LOCAL_READ_PORT ?? '8787')
      if (!Number.isInteger(port) || port < 1024 || port > 65535) throw new Error('Invalid LOCAL_READ_PORT')
      const server = createServer(async (request, response) => {
        response.setHeader('Content-Type', 'application/json'); response.setHeader('Cache-Control', 'no-store'); response.setHeader('X-Content-Type-Options', 'nosniff')
        if (request.headers.origin) {
          if (!origins.has(request.headers.origin)) { response.writeHead(403).end(json({ error: 'ORIGIN_NOT_ALLOWED' })); return }
          response.setHeader('Access-Control-Allow-Origin', request.headers.origin); response.setHeader('Vary', 'Origin')
        }
        if (request.method !== 'GET') { response.writeHead(405).end(json({ error: 'READ_ONLY' })); return }
        try {
          const url = new URL(request.url ?? '/', 'http://localhost')
          if (url.pathname === '/manifest') { response.end(json(s.manifest)); return }
          if (url.pathname === '/events') { response.end(json(await readModel.events(url.searchParams.get('after') ?? undefined))); return }
          if (!['/snapshot', '/health'].includes(url.pathname)) { response.writeHead(404).end(json({ error: 'NOT_FOUND' })); return }
          const owners = url.searchParams.getAll('owner').map(address)
          response.end(json(await readModel.snapshot(owners)))
        } catch { response.writeHead(503).end(json({ error: 'READ_UNAVAILABLE' })) }
      })
      await new Promise<void>((resolve, reject) => { server.once('error', reject); server.listen(port, '127.0.0.1', resolve) })
      console.log(json({ chain: 'solana', readOnly: true, address: `http://127.0.0.1:${port}` }))
      await new Promise<void>(resolve => s.stop.signal.addEventListener('abort', () => server.close(() => resolve()), { once: true }))
    }
  } finally { model?.close(); s.close() }
}

await main().catch(error => { console.error(solanaServiceError(error)); process.exitCode = 1 })
