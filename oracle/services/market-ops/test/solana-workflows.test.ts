import { test } from 'bun:test'
import assert from 'node:assert/strict'
import { execFile } from 'node:child_process'
import { promisify } from 'node:util'
import { fileURLToPath } from 'node:url'
import { dirname } from 'node:path'

// Written before the service adapter. The fixture deploys the unchanged SBF
// programs, advances the actual validator Clock through the listing's deadlines,
// and runs shipped service code in fresh processes at every stage.
test('keeper_drives_market_to_claims_and_maker_repairs_stress_on_validator', async () => {
  const root = fileURLToPath(new URL('../../../../', import.meta.url))
  const runner = fileURLToPath(new URL('./solana-validator-runner.ts', import.meta.url))
  const rustc = (await promisify(execFile)('rustup', ['which', '--toolchain', '1.96.0', 'rustc'])).stdout.trim()
  const { stdout } = await promisify(execFile)(dirname(rustc) + '/cargo', ['test', '--manifest-path', 'solana/Cargo.toml',
    '-p', 'eros-oracle-tests', '--test', 'cp10_market_ops', '--', '--ignored', '--exact',
    'keeper_drives_market_and_maker_repairs_stress', '--nocapture'], {
    cwd: root, env: { ...process.env, RUSTC: rustc, RUSTDOC: dirname(rustc) + '/rustdoc',
      EROS_NATIVE_VALIDATOR: '1', EROS_CP10_RUNNER: runner, CARGO_PROFILE_DEV_DEBUG: '0' },
    maxBuffer: 20 * 1024 * 1024, timeout: 1_200_000,
  })
  const line = stdout.split('\n').find(value => value.startsWith('CP10_MARKET_OPS_RESULT:'))
  assert.ok(line, 'real validator fixture reports its public results')
  const result = JSON.parse(line.slice('CP10_MARKET_OPS_RESULT:'.length))
  assert.equal(result.claimsEnabled, true)
  assert.equal(result.finalOutcome, 3) // Oracle timeout → INVALID; unchanged fallback rule.
  assert.equal(result.makerStress, process.env.EROS_CP10_MARKET_OPS_FOCUS !== 'keeper')
  if (result.makerStress) assert.equal(result.staleMakerOrders, 0)
  assert.ok(result.rpcFaults > 0)
  assert.ok(result.finalizedTransactions > 0)
}, 1_200_000)
