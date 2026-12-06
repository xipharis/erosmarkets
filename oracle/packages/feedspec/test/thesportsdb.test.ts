// TheSportsDB NFL adapter (CP14 devnet market). Expected outcomes come from the saved real responses and hand
// arithmetic, never from the adapter: event 2261427 (2025-12-25, Dallas Cowboys 30 at Washington Commanders 23,
// quarters 3/7, 7/17, 10/3, 3/3) and event 2475601 (2026-12-26 01:15 UTC, Los Angeles Rams at Seattle Seahawks,
// not started).
import { expect, test } from 'bun:test'
import { readFileSync } from 'node:fs'
import { join } from 'node:path'
import { BadFeed, buildUrl, evaluateResponse, validateSpec, type FeedSpec } from '../src'
import { tsdbFeed, tsdbTarget, type TsdbBinding } from '../src/thesportsdb'

const fixture = (name: string) => JSON.parse(readFileSync(join(import.meta.dir, 'fixtures', name), 'utf8'))
const finished = () => fixture('thesportsdb-2261427-ft.json')
const upcoming = () => fixture('thesportsdb-2475601-ns.json')
const WAS = 134937, DAL = 134934, SEA = 134949, LAR = 135907
// 2025-12-25T18:00:00Z and 2026-12-26T01:15:00Z.
const KICKOFF_2025 = 1_766_685_600, KICKOFF_2026 = 1_798_247_700
const past = (team: number): TsdbBinding => ({ version: 1, eventId: 2261427, leagueId: 4391, season: '2025',
  kickoff: KICKOFF_2025, homeTeamId: WAS, awayTeamId: DAL, predicate: { kind: 'winner', team } })
const christmas = (team: number): TsdbBinding => ({ version: 1, eventId: 2475601, leagueId: 4391, season: '2026',
  kickoff: KICKOFF_2026, homeTeamId: SEA, awayTeamId: LAR, predicate: { kind: 'winner', team } })
const evaluate = (body: unknown, spec: FeedSpec, status = 200) => {
  const raw = typeof body === 'string' ? body : JSON.stringify(body)
  return evaluateResponse(spec, status, raw, new TextEncoder().encode(raw).length)
}
const event = (r: any) => r.events[0]
const quarters = (home: number[], away: number[], ot?: [number, number]) =>
  ` Washington Commanders Quarter 1:<br>${home[0]} ${away[0]} <br>Quarter 2<br>${home[1]} ${away[1]} <br>Quarter 3<br>${home[2]} ${away[2]} <br>Quarter 4<br>${home[3]} ${away[3]} <br>Overtime<br>${ot ? `${ot[0]} ${ot[1]}` : ''} `

test('the real final resolves the away winner YES and the home team NO, with the scores as evidence', () => {
  const away = evaluate(finished(), tsdbFeed(past(DAL)))
  expect(away.status).toBe('YES')
  expect(JSON.parse(away.valueLexeme)).toEqual([JSON.parse(tsdbTarget(past(DAL))), { scores: [23, 30], winner: DAL }])
  expect(evaluate(finished(), tsdbFeed(past(WAS))).status).toBe('NO')
})

test('the real Christmas 2026 game (not started) never resolves', () => {
  for (const team of [SEA, LAR]) expect(evaluate(upcoming(), tsdbFeed(christmas(team))).status).toBe('NOT_READY')
})

test('a tie is NO for both teams', () => {
  for (const team of [WAS, DAL]) {
    const r = finished()
    Object.assign(event(r), { intHomeScore: '20', intAwayScore: '20', strResult: quarters([7, 3, 7, 3], [3, 7, 7, 3]) })
    const out = evaluate(r, tsdbFeed(past(team)))
    expect(out.status).toBe('NO')
    expect(JSON.parse(out.valueLexeme)[1]).toEqual({ scores: [20, 20], winner: null })
  }
})

test('an overtime final counts the overtime points (AOT and FT)', () => {
  for (const status of ['FT', 'AOT']) {
    const r = finished()
    // Regulation 20-20, overtime 6-0: home 26, away 20.
    Object.assign(event(r), { strStatus: status, intHomeScore: '26', intAwayScore: '20', strResult: quarters([7, 3, 7, 3], [3, 7, 7, 3], [6, 0]) })
    expect(evaluate(r, tsdbFeed(past(WAS))).status).toBe('YES')
    expect(evaluate(r, tsdbFeed(past(DAL))).status).toBe('NO')
  }
})

test('live, postponed, cancelled, abandoned and awarded games never resolve', () => {
  for (const status of ['NS', 'Q1', 'Q2', 'HT', 'Q3', 'Q4', 'OT', 'PST', 'CANC', 'ABD', 'AWD', 'SUSP', 'Match Finished', '', 'ft']) {
    const r = finished(); event(r).strStatus = status
    expect(evaluate(r, tsdbFeed(past(DAL))).status).toBe('NOT_READY')
  }
  const r = finished(); event(r).strPostponed = 'yes'
  expect(evaluate(r, tsdbFeed(past(DAL))).status).toBe('NOT_READY')
})

