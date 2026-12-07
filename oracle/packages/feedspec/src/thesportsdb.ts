import type { Evaluation, FeedSpec, JNode } from './index'

/**
 * TheSportsDB NFL adapter (CP14 devnet market, owner decision 2026-12-06: free data source with the current season).
 * Reads `lookupevent.php` on the public free key `123` (not a secret, so authRef is zero) and resolves "team X wins".
 * Only the explicit `erosTsdb.*` virtual paths reach this adapter. Every identity field, the kickoff, both totals and
 * the per-quarter breakdown must agree; anything else is NOT_READY (still playing, postponed, breakdown not yet
 * published) or ERROR (contradiction), never an outcome.
 */
export const TSDB_HOST = 'www.thesportsdb.com'
export const TSDB_FREE_KEY = '123'
export const TSDB_NFL_LEAGUE = 4391
export const TSDB_RULE_SCHEMA = 'tsdb-nfl-v1' as const

export type TsdbBinding = {
  version: 1; eventId: number; leagueId: number; season: string; kickoff: number
  homeTeamId: number; awayTeamId: number; predicate: { kind: 'winner'; team: number }
}
type Facts = { scores: [number, number]; winner: number | null }

class Invalid extends Error {}
const fail = (code: string): never => { throw new Invalid(code) }
const positive = (v: unknown): v is number => Number.isSafeInteger(v) && Number(v) > 0
const ZERO32 = '0x' + '00'.repeat(32)
const pending = (code = 'TSDB_NOT_FINAL'): Evaluation => ({ status: 'NOT_READY', code, valueLexeme: '' })
const f = (node: JNode | undefined, key: string): JNode | undefined => node?.k === 'obj' ? node.v.get(key) : undefined
const text = (node: JNode | undefined): string => node?.k === 'str' ? node.v : fail('TSDB_FIELD_INVALID')
/** TheSportsDB sends ids and scores as decimal strings. A JSON number, sign, leading zero or fraction is refused. */
const id = (node: JNode | undefined): number => {
  const s = text(node)
  if (!/^[1-9][0-9]{0,14}$/.test(s)) return fail('TSDB_FIELD_INVALID')
  return Number(s)
}
const points = (s: string): number => /^(0|[1-9][0-9]{0,3})$/.test(s) ? Number(s) : fail('TSDB_SCORE_INVALID')
/** `strTimestamp` is UTC without a zone suffix, e.g. 2026-12-26T01:15:00. */
const utc = (node: JNode | undefined): number => {
  const s = text(node)
  if (!/^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d$/.test(s)) return fail('TSDB_DATE_INVALID')
  const n = Date.parse(s + 'Z') / 1000
  return positive(n) ? n : fail('TSDB_DATE_INVALID')
}

export function tsdbTarget(b: TsdbBinding): string {
  if (b.version !== 1 || !positive(b.eventId) || b.leagueId !== TSDB_NFL_LEAGUE || !/^\d{4}$/.test(b.season)
    || !positive(b.kickoff) || !positive(b.homeTeamId) || !positive(b.awayTeamId) || b.homeTeamId === b.awayTeamId)
    return fail('TSDB_BINDING_INVALID')
  const p = b.predicate
  if (p?.kind !== 'winner' || (p.team !== b.homeTeamId && p.team !== b.awayTeamId)) return fail('TSDB_PREDICATE_UNSUPPORTED')
  return JSON.stringify([TSDB_RULE_SCHEMA, b.eventId, b.leagueId, b.season, b.kickoff, [b.homeTeamId, b.awayTeamId], ['winner', p.team]])
}

export function tsdbFeed(b: TsdbBinding): FeedSpec {
  const target = tsdbTarget(b)
  // Game end is roughly kickoff + 3.5 h; the 2 h buffer lets the free feed (5–10 min delayed) publish the final
  // and its quarter breakdown, and the 6 h L1 timeout covers a late or corrected box score.
  return { urlTemplate: `https://${TSDB_HOST}/api/v1/json/${TSDB_FREE_KEY}/lookupevent.php?id={id}`, urlParam: String(b.eventId),
    authRef: ZERO32, finalPath: 'erosTsdb.status', finalValue: 'FINAL_V1', valuePath: 'erosTsdb.predicate', valueType: 0,
    decimals: 0, op: 0, target, bufferSecs: 7200, l1TimeoutSecs: 21600 }
}

