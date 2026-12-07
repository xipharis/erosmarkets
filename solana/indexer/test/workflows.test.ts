// CP11 workflow tests on a private Agave validator (EROS_NATIVE_VALIDATOR), with the indexer attached:
//  - `cp11_validator_scenario` (solana/tests/engine-tests/tests/parity.rs): the CP06 `halt_payout_chunks_claim_once`
//    scenario, plus the restart-and-replay workflow;
//  - `cp11_validator_dispute` (solana/tests/oracle-tests/tests/cp11.rs): the CP07 disputed resolution (watchdog
//    dispute left unanswered → void → stuck bond, the arbiter's late answer settled and skimmed).
// Each prints its results; these tests check them. Every expectation is derived by hand from the scenario
// script (solana/tests/scenarios/halt_payout_chunks_claim_once.json) and the protocol rules, never from indexer output.
//   EROS_CP11_VALIDATOR=1 node --import tsx --test test/workflows.test.ts   (needs `anchor build` and fetch_dex.sh)
import assert from 'node:assert/strict'
import { execFile } from 'node:child_process'
import { readFileSync, writeFileSync } from 'node:fs'
import { homedir } from 'node:os'
import { join } from 'node:path'
import { before, test } from 'node:test'
import { promisify } from 'node:util'
import type { OperationDefinitionNode } from 'graphql'
import { ROOT } from '../src/schema.ts'
import { createApi } from '../src/api.ts'
import { allQueries } from './support/queries.ts'
import { entities, evmFixture, merge, metaRow, nonEmptyRoots, shapeOf, storeFromEntities, storeFromTables, variablesFor } from './support/compat.ts'

type Row = Record<string, unknown>
type Tables = Record<string, Row[]>
const enabled = !!process.env.EROS_CP11_VALIDATOR
const scenario = JSON.parse(readFileSync(ROOT + 'solana/tests/scenarios/halt_payout_chunks_claim_once.json', 'utf8')) as {
  steps: ({ op: string } & Record<string, number>)[]
  expect: { step?: number; ret?: string; revert?: string }[]
}
let replay: { crash: { crashed: boolean; staged: number }; tables: Tables; replayTables: Tables }
let final: { segment: number; tables: Tables; graphql: Tables }
let lines: string[]
let dispute: { segment: number; tables: Tables; graphql: Tables } & Record<string, string | number>

before(async () => {
  if (!enabled) return
  const path = [join(homedir(), '.local/share/solana/install/active_release/bin'), join(homedir(), '.avm/bin'), process.env.PATH].join(':')
  const cargo = async (pkg: string, target: string, name: string) => (await promisify(execFile)('cargo', ['test', '-p', pkg, '--test', target, name, '--', '--ignored', '--exact', '--nocapture'], {
    cwd: ROOT + 'solana', env: { ...process.env, PATH: path, EROS_NATIVE_VALIDATOR: '1', CARGO_PROFILE_DEV_DEBUG: '0', CARGO_INCREMENTAL: '0' }, maxBuffer: 1 << 30, timeout: 3_600_000,
  })).stdout
  // EROS_CP11_SAVE_DIR keeps each journey's full stdout (per-step lines, all tables) for diagnosis.
  const keep = (name: string, out: string) => { if (process.env.EROS_CP11_SAVE_DIR) writeFileSync(join(process.env.EROS_CP11_SAVE_DIR, name), out); return out }
  const pick = (stdout: string, tag: string) => {
    const line = stdout.split('\n').find((l) => l.startsWith(`${tag}:`))
    assert.ok(line, `the validator run printed ${tag}`)
    return JSON.parse(line.slice(tag.length + 1))
  }
  // EROS_CP11_TRADING_LOG / EROS_CP11_DISPUTE_LOG re-check the saved stdout of an earlier real run instead.
  const saved = (name: string) => (process.env[name] ? readFileSync(process.env[name]!, 'utf8') : undefined)
  const trading = saved('EROS_CP11_TRADING_LOG') ?? keep('cp11-trading.log', await cargo('eros-engine-tests', 'parity', 'cp11_validator_scenario'))
  replay = pick(trading, 'CP11_REPLAY')
  final = pick(trading, 'CP11_FINAL')
  lines = pick(trading, 'CP11_LINES')
  dispute = pick(saved('EROS_CP11_DISPUTE_LOG') ?? keep('cp11-dispute.log', await cargo('eros-oracle-tests', 'cp11', 'cp11_validator_dispute')), 'CP11_DISPUTE')
}, { timeout: 7_200_000 })