test('a final without its quarter breakdown waits instead of resolving', () => {
  for (const blank of [null, '', ' Washington Commanders Quarter 1:<br>  <br>Quarter 2<br>  <br>Quarter 3<br>  <br>Quarter 4<br>  <br>Overtime<br> ']) {
    const r = finished(); event(r).strResult = blank
    expect(evaluate(r, tsdbFeed(past(DAL))).status).toBe('NOT_READY')
  }
})

test('wrong event, league, season, teams or a moved kickoff produce no outcome', () => {
  for (const mutate of [
    (e: any) => e.idEvent = '2261428',
    (e: any) => e.idLeague = '4392',
    (e: any) => e.strSeason = '2024',
    (e: any) => e.idHomeTeam = String(DAL),
    (e: any) => e.idAwayTeam = String(WAS),
    (e: any) => e.strTimestamp = '2025-12-25T18:00:01',
    (e: any) => e.strTimestamp = '2025-12-26T18:00:00',
    (e: any) => e.strTimestamp = 'soon',
  ]) { const r = finished(); mutate(event(r)); expect(evaluate(r, tsdbFeed(past(DAL))).status).toBe('ERROR') }
})

test('missing, malformed or contradictory scores never become an outcome', () => {
  for (const mutate of [
    (e: any) => e.intHomeScore = null,
    (e: any) => e.intAwayScore = '',
    (e: any) => e.intHomeScore = '-1',
    (e: any) => e.intHomeScore = '23.0',
    (e: any) => e.intHomeScore = '023',
    (e: any) => e.intHomeScore = 23,
    (e: any) => e.intHomeScore = '24',
    (e: any) => e.strResult = quarters([3, 7, 10, 3], [7, 17, 3, 4]),
    (e: any) => e.strResult = quarters([3, 7, 10, 3], [7, 17, 3, 3], [0, 1]),
    (e: any) => e.strResult = ' Washington Commanders Quarter 1:<br>3 7 <br>Quarter 2<br>7 17 <br>Quarter 3<br>10 3 <br>Overtime<br> ',
    (e: any) => e.strResult = ' Washington Commanders Quarter 1:<br>3 x <br>Quarter 2<br>7 17 <br>Quarter 3<br>10 3 <br>Quarter 4<br>3 3 <br>Overtime<br> ',
  ]) { const r = finished(); mutate(event(r)); expect(evaluate(r, tsdbFeed(past(DAL))).status).toBe('ERROR') }
})

test('a response that is not exactly one event, or an HTTP failure, produces no outcome', () => {
  const two = finished(); two.events.push(event(finished()))
  for (const body of [{ events: [] }, { events: null }, {}, two, 'not json', []])
    expect(evaluate(body, tsdbFeed(past(DAL))).status).toBe('ERROR')
  expect(evaluate(finished(), tsdbFeed(past(DAL)), 429).status).toBe('ERROR')
})

test('a FeedSpec that differs from its binding in any field is refused', () => {
  const spec = tsdbFeed(past(DAL))
  for (const change of [
    { urlParam: '2261428' }, { urlTemplate: spec.urlTemplate.replace('/123/', '/3/') }, { finalValue: 'FINAL_V2' },
    { bufferSecs: 600 }, { l1TimeoutSecs: 3600 }, { authRef: '0x' + '11'.repeat(32) },
    { target: spec.target.replace(String(DAL), String(WAS)).replace(`"winner",${WAS}`, `"winner",${DAL}`).replace('2025', '2024') },
  ] as Partial<FeedSpec>[]) expect(evaluate(finished(), { ...spec, ...change }).status).toBe('ERROR')
})

test('bindings outside the adapter are refused', () => {
  for (const b of [
    { ...past(DAL), version: 2 }, { ...past(DAL), eventId: 0 }, { ...past(DAL), leagueId: 4392 }, { ...past(DAL), season: '25' },
    { ...past(DAL), kickoff: 0 }, { ...past(DAL), awayTeamId: WAS }, { ...past(DAL), predicate: { kind: 'winner', team: SEA } },
    { ...past(DAL), predicate: { kind: 'draw' } },
  ] as TsdbBinding[]) expect(() => tsdbFeed(b)).toThrow()
})

test('the Christmas spec builds the public free-key URL, needs no credential, and needs the widened devnet timing bounds', () => {
  const spec = tsdbFeed(christmas(SEA))
  expect(buildUrl(spec)).toBe('https://www.thesportsdb.com/api/v1/json/123/lookupevent.php?id=2475601')
  expect(spec.authRef).toBe('0x' + '00'.repeat(32))
  const host = 'www.thesportsdb.com'
  // Monad testnet globals (devnet globals v1): the 2 h buffer is above bufferMaxSecs 600.
  expect(validateSpec(spec, host, true, { bufferMinSecs: 60, bufferMaxSecs: 600, l1TimeoutMinSecs: 120, l1TimeoutMaxSecs: 3600 })).toBe(BadFeed.TIMING)
  // Devnet globals v2 (owner, 2026-12-06): buffer up to 7,200 s, L1 timeout up to 21,600 s.
  expect(validateSpec(spec, host, true, { bufferMinSecs: 60, bufferMaxSecs: 7200, l1TimeoutMinSecs: 120, l1TimeoutMaxSecs: 21600 })).toBe(BadFeed.OK)
})
