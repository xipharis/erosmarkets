import { expect, test } from 'bun:test'
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { spawnSync } from 'node:child_process'

test('feedspec_solana_cli_retains_the_evm_canonical_spec_hash', () => {
  const dir = mkdtempSync(join(tmpdir(), 'eros-cp09-feedspec-'))
  try {
    const vector = JSON.parse(readFileSync(new URL('../../../vectors/spechash.json', import.meta.url), 'utf8')).vectors[0]
    const input = join(dir, 'feed.json')
    writeFileSync(input, JSON.stringify(vector.spec))
    const run = spawnSync(process.execPath, [new URL('../src/cli.ts', import.meta.url).pathname, 'solana-hash', '--input', input], { encoding: 'utf8' })
    expect(run.status, run.stderr).toBe(0)
    const result = JSON.parse(run.stdout)
    expect(result.chain).toBe('solana')
    expect(result.specHash).toBe(vector.specHash)
    expect(result.encoding).toBe('abi.encode(FeedSpec)')
  } finally { rmSync(dir, { recursive: true, force: true }) }
})
