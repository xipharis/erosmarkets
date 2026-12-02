import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { createSolanaRpc, address } from '@solana/kit'
import { createSolanaChain } from '@eros/chain/solana'
import { SolanaTxJournal, SolanaTxService } from '@eros/solana-tx'
import { keccak256, toBytes } from 'viem'
import { TEST_BUDGET } from '../../../../packages/solana-tx/test/fixture.js'
import { serviceSigner } from '../../local-integration/src/solana-runtime.js'
import { serviceLock } from '../../local-integration/src/solana-lock.js'
import { SolanaRegistry, bytesToHex, oracleProgram } from '../../local-integration/src/solana-registry.js'
import { SolanaPanelSubmissions } from '../src/solana-submissions.js'
import { solanaPanelInstructions } from '../src/solana-chain.js'

let input = ''; for await (const part of process.stdin) input += part.toString()
const { directory, rpcUrl, stage } = JSON.parse(input)
const fixture = JSON.parse(readFileSync(join(directory, 'fixture.json'), 'utf8'))
const unlock = serviceLock(join(directory, 'panel-lock.sqlite'))
const signer = await serviceSigner({ path: join(directory, 'payer.json'), role: 'panel-relayer', expectedAddress: address(fixture.payer) })
const attestor = await serviceSigner({ path: join(directory, 'attestor.json'), role: 'panel-attestor', expectedAddress: address(fixture.attestor) })
const rpc = createSolanaRpc(rpcUrl), genesisHash = await rpc.getGenesisHash().send()
const chain = createSolanaChain({ rpcUrl, signer, commitment: 'finalized' })
const journal = new SolanaTxJournal({ path: join(directory, 'panel-transactions.sqlite'), identity: { genesisHash, role: 'panel-runner-test', payer: signer.address }, budget: TEST_BUDGET, leaseMs: 1_000 })
const tx = new SolanaTxService({ rpc, chain, signer, journal }), registry = new SolanaRegistry(chain, rpc)
const submissions = new SolanaPanelSubmissions({ path: join(directory, 'panel-submissions.json'), scope: genesisHash, program: oracleProgram, journal, tx,
  now: () => registry.now(), instructions: (p, uri) => solanaPanelInstructions(registry, attestor, p, uri) })
const id = bytesToHex(Uint8Array.from(fixture.panel.id))
try {
  if (!submissions.read(id)) {
    const r = await registry.resolution(id), core = await registry.core(id), config = await registry.config()
    const uri = 'eros-snapshot:cp10-panel-real-validator', evidence = keccak256(toBytes('CP10 hand-authored evidence fixture'))
    submissions.prepare(`early:${r.earlyStartedAt}`, { id, phase: 1, evidenceHash: evidence, evidenceURI: uri, route: 'EarlyReview', outcomes: [], calibratedBps: [9500, 9500, 9500], scan: { flags: 0, findings: [] } } as never,
      { marketId: id, phase: 1, attempt: r.attempts, labels: [1, 1, 1], calibratedBps: [9500, 9500, 9500], evidenceHash: evidence,
        evidenceURIHash: keccak256(toBytes(uri)), gateHash: bytesToHex(core.gateHash), flags: 0, trustSetId: config.activeTrustSetId, deadline: await registry.now() + 3600n })
  }
  const deadline = Date.now() + 90_000
  while (stage !== 'prepared') {
    await submissions.resume(id)
    const current = submissions.read(id)!
    if (current.transactionStatus === stage) break
    if (Date.now() > deadline || (stage !== 'finalized' && current.transactionStatus === 'finalized')) throw new Error(`Did not observe journal stage ${stage}`)
    await new Promise(resolve => setTimeout(resolve, 100))
  }
  console.log(JSON.stringify({ stage, complete: submissions.read(id)!.result.confirmed ?? false, signature: submissions.read(id)!.result.signature }))
  // The controller SIGKILLs each stage, exercising the same stale-PID lock recovery as the service launcher.
  await new Promise(() => setInterval(() => {}, 1000))
} finally { journal.close(); unlock() }
