#!/usr/bin/env bun
// oracle-cli: Solana signing, claim rendering and oracle reads.
import { parseArgs } from 'node:util'

const USAGE = `usage: oracle-cli solana-sign --input <digest-payload.json> --keypair <keypair.json>
usage: oracle-cli solana-claim --input <claim.json>
usage: oracle-cli solana-read --input <public-manifest.solana.json> --rpc <url> [--market-id <hex>]

  solana-sign accepts purpose panel/reviewed/observation, programAddress, clusterTag and canonical
  Borsh payload hex. It writes a public signature and precompile instruction; the key stays local.
  solana-read reads oracle configuration, or the selected market's resolution, through @eros/chain.`

async function main(argv: string[]): Promise<number> {
  const { positionals, values } = parseArgs({
    args: argv,
    allowPositionals: true,
    options: {
      input: { type: 'string' },
      keypair: { type: 'string' },
      rpc: { type: 'string' },
      'market-id': { type: 'string' },
      help: { type: 'boolean', short: 'h' },
    },
  })
  const command = positionals[0]
  if (values.help || !['solana-sign', 'solana-claim', 'solana-read'].includes(command) || !values.input) {
    console.error(USAGE)
    return values.help ? 0 : 2
  }
  const { solanaCommand } = await import('./solana')
  return solanaCommand(command, { input: values.input, keypair: values.keypair, rpc: values.rpc, marketId: values['market-id'] })
}

if (import.meta.main) process.exit(await main(Bun.argv.slice(2)))
