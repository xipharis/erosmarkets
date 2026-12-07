import { createHash, randomUUID } from 'node:crypto'
import { constants, closeSync, fstatSync, openSync, readFileSync, realpathSync } from 'node:fs'
import { sep } from 'node:path'
import { fileURLToPath } from 'node:url'
import { getAddress, hexToBytes, parseSignature, type Hex } from 'viem'
import { privateKeyToAccount, type PrivateKeyAccount } from 'viem/accounts'
import { canonicalize } from '../../services/snapshotter/src/jcs.js'
import type { SolanaCrePayload } from './solana.js'

export type CreHttpConfig = { gatewayUrl: string; workflowId: string; authFile: string; authAddress: string }

/** CRE's documented ETH JWT authenticates the HTTP caller, never a chain transaction. */
export async function creHttpRequest(input: SolanaCrePayload, workflowId: string, account: PrivateKeyAccount) {
  if (!/^[0-9a-fA-F]{64}$/.test(workflowId)) throw new Error('Invalid CRE workflow ID')
  const id = randomUUID()
  const body = canonicalize({ id, jsonrpc: '2.0', method: 'workflows.execute', params: { input, workflow: { workflowID: workflowId } } })
  const now = Math.floor(Date.now() / 1000)
  const encode = (value: unknown) => Buffer.from(JSON.stringify(value)).toString('base64url')
  const message = `${encode({ alg: 'ETH', typ: 'JWT' })}.${encode({ digest: `0x${createHash('sha256').update(body).digest('hex')}`,
    iss: account.address, iat: now, exp: now + 300, jti: randomUUID() })}`
  const { r, s, yParity } = parseSignature(await account.signMessage({ message }))
  if (yParity === undefined) throw new Error('Missing CRE HTTP signature recovery bit')
  const signature = Buffer.concat([hexToBytes(r), hexToBytes(s), Uint8Array.of(yParity)]).toString('base64url')
  return { id, body, token: `${message}.${signature}` }
}

/** Dedicated, externally mounted authentication key: no EVM or Solana service-key fallback. */
export function creHttpTrigger(config: CreHttpConfig) {
  const url = new URL(config.gatewayUrl)
  if (url.protocol !== 'https:' || url.username || url.password || url.hash) throw new Error('CRE gateway must be an explicit HTTPS endpoint')
  const root = realpathSync(fileURLToPath(new URL('../../../', import.meta.url)))
  if (realpathSync(config.authFile).startsWith(root + sep)) throw new Error('CRE authentication keys must be outside the repository')
  const fd = openSync(config.authFile, constants.O_RDONLY | constants.O_NOFOLLOW)
  let secret: { role: string; privateKey: Hex }
  try {
    const stat = fstatSync(fd)
    if (!stat.isFile() || stat.uid !== process.getuid?.() || (stat.mode & 0o077) !== 0) throw new Error('Unsafe CRE HTTP authentication key file')
    secret = JSON.parse(readFileSync(fd, 'utf8'))
  } finally { closeSync(fd) }
  if (secret.role !== 'solana-cre-http-auth' || !/^0x[0-9a-fA-F]{64}$/.test(secret.privateKey)) throw new Error('Dedicated Solana CRE HTTP authentication key required')
  const account = privateKeyToAccount(secret.privateKey)
  if (account.address !== getAddress(config.authAddress)) throw new Error('CRE HTTP authorized caller mismatch')
  return async (payload: SolanaCrePayload) => {
    const request = await creHttpRequest(payload, config.workflowId, account)
    const response = await fetch(url, { method: 'POST', headers: { 'Content-Type': 'application/json', Authorization: `Bearer ${request.token}` },
      body: request.body, signal: AbortSignal.timeout(180_000), redirect: 'error' })
    if (!response.ok) throw new Error(`CRE HTTP_${response.status}`)
    const body = await response.json() as { id?: string; jsonrpc?: string; error?: unknown; result?: { workflow_id?: string; status?: string; workflow_execution_id?: string } }
    if (body.id !== request.id || body.jsonrpc !== '2.0' || body.error || body.result?.status !== 'ACCEPTED'
      || body.result.workflow_id?.replace(/^0x/, '').toLowerCase() !== config.workflowId.toLowerCase() || !body.result.workflow_execution_id) throw new Error('CRE gateway did not accept the configured workflow request')
  }
}
