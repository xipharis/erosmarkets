import { mkdirSync, readFileSync, realpathSync } from 'node:fs'
import { isAbsolute, join, relative, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { setTimeout as sleep } from 'node:timers/promises'
import { address, createSolanaRpc } from '@solana/kit'
import { assertLocalSolanaWrites, createSolanaChain, solanaServiceError } from '@eros/chain/solana'
import { parseSolanaManifest, verifySolanaManifest, type ManifestTrust } from '@eros/solana-clients/manifest'
import { assertPrivatePath, parseFeeBudget, readSolanaRoleSigner, SolanaTxJournal, SolanaTxService, roleFeeBudgets, readSolRunway, type SolanaFeeBudget } from '@eros/solana-tx'
import { SolanaMarketChain } from './solana-chain'
import { SolanaOpsStore } from './solana-store'
import { SolanaMarketOps } from './solana'
import { SolanaMaker, MakerPairedMaintenance } from './solana-maker'
import { SolanaKeeper } from '../../keeper/src/solana'

const root = fileURLToPath(new URL('../../../../', import.meta.url))
const roleNames = ['keeper', 'makerBuy', 'makerSell', 'sampler'] as const
type Role = typeof roleNames[number]
type Config = { version: 1; manifestPath: string; trustPath: string; rpcUrl: string; stateDir: string; markets: 'all'; intervalMs: number;
  roles: Record<Role, { keypairPath: string; budget: Record<keyof SolanaFeeBudget, string> }>;
  publishers?: { configPath: string }[]; nativeTargets?: { configPath: string }[];
  runway?: { launchMinutes: string; alertMinutes: string; transactionsPerHour: Record<Role, string> } }
const read = (path: string) => JSON.parse(readFileSync(path, 'utf8'))

/** Retry delay after a role's nth consecutive failure: 5 s doubling, at most 5 min. */
const retryMs = (failures: number) => Math.min(5_000 * 2 ** Math.min(failures - 1, 16), 300_000)
/** Consecutive failures at which a role pages (once, until it recovers). */
const PAGE_AFTER_FAILURES = 5

/** One round over every market's roles. A role's error is logged and retried after a growing delay while every other role
 * and market keeps running; a role failing PAGE_AFTER_FAILURES times in a row pages once, and again when it recovers. Only a
 * second writer (WRITER_FENCED) stops the process, because it invalidates every role's right to sign. */
export async function runSolanaJobs(jobs: { name: string; run: () => Promise<unknown> }[], stopped: () => boolean,
  health = new Map<string, { failures: number; nextAt: number }>(), now = Date.now()) {
  for (const job of jobs) {
    if (stopped()) break
    const h = health.get(job.name) ?? { failures: 0, nextAt: 0 }
    if (now < h.nextAt) continue
    try {
      const result = await job.run() as { action: string; record?: { signature: string; status: string } }
      console.log(JSON.stringify({ role: job.name, action: result.action, signature: result.record?.signature, status: result.record?.status }))
      if (h.failures >= PAGE_AFTER_FAILURES) console.error(JSON.stringify({ level: 'page', kind: 'ROLE_RECOVERED', role: job.name, failures: 0 }))
      health.set(job.name, { failures: 0, nextAt: 0 })
    } catch (error) {
      const reason = solanaServiceError(error)
      if (/\b(?:[A-Z]+_)?WRITER_FENCED\b/.test(reason)) { console.error(JSON.stringify({ role: job.name, error: reason })); throw error }
      const failures = h.failures + 1, delay = retryMs(failures)
      console.error(JSON.stringify({ role: job.name, error: reason, failures, retryInMs: delay }))
      if (failures === PAGE_AFTER_FAILURES) console.error(JSON.stringify({ level: 'page', kind: 'ROLE_FAILING', role: job.name, failures, detail: reason }))
      health.set(job.name, { failures, nextAt: now + delay })
    }
  }
}

export async function prepareSolanaServices(configPath: string) {
  const config = read(configPath) as Config
  if (config.version !== 1 || config.markets !== 'all' || !Number.isSafeInteger(config.intervalMs) || config.intervalMs < 1
    || config.intervalMs > 2_147_483_647 || !isAbsolute(config.stateDir)) throw new Error('INVALID_SOLANA_SUPERVISOR_CONFIG')
  const rpc = createSolanaRpc(config.rpcUrl), manifest = parseSolanaManifest(read(config.manifestPath))
  await verifySolanaManifest(manifest, { rpc, trusted: read(config.trustPath) as ManifestTrust })
  assertLocalSolanaWrites(config.rpcUrl, manifest.genesisHash)
  const roles = {} as Record<Role, { signer: Awaited<ReturnType<typeof readSolanaRoleSigner>>; budget: SolanaFeeBudget }>
  const addresses = new Map<string, { role: string; genesisHash: string }>()
  const loadRole = async (keypairPath: string, name: string, genesisHash: string) => {
    if (typeof keypairPath !== 'string' || !isAbsolute(keypairPath)) throw new Error('SOLANA_ROLE_KEYPAIR_PATH_REQUIRED')
    assertPrivatePath(keypairPath, { dir: false })
    const location = realpathSync(keypairPath), rel = relative(realpathSync(root), location)
    if (rel === '' || !rel.startsWith('..' + '/') && !isAbsolute(rel)) throw new Error('SOLANA_KEYS_MUST_BE_OUTSIDE_REPOSITORY')
    const signer = await readSolanaRoleSigner({ path: location, role: name })
    const previous = addresses.get(signer.address)
    if (previous && (previous.role !== name || previous.genesisHash !== genesisHash)) throw new Error('SOLANA_ROLE_KEYS_MUST_BE_DISTINCT')
    addresses.set(signer.address, { role: name, genesisHash })
    return signer
  }
  for (const name of roleNames) {
    const spec = config.roles[name]
    if (!spec) throw new Error('SOLANA_ROLE_KEYPAIR_PATH_REQUIRED')
    const signer = await loadRole(spec.keypairPath, name, manifest.genesisHash)
    roles[name] = { signer, budget: parseFeeBudget(spec.budget) }
  }
  const referenceGenesis = async (manifestPath: string, trustPath: string, rpcUrl: string) => {
    const reference = parseSolanaManifest(read(manifestPath))
    await verifySolanaManifest(reference, { rpc: createSolanaRpc(rpcUrl), trusted: read(trustPath) as ManifestTrust })
    assertLocalSolanaWrites(rpcUrl, reference.genesisHash)
    return reference.genesisHash
  }
  for (const publisher of config.publishers ?? []) {
    const p = read(publisher.configPath) as { publisherKeypair: string; feePayerKeypair: string; manifestFile: string; trustFile: string; rpcUrl: string }
    const genesis = await referenceGenesis(p.manifestFile, p.trustFile, p.rpcUrl)
    // One signing role may serve several markets on the same chain. Its market
    // jobs retain their own publication journals and explicit configured budgets.
    await loadRole(p.publisherKeypair, 'publisher-source', genesis)
    await loadRole(p.feePayerKeypair, 'publisher-fee-payer', genesis)
  }
  for (const target of config.nativeTargets ?? []) {
    const native = read(target.configPath) as { roles: Record<string, { keypairPath: string }>; deploymentManifestPath: string; trustPath: string; rpcUrl: string }
    const genesis = await referenceGenesis(native.deploymentManifestPath, native.trustPath, native.rpcUrl)
    for (const [name, role] of Object.entries(native.roles)) {
      if (!['keeper', 'maker', 'monitor'].includes(name)) throw new Error('INVALID_NATIVE_ROLE')
      await loadRole(role.keypairPath, name === 'maker' ? 'native-maker' : name, genesis)
    }
  }
  const lookupTables = Object.fromEntries(manifest.addressLookupTables.map(table => [address(table.address), table.addresses.map(address)]))
  return { config, manifest, rpc, roles, lookupTables }
}

export async function runSolanaServices(prepared: Awaited<ReturnType<typeof prepareSolanaServices>>) {
  const { config, manifest, rpc, roles, lookupTables } = prepared
  mkdirSync(config.stateDir, { recursive: true, mode: 0o700 })
  assertPrivatePath(config.stateDir, { dir: true })
  const journals: SolanaTxJournal[] = [], stores: SolanaOpsStore[] = []
  const jobs: { name: string; run: () => Promise<unknown> }[] = []
  let stopped = false
  const stop = () => { stopped = true }
  process.once('SIGINT', stop); process.once('SIGTERM', stop)
  try {
    const senders = {} as Record<Role, SolanaTxService>
    for (const name of roleNames) {
      const { signer, budget } = roles[name], chain = createSolanaChain({ rpcUrl: config.rpcUrl, signer, commitment: 'finalized' })
      const journal = new SolanaTxJournal({ path: join(config.stateDir, name + '.sqlite'), budget,
        identity: { genesisHash: manifest.genesisHash, role: name, payer: signer.address } })
      journals.push(journal); senders[name] = new SolanaTxService({ chain, rpc, signer, journal })
    }
    let legacyPromotions: ReturnType<SolanaTxJournal['list']> | undefined
    for (const m of manifest.markets) {
      const pair = new MakerPairedMaintenance()
      let samplerStore: SolanaOpsStore
      const latestPerpPromotion = async () => BigInt(samplerStore.state.lastPerpPromotion ?? '0')
      for (const name of roleNames) {
        const market = await SolanaMarketChain.connect({ rpcUrl: config.rpcUrl, genesisHash: manifest.genesisHash,
          marketId: Uint8Array.from(Buffer.from(m.marketId, 'hex')), signer: roles[name].signer, tx: senders[name], lookupTables })
        const store = new SolanaOpsStore(join(config.stateDir, m.marketId, name + '.json'),
          `${manifest.genesisHash}:${m.marketId}:${name}:${roles[name].signer.address}`, lookupTables)
        stores.push(store)
        const run = name === 'keeper' ? (() => { const service = new SolanaKeeper(market, store); return () => service.tick() })()
          : name === 'sampler' ? (() => {
            samplerStore = store
            const service = new SolanaMarketOps(market, store)
            if (store.state.lastPerpPromotion === undefined) {
              store.state.lastPerpPromotion = '0'
              legacyPromotions ??= senders.sampler.journal.list({ outcome: 'succeeded' })
              for (const record of legacyPromotions) service.rememberPromotion(record)
              store.save()
            }
            return () => service.tick('sample')
          })()
          : (() => { const service = new SolanaMaker(market, store, name === 'makerBuy' ? 'buy' : 'sell', undefined, pair, latestPerpPromotion); return () => service.tick() })()
        jobs.push({ name: `${m.marketId}:${name}`, run })
      }
    }
    const health = new Map<string, { failures: number; nextAt: number }>()
    while (!stopped) {
      await runSolanaJobs(jobs, () => stopped, health)
      if (!stopped) await sleep(config.intervalMs)
    }
  } finally {
    for (const store of stores) store.close()
    for (const journal of journals) journal.close()
    process.removeListener('SIGINT', stop); process.removeListener('SIGTERM', stop)
  }
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try {
  const [command, path] = process.argv.slice(2)
  if (!path || !['check', 'run', 'runway'].includes(command!)) throw new Error('USAGE_SOLANA_MAIN_CHECK_RUN_OR_RUNWAY_CONFIG')
  const prepared = await prepareSolanaServices(resolve(path))
  console.log(JSON.stringify({ checked: true, genesisHash: prepared.manifest.genesisHash, markets: prepared.manifest.markets.length,
    roles: Object.fromEntries(roleNames.map(name => [name, prepared.roles[name].signer.address])) }))
  if (command === 'run') await runSolanaServices(prepared)
  if (command === 'runway') {
    const r = prepared.config.runway
    if (!r) throw new Error('EXPLICIT_SOLANA_RUNWAY_RATES_REQUIRED')
    const uint = (v: string) => { if (!/^(0|[1-9]\d*)$/.test(v)) throw new Error('INVALID_SOLANA_RUNWAY_CONFIG'); return BigInt(v) }
    const roles = roleFeeBudgets(roleNames.map(name => ({ role: name, address: prepared.roles[name].signer.address,
      maxFeeLamports: prepared.roles[name].budget.maxFeeLamports, reserveLamports: prepared.roles[name].budget.minBalanceLamports,
      transactionsPerHour: uint(r.transactionsPerHour[name]) })))
    const runway = await readSolRunway({ rpc: prepared.rpc, roles, config: { launchMinutes: uint(r.launchMinutes), alertMinutes: uint(r.alertMinutes) } })
    console.log(JSON.stringify(runway, (_, v) => typeof v === 'bigint' ? v.toString() : v))
  }
  } catch (error) {
    console.error(JSON.stringify({ error: solanaServiceError(error) }))
    process.exitCode = 1
  }
}
