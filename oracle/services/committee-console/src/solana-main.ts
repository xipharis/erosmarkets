import { solanaServiceError } from '@eros/chain/solana'
import { readFileSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { address } from '@solana/kit'
import type { Hex } from 'viem'
import { openSolanaService, serviceSigner } from '../../local-integration/src/solana-runtime.js'
import { bytesToHex, marketBytes, oracleProgram } from '../../local-integration/src/solana-registry.js'
import { buildCase } from './backend/case.js'
import { EvidenceStore } from './backend/store.js'
import { solanaCaseChain } from './backend/solana-chain.js'
import { proposalFromCase } from './sign/bundle.js'
import { setTimeout as sleep } from 'node:timers/promises'
import { collectSolanaBundle, parseSolanaBundle, signSolanaBundle, submitSolanaBundle, type SolanaBundle } from './sign/solana.js'
import { awaitSubmission } from './sign/await-submission.js'

async function main() {
  const [command, marketOrFile] = process.argv.slice(2)
  const json = (value: unknown) => JSON.stringify(value, (_key, item) => typeof item === 'bigint' ? item.toString() : item, 2) + '\n'
  if (!['case', 'new', 'sign', 'submit'].includes(command ?? '') || !marketOrFile) throw new Error('Usage: solana-main.ts case MARKET_ID | new PROPOSAL_JSON | sign BUNDLE_JSON | submit BUNDLE_JSON')
  const service = await openSolanaService('committee-console')
  try {
    const chain = solanaCaseChain(service.registry, service.scanner, { path: join(service.dir, 'events.json'), scope: service.scope })
    const evidence = new EvidenceStore(process.env.SNAPSHOT_DIR ?? join(service.dir, 'snapshots'))
    if (command === 'case') { marketBytes(marketOrFile as Hex); console.log(json(await buildCase(marketOrFile as Hex, chain, evidence))) }
    else if (command === 'new') {
      const input = JSON.parse(readFileSync(marketOrFile, 'utf8'))
      marketBytes(input.marketId)
      const proposal = proposalFromCase(await buildCase(input.marketId, chain, evidence), { ...input, now: await chain.now() })
      const bundle: SolanaBundle = { version: 1, chain: 'solana', genesisHash: service.manifest.genesisHash, program: oracleProgram,
        clusterTag: bytesToHex((await service.registry.config()).clusterTag), proposal, evidenceURI: input.evidenceURI, signatures: [] }
      console.log(json(bundle))
    } else {
      const bundle = parseSolanaBundle(readFileSync(marketOrFile, 'utf8'))
      if (command === 'sign') {
        await collectSolanaBundle(bundle, service.registry, service.manifest.genesisHash)
        const config = JSON.parse(readFileSync(process.env.SOLANA_SERVICE_CONFIG!, 'utf8'))
        const key = address(config.committeeAddress)
        const trust = await service.registry.trustSet(bundle.proposal.trustSetId)
        const index = trust.cfg.committee.indexOf(key)
        if (index < 0 || (trust.memberRevoked & (1 << index)) !== 0) throw new Error('Configured signer is not an unrevoked committee member')
        const member = await serviceSigner({ path: config.committeeKeypair, role: 'committee-member', expectedAddress: key })
        if (member.address === service.signer.address) throw new Error('Committee member and relayer keys must have separate roles')
        const signed = await signSolanaBundle(bundle, member)
        writeFileSync(marketOrFile, json(signed), { mode: 0o600 })
        console.log(json({ signer: member.address, signatures: signed.signatures.length }))
      } else {
        const { record, pending, exitCode } = await awaitSubmission(() => submitSolanaBundle(bundle, { ...service, genesisHash: service.manifest.genesisHash }),
          { waitMs: 120_000, everyMs: 5_000, sleep, now: Date.now })
        console.log(json({ signature: record.signature, status: record.status, outcome: record.outcome,
          ...(pending ? { pending: 'not finalized yet: run submit again with the same bundle to finish (nothing is resent)' } : {}) }))
        process.exitCode = exitCode
      }
    }
  } finally { service.close() }
}

await main().catch(error => { console.error(solanaServiceError(error)); process.exitCode = 1 })