const skip = enabled ? undefined : 'set EROS_CP11_VALIDATOR=1 (private Agave validator)'
const payload = (r: Row) => JSON.parse(String(r.payload)) as Record<string, string>
const kinds = (t: Tables, kind: string) => t.TradingEvent!.filter((r) => r.kind === kind).sort((a, b) => Number(a.block) - Number(b.block) || Number(a.logIndex) - Number(b.logIndex))

test('the validator run followed the script: every expected return and revert', { skip }, () => {
  for (const e of scenario.expect) {
    if (e.step === undefined) continue
    const line = lines.find((l) => l.startsWith(`R|${e.step}|`))
    assert.ok(line, `step ${e.step} ran`)
    assert.equal(line, e.ret !== undefined ? `R|${e.step}|ok|${e.ret}` : `R|${e.step}|revert|${e.revert}`, `step ${e.step}`)
  }
})

test('indexer_restart_and_replay_are_identical', { skip }, () => {
  // A separate indexer process SIGKILLed after durably staging 3 transactions mid-backfill, then a restarted indexer
  // run to completion; vs. a wiped database replayed from the deploy slot. Both finished at the same finalized slot
  // (the scenario's last transaction before its 7-day warp, which discards older validator history).
  assert.deepEqual(replay.crash, { crashed: true, staged: 3 })
  assert.ok(replay.tables.TradingEvent!.length > 0, 'the backfill indexed rows')
  assert.deepEqual(replay.tables, replay.replayTables)
})

test('indexer_projection_matches_scenario', { skip }, () => {
  // The GraphQL results: every entity read through the indexer's API (cp11-runner `graphql`), as CP11 states.
  const t = final.graphql
  assert.equal(final.segment, 1, 'one warp: the indexer continued on a second segment')
  // Deposits, in script order: who 100, 1, 2, 3 (steps 0, 3, 5, 7). Their owners identify the actors.
  const deposits = scenario.steps.filter((s) => s.op === 'deposit')
  const dep = kinds(t, 'Deposit')
  assert.deepEqual(dep.map((r) => payload(r).atoms), deposits.map((s) => String(s.atoms)))
  const owner = new Map(deposits.map((s, i) => [s.who, String(dep[i]!.owner)]))
  assert.equal(new Set(owner.values()).size, 4)
  const vault = String(dep[0]!.source)
  assert.ok(dep.every((r) => r.engine === '' && r.source === vault), 'vault rows: engine "", source the collateral vault')
  // Allocations: reserve 1 for who 100 only; atoms as scripted.
  const allocations = scenario.steps.filter((s) => s.op === 'allocate')
  assert.deepEqual(kinds(t, 'Allocation').map((r) => [r.owner, payload(r).atoms, payload(r).reserve]),
    allocations.map((s) => [owner.get(s.who), String(s.atoms), s.reserve === 1]))
  const market = String(kinds(t, 'Allocation')[0]!.engine)
  // Trades: who 2's post-only ask and who 3's post-only bid rest (OrderPlaced); who 1's IOC fills who 2 (Fill only:
  // Book.sol emits OrderPlaced only for a resting order).
  const trader = (who: number) => t.TradingRegistration!.find((r) => r.owner === owner.get(who))?.trader
  const placed = kinds(t, 'OrderPlaced')
  assert.deepEqual(placed.map((r) => [r.trader, payload(r).tick, payload(r).size, r.engine]), [
    [trader(2), '540', '1000', market], [trader(3), '480', '500', market],
  ])
  const fills = kinds(t, 'Fill')
  assert.deepEqual(fills.map((r) => [r.maker, r.taker, payload(r).tick, payload(r).size, r.orderId]), [[trader(2), trader(1), '540', '1000', placed[0]!.orderId]])
  // Claims: exactly one payout per claimant (the second claims revert and leave no row), amounts as the script expects.
  const ret = (step: number) => scenario.expect.find((e) => e.step === step)!.ret!
  const paid = kinds(t, 'Paid')
  assert.deepEqual(paid.map((r) => [r.owner, payload(r).atoms]), [[owner.get(1), ret(50)], [owner.get(2), ret(51)], [owner.get(3), ret(52)], [owner.get(100), ret(59)]])
  // Token movements: the 4 deposits into the vault and the 4 claims out of it; nothing else.
  const transfers = [...t.CollateralTransfer!].sort((a, b) => Number(a.block) - Number(b.block) || Number(a.logIndex) - Number(b.logIndex))
  assert.deepEqual(transfers.map((r) => [r.from, r.to, String(BigInt(String(r.atoms)))]), [
    ...deposits.map((s) => [owner.get(s.who), vault, String(s.atoms)]),
    [vault, owner.get(1), ret(50)], [vault, owner.get(2), ret(51)], [vault, owner.get(3), ret(52)], [vault, owner.get(100), ret(59)],
  ])
  // Everything indexed is final, ordered by slot, with block times.
  for (const [name, rows] of Object.entries(t)) for (const r of rows) assert.equal(r.finalized, true, `${name} ${r.id} finalized`)
  const all = [...t.TradingEvent!].sort((a, b) => Number(a.block) - Number(b.block) || Number(a.logIndex) - Number(b.logIndex))
  for (let i = 1; i < all.length; i++) assert.ok(BigInt(String(all[i]!.timestamp)) >= BigInt(String(all[i - 1]!.timestamp)), 'timestamps follow slots')
})

