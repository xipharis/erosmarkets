import { lstatSync, mkdirSync, readFileSync, realpathSync } from 'node:fs'
import { join, sep } from 'node:path'
import { fileURLToPath } from 'node:url'
import { address, createSolanaRpc } from '@solana/kit'
import { assertLocalSolanaWrites, createSolanaChain } from '@eros/chain/solana'
import { ProgramEventScanner, readSolanaRoleSigner, SolanaTxJournal, SolanaTxService, type SolanaFeeBudget } from '@eros/solana-tx'
import { parseSolanaManifest, verifySolanaManifest, type ManifestTrust } from '@eros/solana-clients/manifest'
import { SolanaRegistry, oracleProgram } from './solana-registry.js'
import { serviceLock } from './solana-lock.js'

export type SolanaServiceConfig = { role: string; rpcUrl: string; manifestFile: string; trustFile: string; stateDir: string;
  keypair: string; signerAddress?: string; budget: Record<keyof SolanaFeeBudget, string>; pollMs: number }

export async function serviceSigner(options: Parameters<typeof readSolanaRoleSigner>[0]) {
  const root = realpathSync(fileURLToPath(new URL('../../../../', import.meta.url)))
  if (realpathSync(options.path).startsWith(root + sep)) throw new Error('Solana role keypairs must be outside the repository')
  return readSolanaRoleSigner(options)
}

/** Explicit Solana-only configuration; never reads RPC_URL or EVM private-key environment variables. */
export async function openSolanaService(role: string, path = process.env.SOLANA_SERVICE_CONFIG) {
  if (!path) throw new Error('SOLANA_SERVICE_CONFIG is required')
  const config = JSON.parse(readFileSync(path, 'utf8')) as SolanaServiceConfig
  if (config.role !== role || !Number.isSafeInteger(config.pollMs) || config.pollMs <= 0) throw new Error('Solana service role or poll interval mismatch')
  const manifest = parseSolanaManifest(JSON.parse(readFileSync(config.manifestFile, 'utf8')))
  const trusted = JSON.parse(readFileSync(config.trustFile, 'utf8')) as ManifestTrust
  const rpc = createSolanaRpc(config.rpcUrl)
  if (await rpc.getGenesisHash().send() !== manifest.genesisHash) throw new Error('Solana genesis mismatch')
  assertLocalSolanaWrites(config.rpcUrl, manifest.genesisHash)
  await verifySolanaManifest(manifest, { rpc, trusted })
  if (manifest.programs.oracle.address !== oracleProgram) throw new Error('Solana service program does not match generated clients')
  const signer = await serviceSigner({ path: config.keypair, role, ...(config.signerAddress ? { expectedAddress: address(config.signerAddress) } : {}) })
  const chain = createSolanaChain({ rpcUrl: config.rpcUrl, signer, commitment: 'finalized' })
  const fields: (keyof SolanaFeeBudget)[] = ['computeUnitMarginBps', 'maxPriorityFeeMicroLamports', 'maxFeeLamports', 'totalFeeLamports', 'maxTransactions', 'minBalanceLamports']
  if (!config.budget || Object.keys(config.budget).length !== fields.length) throw new Error('Every Solana fee budget field is required')
  const budget = Object.fromEntries(fields.map(key => {
    const value = config.budget[key]
    if (typeof value !== 'string' || !/^(0|[1-9]\d*)$/.test(value)) throw new Error('Solana fee budgets must be explicit unsigned integers')
    return [key, BigInt(value)]
  })) as SolanaFeeBudget
  const dir = join(config.stateDir, role)
  mkdirSync(dir, { recursive: true, mode: 0o700 })
  const stat = lstatSync(dir)
  if (!stat.isDirectory() || stat.isSymbolicLink() || (stat.mode & 0o077) !== 0 || stat.uid !== process.getuid?.()) throw new Error('Unsafe Solana service directory')
  const unlock = serviceLock(join(dir, 'service-lock.sqlite'))
  let journal: SolanaTxJournal | undefined
  try {
    journal = new SolanaTxJournal({ path: join(dir, 'transactions.sqlite'), identity: { genesisHash: manifest.genesisHash, role, payer: signer.address }, budget })
    const tx = new SolanaTxService({ chain, rpc, signer, journal })
    const registry = new SolanaRegistry(chain, rpc)
    const scope = `${manifest.genesisHash}:${role}:${signer.address}:${oracleProgram}`
    const scanner = new ProgramEventScanner({ rpc, chain, journal, programAddress: oracleProgram, consumer: role, startSlot: BigInt(manifest.programs.oracle.deploySlot) })
    const lookupTables = Object.fromEntries(manifest.addressLookupTables.map(table => [table.address, table.addresses.map(address)]))
    const stop = new AbortController()
    const abort = () => stop.abort()
    process.on('SIGINT', abort); process.on('SIGTERM', abort)
    return { config, manifest, rpc, signer, chain, journal, tx, registry, scope, scanner, dir, lookupTables, stop,
      close() { process.off('SIGINT', abort); process.off('SIGTERM', abort); journal!.close(); unlock() } }
  } catch (error) { journal?.close(); unlock(); throw error }
}
