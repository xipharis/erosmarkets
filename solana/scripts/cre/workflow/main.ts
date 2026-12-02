import {
  bytesToHex, calculateAccountsHash, CronCapability, encodeForwarderReport,
  getNetwork, handler, prepareSolanaReportRequest, Runner, type Runtime,
  solanaAccountMeta, solanaAccountMetasToJson, solanaAddressToBytes,
  SolanaClient, SolanaTxStatus,
} from '@chainlink/cre-sdk'
import { z } from 'zod'

const configSchema = z.object({
  receiver: z.string(),
  payload: z.array(z.number().int().min(0).max(255)).length(114),
  accounts: z.array(z.object({ key: z.string(), writable: z.boolean() })),
})
type Config = z.infer<typeof configSchema>

function propose(runtime: Runtime<Config>) {
  const {receiver, payload, accounts} = runtime.config
  const metas = accounts.map(a => solanaAccountMeta(a.key, a.writable))
  const envelope = encodeForwarderReport({
    accountHash: calculateAccountsHash(metas),
    payload: Uint8Array.from(payload),
  })
  const report = runtime.report(prepareSolanaReportRequest(envelope)).result()
  const network = getNetwork({chainFamily: 'solana', chainSelectorName: 'solana-devnet', isTestnet: true})
  if (!network) throw new Error('Missing Solana devnet selector')
  const res = new SolanaClient(network.chainSelector.selector).writeReport(runtime, {
    receiver: bytesToHex(solanaAddressToBytes(receiver)), report,
    remainingAccounts: solanaAccountMetasToJson(metas),
    computeConfig: {computeLimit: 300000},
  }).result()
  if (res.txStatus !== SolanaTxStatus.SUCCESS) throw new Error(res.errorMessage || 'Solana write failed')
  if (!res.txSignature) throw new Error('Solana write returned no signature')
  return bytesToHex(res.txSignature)
}

export async function main() {
  const runner = await Runner.newRunner<Config>({configSchema})
  await runner.run(() => [handler(new CronCapability().trigger({schedule:'0 * * * * *'}), propose)])
}
main()
