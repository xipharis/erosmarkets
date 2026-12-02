#!/usr/bin/env bun
import { readFileSync } from 'node:fs'
import { parseArgs } from 'node:util'
import { encodeFeedSpec, specHash } from './hash'
import type { FeedSpec } from './index'

if (import.meta.main) {
  try {
    const { positionals, values } = parseArgs({ args: Bun.argv.slice(2), allowPositionals: true,
      options: { input: { type: 'string' }, help: { type: 'boolean', short: 'h' } } })
    if (values.help || positionals.length !== 1 || positionals[0] !== 'solana-hash' || !values.input) {
      console.error('usage: feedspec solana-hash --input <feed.json>')
      process.exit(values.help ? 0 : 2)
    }
    const spec = JSON.parse(readFileSync(values.input, 'utf8')) as FeedSpec
    console.log(JSON.stringify({ chain: 'solana', encoding: 'abi.encode(FeedSpec)', specHash: specHash(spec), data: encodeFeedSpec(spec) }))
  } catch (error) {
    console.error(`feedspec: ${error instanceof Error ? error.message : String(error)}`)
    process.exit(1)
  }
}