test('indexer_projection_matches_scenario (CP07 disputed resolution)', { skip }, () => {
  // Worked out from tests/oracle-tests/tests/cp11.rs and the oracle's rules (oracle/src/ResolutionOracle.sol, ported):
  // halt at T moves a no-feed market None → L2Pending; the panel's L2_AUTO YES records a proposal (→ Proposed); the
  // team assertion is posted and funded by the treasury (asserter = treasury); the watchdog's dispute is funded from
  // WATCHDOG_FLOAT and posted by the treasury (disputer = treasury); nobody syncs it, so at the void deadline
  // void_market applies the venue first (Proposed → Disputed), then voids: → Voided → Final(INVALID=3, VOID_DEADLINE=3),
  // the team bond written off as stuck and the listing commitment released. Later the arbiter answers false; the venue
  // pays both bonds less the burned half to the treasury, which skims them.
  const t = dispute.graphql // the GraphQL results, as CP11 states
  const d = dispute as Record<string, string | number>
  const [teamBond, bond] = [String(d.teamBond), String(d.bond)]
  assert.equal(dispute.segment, 2, 'two warps (to T, to the void deadline): three scanner segments')
  const order = (rows: Row[]) => [...rows].sort((a, b) => Number(a.block) - Number(b.block) || Number(a.logIndex ?? 0) - Number(b.logIndex ?? 0) || String(a.id).localeCompare(String(b.id)))
  // Market state history.
  const history = order(t.Resolution!.filter((r) => r.market_id === d.marketId)).map((r) => `${r.fromName}->${r.toName}`)
  assert.deepEqual(history, ['None->L2Pending', 'L2Pending->Proposed', 'Proposed->Disputed', 'Disputed->Voided', 'Voided->Final'])
  const m = t.Market!.find((r) => r.id === d.marketId)!
  assert.deepEqual([m.state, m.finalOutcome, m.finalReason, m.voidReason, m.attempts, m.proposedOutcome, m.proposedPath],
    [10, 3, 3, 3, 1, 1, 2])
  // Resolution stages: the panel result, the proposal, the assertion and its dispute.
  const panel = t.PanelResult!.filter((r) => r.market_id === d.marketId)
  assert.deepEqual(panel.map((r) => [r.phase, String(r.labels), String(r.calibratedBps), r.routedToName, r.evidenceURI]),
    [[2, '1,1,1', '9500,9500,9500', 'Proposed', 'ipfs://bafy-evidence']])
  const proposals = t.Proposal!.filter((r) => r.market_id === d.marketId)
  assert.deepEqual(proposals.map((r) => [r.outcome, r.pathName, r.attempt, r.evidenceURI]), [[1, 'L2_AUTO', 0, 'ipfs://bafy-evidence']])
  const a = t.Assertion!.find((r) => r.id === d.assertionId)!
  assert.ok(a, 'the assertion is indexed')
  assert.deepEqual([a.market_id, a.outcome, a.path, String(BigInt(String(a.bond))), a.asserterBase58, a.oov3AsserterBase58],
    [d.marketId, 1, 2, teamBond, d.treasury, d.treasury])
  assert.deepEqual([Boolean(a.disputed), a.disputerBase58, Boolean(a.settled), Boolean(a.truthful), a.bondRecipientBase58, Boolean(a.rejected)],
    [true, d.treasury, true, false, d.treasury, false])
  const disputes = t.Dispute!.filter((r) => r.id === d.assertionId)
  assert.deepEqual(disputes.map((r) => [r.market_id, r.disputerBase58, r.callerBase58, Boolean(r.viaTreasury), String(BigInt(String(r.treasuryBond))), Boolean(r.closed), Boolean(r.syncedByOracle)]),
    [[d.marketId, d.treasury, d.payer, true, teamBond, true, true]])
  assert.equal(m.assertion_id, d.assertionId)
  // Treasury ledger, in order: the listing's ASSERTION deposit and commitment, the team bond funded, the watchdog
  // float deposit and the dispute funded from it, the void (stuck bond, listing released), the dispute record
  // closed, then the skim of the venue's payout (2 bonds less the burned half). Rows within one transaction are
  // compared as a set (the void books two).
  const ledger = order(t.TreasuryLedger!)
  const row = (r: Row) => [r.kind, String(BigInt(String(r.amount))), r.ledger ?? null, r.market_id ?? null]
  const byTx = new Map<string, unknown[][]>()
  for (const r of ledger) byTx.set(String(r.txHash), [...(byTx.get(String(r.txHash)) ?? []), row(r)])
  const sorted = [...byTx.values()].map((rows) => rows.map((x) => JSON.stringify(x)).sort())
  const want = [
    [['Deposited', bond, 0, null]],
    [['ListingCommitted', bond, 0, d.marketId]],
    [['AssertionFunded', teamBond, 0, d.marketId]],
    [['Deposited', teamBond, 1, null]],
    [['DisputeFunded', teamBond, 1, d.marketId]],
    [['BondStuck', teamBond, 0, d.marketId], ['ListingReleased', bond, 0, d.marketId]],
    [['DisputeClosed', '0', 1, null]],
    [['Skimmed', String(2 * Number(teamBond) - Number(teamBond) / 2), null, null]],
  ].map((rows) => rows.map((x) => JSON.stringify(x)).sort())
  assert.deepEqual(sorted, want)
  assert.equal(ledger.find((r) => r.kind === 'Deposited')!.accountBase58, d.funder)
  assert.equal(ledger.find((r) => r.kind === 'DisputeClosed')!.assertionId, d.assertionId)
  // Everything indexed is final.
  for (const [name, rows] of Object.entries(t)) for (const r of rows) assert.equal(r.finalized, true, `${name} ${r.id} finalized`)
})

