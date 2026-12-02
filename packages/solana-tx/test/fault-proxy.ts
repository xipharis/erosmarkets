import { createServer } from 'node:http';

export type RpcCall = { index: number; method: string; params: unknown[]; forwarded: boolean; response?: unknown };
export type RpcFault = (call: RpcCall) => 'before' | 'after' | 'hang-after' | undefined;

/** Transport faults only: successful RPC payloads always come from the real validator. */
export async function startFaultProxy(upstream: string, options: { fault?: RpcFault } = {}) {
  const calls: RpcCall[] = [];
  let fault = options.fault;
  const server = createServer(async (request, response) => {
    try {
      let body = '';
      for await (const chunk of request) body += chunk;
      const message = JSON.parse(body);
      const call: RpcCall = { index: calls.length, method: message.method, params: message.params ?? [], forwarded: false };
      calls.push(call);
      const action = fault?.(call);
      if (action === 'before') { response.writeHead(503).end('Injected RPC outage before forwarding'); return; }
      const result = await fetch(upstream, { method: 'POST', headers: { 'content-type': 'application/json' }, body,
        signal: AbortSignal.timeout(15_000) });
      const text = await result.text();
      call.response = JSON.parse(text); call.forwarded = true;
      if (action === 'hang-after') return; // The test kills the client before this connection completes.
      if (action === 'after') { response.writeHead(503).end('Injected lost reply after forwarding'); return; }
      response.writeHead(result.status, { 'content-type': 'application/json' }).end(text);
    } catch (error) {
      if (!response.headersSent) response.writeHead(502);
      response.end(error instanceof Error ? error.message : String(error));
    }
  });
  await new Promise<void>((resolve, reject) => { server.once('error', reject); server.listen(0, '127.0.0.1', resolve); });
  const address = server.address();
  if (!address || typeof address === 'string') throw new Error('RPC proxy did not bind a TCP port.');
  return { url: `http://127.0.0.1:${address.port}`, calls,
    setFault(next?: RpcFault) { fault = next; },
    async close() {
      server.closeAllConnections();
      await new Promise<void>((resolve, reject) => server.close(error => error ? reject(error) : resolve()));
    },
  };
}
