// The GraphQL endpoint, served as Hasura serves Envio's API: POST /v1/graphql with {query, variables[, operationName]},
// responding {data} or {errors}. Browsers call it directly (NEXT_PUBLIC_INDEXER_URL), so CORS is open, as Hasura's is.
import { createServer, type Server } from 'node:http'
import type { Api } from './api.ts'

const MAX_BODY = 1_000_000

export function serve(api: Api, port: number, host = '127.0.0.1'): Promise<Server> {
  const server = createServer((req, res) => {
    res.setHeader('access-control-allow-origin', '*')
    res.setHeader('access-control-allow-headers', 'content-type')
    res.setHeader('access-control-allow-methods', 'POST, GET, OPTIONS')
    if (req.method === 'OPTIONS') { res.writeHead(204).end(); return }
    if (req.method === 'GET' && req.url === '/healthz') { res.writeHead(200, { 'content-type': 'text/plain' }).end('ok'); return }
    if (req.method !== 'POST' || req.url !== '/v1/graphql') { res.writeHead(404).end(); return }
    let size = 0
    const chunks: Buffer[] = []
    req.on('data', (c: Buffer) => {
      size += c.length
      if (size > MAX_BODY) { res.writeHead(413).end(); req.destroy(); return }
      chunks.push(c)
    })
    req.on('end', async () => {
      if (res.writableEnded) return
      let body: { query?: unknown; variables?: unknown; operationName?: unknown }
      try { body = JSON.parse(Buffer.concat(chunks).toString('utf8')) } catch {
        res.writeHead(400, { 'content-type': 'application/json' }).end(JSON.stringify({ errors: [{ message: 'invalid JSON body' }] })); return
      }
      if (typeof body.query !== 'string') {
        res.writeHead(400, { 'content-type': 'application/json' }).end(JSON.stringify({ errors: [{ message: 'query is required' }] })); return
      }
      if (body.operationName != null && typeof body.operationName !== 'string') {
        res.writeHead(400, { 'content-type': 'application/json' }).end(JSON.stringify({ errors: [{ message: 'operationName must be a string' }] })); return
      }
      const result = await api.execute(body.query, (body.variables ?? {}) as Record<string, unknown>, body.operationName ?? undefined)
      res.writeHead(200, { 'content-type': 'application/json' }).end(JSON.stringify(result))
    })
  })
  return new Promise((ok, fail) => server.once('error', fail).listen(port, host, () => ok(server)))
}