function bindingOf(spec: FeedSpec): TsdbBinding {
  let a: unknown
  try { a = JSON.parse(spec.target) } catch { return fail('TSDB_SPEC_INVALID') }
  if (!Array.isArray(a) || a.length !== 7 || a[0] !== TSDB_RULE_SCHEMA || !Array.isArray(a[5]) || !Array.isArray(a[6])) return fail('TSDB_SPEC_INVALID')
  const b: TsdbBinding = { version: 1, eventId: a[1], leagueId: a[2], season: a[3], kickoff: a[4],
    homeTeamId: a[5][0], awayTeamId: a[5][1], predicate: { kind: a[6][0], team: a[6][1] } }
  const expected = tsdbFeed(b)
  if (Object.keys(expected).some(k => expected[k as keyof FeedSpec] !== spec[k as keyof FeedSpec])) return fail('TSDB_SPEC_INVALID')
  return b
}

const QUARTERS = /^ (.+?) Quarter 1:<br>(.*?)<br>Quarter 2<br>(.*?)<br>Quarter 3<br>(.*?)<br>Quarter 4<br>(.*?)<br>Overtime<br>(.*?)$/s

/** Per-quarter points from `strResult`, home column first; null while the breakdown is still blank. */
function breakdown(node: JNode | undefined, homeName: string): [number, number][] | null {
  if (node === undefined || node.k === 'null') return null
  const s = text(node)
  if (s.trim() === '') return null
  const m = QUARTERS.exec(s)
  if (!m || m[1] !== homeName) return fail('TSDB_PERIODS_INVALID')
  const cells = m.slice(2).map(c => c.trim())
  if (cells.every(c => c === '')) return null
  return cells.flatMap((c, i) => {
    if (i === 4 && c === '') return [] // no overtime played
    const pair = /^(\S+) (\S+)$/.exec(c)
    if (!pair) return fail('TSDB_PERIODS_INVALID')
    return [[points(pair[1]), points(pair[2])] as [number, number]]
  })
}

function normalize(b: TsdbBinding, root: JNode): Facts | Evaluation {
  const events = f(root, 'events')
  if (events?.k !== 'arr' || events.v.length !== 1) return fail('TSDB_RESULT_COUNT')
  const e = events.v[0]
  if (id(f(e, 'idEvent')) !== b.eventId || id(f(e, 'idLeague')) !== b.leagueId || text(f(e, 'strSeason')) !== b.season
    || id(f(e, 'idHomeTeam')) !== b.homeTeamId || id(f(e, 'idAwayTeam')) !== b.awayTeamId) return fail('TSDB_IDENTITY_MISMATCH')
  if (utc(f(e, 'strTimestamp')) !== b.kickoff) return fail('TSDB_SCHEDULE_CHANGED')
  if (text(f(e, 'strPostponed')) !== 'no') return pending('TSDB_POSTPONED')
  // FT and AOT (after overtime) are the only final statuses; live, postponed, cancelled, abandoned and awarded
  // games stay NOT_READY so the market escalates instead of defaulting to an outcome.
  if (!['FT', 'AOT'].includes(text(f(e, 'strStatus')))) return pending()
  const periods = breakdown(f(e, 'strResult'), text(f(e, 'strHomeTeam')))
  if (periods === null) return pending('TSDB_BREAKDOWN_PENDING')
  const h = points(text(f(e, 'intHomeScore'))), a = points(text(f(e, 'intAwayScore')))
  const sum = periods.reduce((s, [x, y]) => [s[0] + x, s[1] + y], [0, 0])
  if (sum[0] !== h || sum[1] !== a) return fail('TSDB_SCORE_CONFLICT')
  return { scores: [h, a], winner: h > a ? b.homeTeamId : a > h ? b.awayTeamId : null }
}

export function evaluateTsdb(spec: FeedSpec, root: JNode): Evaluation {
  try {
    const b = bindingOf(spec)
    const facts = normalize(b, root)
    if ('status' in facts) return facts
    // Identity and normalized evidence go into consensus, never only the boolean.
    return { status: facts.winner === b.predicate.team ? 'YES' : 'NO', code: 'OK', valueLexeme: JSON.stringify([JSON.parse(spec.target), facts]) }
  } catch (e) { return { status: 'ERROR', code: e instanceof Invalid ? e.message : 'TSDB_SPEC_INVALID', valueLexeme: '' } }
}
