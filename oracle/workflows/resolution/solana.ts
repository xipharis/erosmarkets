import { bytesToBase64, bytesToHex, calculateAccountsHash, consensusIdenticalAggregation, cre, encodeForwarderReport, getNetwork,
  handler, HTTPCapability, prepareSolanaReportRequest, Runner, solanaAccountMeta, solanaAccountMetasToJson,
  solanaAddressToBytes, SolanaClient, SolanaTxStatus, text, type HTTPPayload, type HTTPSendRequester, type Runtime } from '@chainlink/cre-sdk'
import { hexToBytes, keccak256, toBytes, type Hex } from 'viem'
import { z } from 'zod'
import { address, createNoopSigner } from '@solana/kit'
import { EROS_ORACLE_PROGRAM_ADDRESS } from '@eros/solana-clients/oracle/programs/erosOracle'
import { getOnReportInstruction } from '@eros/solana-clients/oracle/instructions/onReport'
import { getMarketCoreDecoder, MARKET_CORE_DISCRIMINATOR } from '@eros/solana-clients/oracle/accounts/marketCore'
import { getResolutionDecoder, RESOLUTION_DISCRIMINATOR } from '@eros/solana-clients/oracle/accounts/resolution'
import { allowListed, buildUrl, type FeedSpec } from '../../packages/feedspec/src/index'
import { nodeFetch, ZERO32 } from '../../packages/feedspec/src/fetch'
import { specHash } from '../../packages/feedspec/src/hash'
import { decodeRegistryListing } from '../../services/local-integration/src/solana-listing'

const hash = z.string().regex(/^0x[0-9a-fA-F]{64}$/)
const configSchema = z.object({
  receiver: z.string(), chainSelectorName: z.enum(['solana-devnet', 'solana-mainnet']), isTestnet: z.boolean(),
  simulation: z.boolean(), authorizedKeys: z.array(z.object({ type: z.literal('KEY_TYPE_ECDSA_EVM'), publicKey: z.string() })),
  httpTimeout: z.string().regex(/^[0-9]+s$/), computeLimit: z.number().int().positive(),
  authSecrets: z.array(z.object({ authRef: hash, secretId: z.string(), header: z.string(), prefix: z.string() })),
  markets: z.record(z.string(), z.object({ text: z.string(), accounts: z.array(z.object({ key: z.string(), writable: z.boolean() })) })),
}).refine(c => c.simulation || c.authorizedKeys.length > 0, 'Production HTTP trigger requires an authorized workflow caller')
type Config = z.infer<typeof configSchema>
type Request = { marketId: Hex; requestedAt: string; requestCount: number; specHash: Hex; feed: FeedSpec; allowList: string[] }
type HTTPResponse = ReturnType<ReturnType<HTTPSendRequester['sendRequest']>['result']>
const fetchAndEvaluate = nodeFetch<HTTPResponse>({ text: response => text(response), hashLexeme: lexeme => keccak256(toBytes(lexeme)) })

/** CP07 ReportV1 is exactly Borsh u8/u64/[u8;32]/u8/u64/[u8;32]/[u8;32]. */
export function solanaReport(request: Request, selector: bigint, outcome: 1 | 2, valueHash: Hex) {
  const out = new Uint8Array(114)
  const view = new DataView(out.buffer)
  const observedAt = BigInt(request.requestedAt)
  if (observedAt < 0n || observedAt > 0xffff_ffff_ffff_ffffn) throw new Error('Invalid report timestamp')
  out[0] = 1; view.setBigUint64(1, selector, true); out.set(hexToBytes(request.marketId), 9)
  out[41] = outcome; view.setBigUint64(42, observedAt, true); out.set(hexToBytes(valueHash), 50); out.set(hexToBytes(request.specHash), 82)
  return out
}

