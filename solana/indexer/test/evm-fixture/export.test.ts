// CP11 "query compatibility": exports the EVM indexer fixture — every entity row the real Envio handlers
// (oracle/indexer/src) produce from the recorded testnet events (oracle/indexer/test/replay.ts simulateItems) and
// the trading lifecycle of oracle/indexer/test/trading.test.ts — to solana/indexer/test/fixtures/evm-indexer-rows.json.
// Runs under oracle/indexer's own vitest and Envio (the EVM tree is only read):
//   cd oracle/indexer && npx vitest run --root . --dir ../../solana/indexer/test/evm-fixture
import { writeFileSync } from 'node:fs'
import { createTestIndexer } from 'envio'
import { it } from 'vitest'
import { AFTER_REPLAY_BLOCK, fixtureAddress, simulateItems } from '../../../../oracle/indexer/test/replay'

const ENTITIES = ['TradingEvent', 'TradingRegistration', 'TradingOrderIdentity', 'Market', 'Resolution', 'Assertion', 'Proposal', 'PanelResult',
  'Dispute', 'TreasuryLedger', 'TrustSet', 'ReportAttempt', 'Category', 'SandboxRequest', 'Watchdog', 'CollateralTransfer'] as const

it('exports the EVM indexer fixture rows', async () => {
  const indexer = createTestIndexer()
  // trading.test.ts's order lifecycle, verbatim in its items.
  const engine = fixtureAddress('TradingEngine')
  const owner = '0x1111111111111111111111111111111111111111'
  const hash = `0x${'ab'.repeat(32)}`
  const base = { contract: 'TradingEngine', srcAddress: engine, block: { number: AFTER_REPLAY_BLOCK, timestamp: 1791111111, hash }, transaction: { hash, from: owner } }
  const trading = [
    { ...base, event: 'AccountRegistered', logIndex: 0, params: { owner, index: 6n } },
    { ...base, event: 'CashAllocated', logIndex: 1, params: { owner, atoms: 100000000n, cashQ: 100000000000000000000000000n } },
    { ...base, event: 'OrderPlaced', logIndex: 2, params: { id: 33554441n, trader: 7n, tick: 650n, size: 1000n, flags: 5n, expiryBlock: 0n } },
    { ...base, event: 'Fill', logIndex: 3, params: { makerOrder: 33554441n, maker: 7n, taker: 8n, tick: 650n, size: 400n, makerFeeQ: 123n, takerFeeQ: 456n } },
    { ...base, event: 'OrderCancelled', logIndex: 4, params: { id: 33554441n, size: 600n, reason: 0n } },
    { ...base, event: 'PairReduction', logIndex: 5, params: { target: 7n, partner: 8n, lots: 100n, tick: 650n, feeTargetQ: 31n, feePartnerQ: 37n } },
  ]
  await indexer.process({ chains: { 10143: { simulate: [...simulateItems(), ...trading] as never } } })
  const rows: Record<string, unknown[]> = {}
  for (const name of ENTITIES) rows[name] = await (indexer as unknown as Record<string, { getAll(): Promise<unknown[]> }>)[name]!.getAll()
  const out = { chainId: 10143, afterReplayBlock: AFTER_REPLAY_BLOCK, rows }
  writeFileSync(new URL('../fixtures/evm-indexer-rows.json', import.meta.url), JSON.stringify(out, (_, v) => (typeof v === 'bigint' ? `${v}n` : v), 1) + '\n')
}, 120_000)