test('consumer_queries_match_evm_fixture_shapes', { skip }, async () => {
  // Every query the frontend and services send (extracted from source), run against the EVM indexer fixture (Envio's
  // real handlers over the recorded testnet events) and against the Solana indexer's rows from both validator runs.
  // Variables come from each dataset's own rows so that queries return data; both responses must have the same shape.
  const roots = new Set<string>(['_meta']); for (const e of entities) { roots.add(e.name); roots.add(`${e.name}_by_pk`) }
  const evm = evmFixture()
  const sol: Record<string, Row[]> = {}
  for (const t of [final.tables, dispute.tables]) for (const [k, v] of Object.entries(t)) sol[k] = [...(sol[k] ?? []), ...v]
  const maxBlock = (rows: Record<string, Row[]>) => Math.max(...Object.values(rows).flat().map((r) => Number(r.block ?? r.assertedBlock ?? 0)))
  const datasets = [
    { name: 'EVM fixture', chainId: evm.chainId, rows: evm.rows as Record<string, Row[]>, store: await storeFromEntities(evm.rows, metaRow(evm.chainId, evm.afterReplayBlock)) },
    { name: 'Solana validator', chainId: 1, rows: sol, store: await storeFromTables(sol, metaRow(1, maxBlock(sol))) },
  ]
  const picks = datasets.map(({ chainId, rows }) => {
    const reg = rows.TradingRegistration?.[0]
    const engineRow = rows.TradingEvent?.find((r) => r.engine && r.kind === 'OrderPlaced') ?? rows.TradingEvent?.find((r) => r.engine)
    const vaultRow = rows.TradingEvent?.find((r) => r.engine === '' && r.owner === reg?.owner)
    const market = rows.Market?.find((m) => rows.Assertion?.some((a) => a.market_id === m.id)) ?? rows.Market?.[0]
    return {
      chain: chainId, chainId, id: market?.id, market: market?.id, now: '99999999999', from: 0, to: 2_147_483_647, block: 2_147_483_647,
      engine: engineRow?.engine, owner: reg?.owner, trader: reg ? String(BigInt(String(reg.trader))) : '0', vault: vaultRow?.source ?? 'x',
      token: rows.CollateralTransfer?.[0]?.token ?? 'x',
      ids: [...new Set((rows.TradingEvent ?? []).filter((r) => r.orderId !== null && r.orderId !== undefined).map((r) => String(BigInt(String(r.orderId)))))],
    }
  })
  const queries = allQueries(roots)
  assert.ok(queries.length >= 16, `extracted ${queries.length} consumer queries`)
  const coverage: Record<string, [string[], string[]]> = {}
  for (const qy of queries) {
    const op = qy.document.definitions.find((d): d is OperationDefinitionNode => d.kind === 'OperationDefinition')!
    const results: Row[] = []
    for (const [i, d] of datasets.entries()) {
      const r = await createApi(d.store, entities).execute(qy.text, variablesFor(op, picks[i]!))
      assert.equal(r.errors?.length ?? 0, 0, `${qy.name} on ${d.name}: ${r.errors?.map((e) => e.message).join('; ')}`)
      results.push(JSON.parse(JSON.stringify(r.data)) as Row)
    }
    assert.doesNotThrow(() => merge(shapeOf(results[0]), shapeOf(results[1]), qy.name), `${qy.name}: same shape`)
    coverage[qy.name] = [nonEmptyRoots(results[0]!), nonEmptyRoots(results[1]!)]
  }
  // The comparison is only meaningful where both sides returned rows. Which roots are empty is worked out by hand from
  // the datasets: every market in both is Final (LIVE_MARKETS and KEEPER_DUE select non-Final markets), every assertion
  // is settled (OPEN_ASSERTIONS), no report failed (FAILED_REPORTS); the EVM fixture (the recorded oracle scenario plus
  // trading.test.ts's order lifecycle) has no vault rows or collateral transfers (history.ts's vault query). Any other
  // empty root, or rows where none are expected, fails.
  const empty = (side: 0 | 1) => Object.entries(coverage).flatMap(([name, sides]) => {
    const op = queries.find((x) => x.name === name)!.document.definitions.find((d): d is OperationDefinitionNode => d.kind === 'OperationDefinition')!
    const asked = op.selectionSet.selections.flatMap((x) => (x.kind === 'Field' ? [x.alias?.value ?? x.name.value] : []))
    return asked.filter((root) => !sides[side].includes(root)).map((root) => `${name}.${root}`)
  }).sort()
  const bothEmpty = ['oracle-sdk:FAILED_REPORTS.ReportAttempt', 'oracle-sdk:KEEPER_DUE.Market', 'oracle-sdk:LIVE_MARKETS.Market', 'oracle-sdk:OPEN_ASSERTIONS.Assertion']
  const vaultHistory = queries.find((x) => x.source === 'frontend/src/lib/history.ts' && /CollateralTransfer/.test(x.text))!.name
  assert.deepEqual(empty(0), [...bothEmpty, `${vaultHistory}.CollateralTransfer`, `${vaultHistory}.TradingEvent`].sort(), 'EVM fixture: empty roots')
  assert.deepEqual(empty(1), bothEmpty, 'Solana validator: empty roots')
  for (const d of datasets) await d.store.close()
})