export function onSolanaResolutionRequested(runtime: Runtime<Config>, payload: HTTPPayload): string {
  const request = JSON.parse(new TextDecoder().decode(payload.input)) as Request
  const cfg = runtime.config
  const id = hash.parse(request.marketId)
  hash.parse(request.specHash)
  if (!/^\d+$/.test(request.requestedAt) || !Number.isInteger(request.requestCount) || request.requestCount < 1) throw new Error('Invalid resolution request')
  const market = cfg.markets[id.toLowerCase()]
  if (!market) return `error:${id}:MARKET_NOT_CONFIGURED`
  const { accounts } = market
  if (cfg.receiver !== EROS_ORACLE_PROGRAM_ADDRESS || accounts.length !== (cfg.simulation ? 10 : 9)) throw new Error('Invalid on_report account list')
  const expected = getOnReportInstruction({ forwarderState: address(accounts[0].key), forwarderAuthority: createNoopSigner(address(accounts[1].key)),
    config: address(accounts[2].key), core: address(accounts[3].key), resolution: address(accounts[4].key), trustSet: address(accounts[5].key),
    eventAuthority: address(accounts[7].key), program: EROS_ORACLE_PROGRAM_ADDRESS, metadata: new Uint8Array(), report: new Uint8Array() }).accounts
  if (expected.some((meta, index) => meta.address !== accounts[index].key || ((meta.role & 1) !== 0) !== accounts[index].writable)
    || (cfg.simulation && accounts[9].writable)) throw new Error('Invalid on_report account order or privileges')
  const network = getNetwork({ chainFamily: 'solana', chainSelectorName: cfg.chainSelectorName, isTestnet: cfg.isTestnet })
  if (!network) throw new Error('Missing Solana chain selector')
  const solana = new SolanaClient(network.chainSelector.selector)
  // Canonical on_report account positions: core (3), resolution (4). The configured account hash
  // and these independently finalized reads bind the HTTP payload to the same pending request.
  // The pinned official simulator supports this canonical singular read; its batch read is unimplemented.
  const raw = [accounts[3].key, accounts[4].key, market.text].map(key => {
    const account = solana.getAccountInfoWithOpts(runtime, { account: bytesToBase64(solanaAddressToBytes(key)),
      opts: { encoding: 'ENCODING_TYPE_BASE64', commitment: 'COMMITMENT_TYPE_FINALIZED' } }).result().value
    if (!account || account.executable || bytesToHex(account.owner) !== bytesToHex(solanaAddressToBytes(cfg.receiver)) || account.data?.body.case !== 'raw') throw new Error('Invalid oracle account read')
    return account.data.body.value
  })
  if (raw.length !== 3 || !MARKET_CORE_DISCRIMINATOR.every((byte, index) => raw[0][index] === byte)
    || !RESOLUTION_DISCRIMINATOR.every((byte, index) => raw[1][index] === byte)) throw new Error('Invalid oracle account discriminator')
  const core = getMarketCoreDecoder().decode(raw[0]), resolution = getResolutionDecoder().decode(raw[1])
  const hex = (value: ArrayLike<number>) => bytesToHex(Uint8Array.from(value))
  if (hex(core.marketId) !== id.toLowerCase() || hex(resolution.marketId) !== id.toLowerCase() || !core.hasFeed
    || hex(core.specHash) !== request.specHash.toLowerCase()) return `error:${id}:REGISTRY_MISMATCH`
  if (resolution.state !== 3 || resolution.requestCount !== request.requestCount || resolution.lastRequestAt !== BigInt(request.requestedAt)) return `skip:${id}:REQUEST_NO_LONGER_PENDING`
  if (specHash(request.feed) !== request.specHash.toLowerCase()) return `error:${id}:SPEC_HASH_MISMATCH`
  const listing = decodeRegistryListing(id as Hex, core, raw[2])
  let url: string
  try { url = buildUrl(listing.feed) } catch { return `error:${id}:BAD_URL` }
  if (!allowListed(url, listing.allowList)) return `error:${id}:HOST_NOT_ALLOWED`
  let authHeader = '', authValue = ''
  if (listing.feed.authRef !== ZERO32) {
    const entry = cfg.authSecrets.find(a => a.authRef.toLowerCase() === listing.feed.authRef.toLowerCase())
    if (!entry) return `error:${id}:UNKNOWN_AUTH_REF`
    authHeader = entry.header; authValue = entry.prefix + runtime.getSecret({ id: entry.secretId }).result().value
  }
  let agreed: string
  try {
    agreed = new cre.capabilities.HTTPClient().sendRequest(runtime, fetchAndEvaluate, consensusIdenticalAggregation<string>())(
      listing.feed, url, cfg.httpTimeout, authHeader, authValue).result()
  } catch { return `noconsensus:${id}` }
  const [status, valueHash, code] = agreed.split('|')
  if (status !== 'YES' && status !== 'NO') return `nowrite:${id}:${status}:${code}`
  const metas = accounts.map(a => solanaAccountMeta(a.key, a.writable))
  const envelope = encodeForwarderReport({ accountHash: calculateAccountsHash(metas),
    payload: solanaReport(request, network.chainSelector.selector, status === 'YES' ? 1 : 2, hash.parse(valueHash) as Hex) })
  const report = runtime.report(prepareSolanaReportRequest(envelope)).result()
  const written = solana.writeReport(runtime, {
    receiver: bytesToHex(solanaAddressToBytes(cfg.receiver)), report, remainingAccounts: solanaAccountMetasToJson(metas),
    computeConfig: { computeLimit: cfg.computeLimit },
  }).result()
  if (written.txStatus !== SolanaTxStatus.SUCCESS || !written.txSignature) return `write_failed:${id}`
  return `proposed:${id}:${status}:${bytesToHex(written.txSignature)}`
}

export async function main() {
  const runner = await Runner.newRunner<Config>({ configSchema })
  await runner.run(config => [handler(new HTTPCapability().trigger({ authorizedKeys: config.authorizedKeys }), onSolanaResolutionRequested)])
}
