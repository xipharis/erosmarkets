// CP12: the resolution oracle's read-only views (EVM ResolutionOracle.bondFor / livenessFor / renderClaim), which on
// Solana are SDK functions over account state (MAPPING.md). Ported from solana/crates/eros-oracle-core (bond.rs,
// claim.rs, host.rs) and the eros-oracle program's `_assert` / `render_claim`; checked against oracle/vectors
// (bond.json, claim.json) and hand-derived cases. Hand-written (not generated).
import type { MarketVenueConfig, Resolution } from './oracle/index.js';

const U128_MAX = (1n << 128n) - 1n;
const ATOMS_PER_LOT = 1000n, BPS = 10_000n;
const PATH = { NONE: 0, L1: 1, L2_AUTO: 2, REVIEWED: 3, PERMISSIONLESS: 4 } as const;

/** `bond`: max(minBond, venueMinimumBond, ceil(oiLots × 1000 × bondBps / 10 000)). Throws on u128 overflow (the program
 * refuses it; EVM reverts on the checked multiply). */
export function bond(oiLots: bigint, minBond: bigint, bondBps: number, venueMinimumBond: bigint): bigint {
  if (oiLots < 0n || minBond < 0n || venueMinimumBond < 0n || !Number.isInteger(bondBps) || bondBps < 0 || bondBps > 0xffff) throw new RangeError('Invalid bond input');
  const num = oiLots * ATOMS_PER_LOT * BigInt(bondBps);
  if (oiLots * ATOMS_PER_LOT > U128_MAX || num > U128_MAX) throw new RangeError('Bond overflows');
  const b = (num + BPS - 1n) / BPS;
  return [b, minBond, venueMinimumBond].reduce((m, x) => (x > m ? x : m));
}

/** `bondFor(id)`: 0 for an unknown market (no trust set), else the bond for the halted open interest. */
export function bondFor(r: Pick<Resolution, 'trustSetId' | 'oiHaltLots'>, uma: Pick<MarketVenueConfig, 'minBond' | 'bondBps'>, venueMinimumBond: bigint): bigint {
  if (r.trustSetId === 0) return 0n;
  return bond(r.oiHaltLots, uma.minBond, uma.bondBps, venueMinimumBond);
}

/** Fresh: not revoked, has sent a heartbeat, not in the future, at most `maxAge` old. */
export function isWatchdogFresh(now: bigint, last: bigint, maxAge: number, revoked: boolean): boolean {
  if (revoked || last === 0n || last > now) return false;
  return now - last <= BigInt(maxAge);
}

/** `BondMath.liveness`: L1 / L2_AUTO fall back to the reviewed liveness when the watchdog is not fresh. */
export function liveness(path: number, uma: Pick<MarketVenueConfig, 'livenessL1' | 'livenessAuto' | 'livenessReviewed'>, watchdogFresh: boolean): bigint {
  if (path === PATH.NONE) throw new Error('No resolution path');
  if (path === PATH.L1 && watchdogFresh) return uma.livenessL1;
  if (path === PATH.L2_AUTO && watchdogFresh) return uma.livenessAuto;
  return uma.livenessReviewed;
}

/** `livenessFor(id)`: with no proposal recorded, the reviewed liveness every later proposal gets. */
export function livenessFor(r: Pick<Resolution, 'proposed' | 'path'>, uma: Pick<MarketVenueConfig, 'livenessL1' | 'livenessAuto' | 'livenessReviewed'>, watchdogFresh: boolean): bigint {
  return r.proposed === 0 ? uma.livenessReviewed : liveness(r.path, uma, watchdogFresh);
}

// ---------- claim rendering (ClaimRenderer) ----------
const enc = new TextEncoder();
const TOKENS = ['{{MARKET_ID}}', '{{CHAIN_ID}}', '{{ORACLE}}', '{{QUESTION}}', '{{RULES}}', '{{TAU_UTC}}', '{{TAU_UNIX}}', '{{OUTCOME}}', '{{EVIDENCE}}', '{{EVIDENCE_HASH}}'].map((t) => enc.encode(t));
const TAU_UNIX = 6;
const OPEN = enc.encode('{{');

function indexOf(t: Uint8Array, needle: Uint8Array, from: number): number {
  outer: for (let i = from; i + needle.length <= t.length; i++) {
    for (let j = 0; j < needle.length; j++) if (t[i + j] !== needle[j]) continue outer;
    return i;
  }
  return -1;
}
const startsAt = (t: Uint8Array, at: number, tok: Uint8Array) => at + tok.length <= t.length && tok.every((b, j) => t[at + j] === b);

export const hex32 = (b: Uint8Array) => {
  if (b.length !== 32) throw new RangeError('Expected 32 bytes');
  return '0x' + Array.from(b, (x) => x.toString(16).padStart(2, '0')).join('');
};
const pad = (v: bigint, w: number) => v.toString().padStart(w, '0');

/** `YYYY-MM-DDTHH:MM:SSZ`, proleptic Gregorian (civil_from_days, days >= 0). */
export function utc(ts: bigint): string {
  const days = ts / 86_400n, secs = ts % 86_400n;
  const z = days + 719_468n, era = z / 146_097n, doe = z - era * 146_097n;
  const yoe = (doe - doe / 1_460n + doe / 36_524n - doe / 146_096n) / 365n;
  const doy = doe - (365n * yoe + yoe / 4n - yoe / 100n);
  const mp = (5n * doy + 2n) / 153n;
  const d = doy - (153n * mp + 2n) / 5n + 1n;
  const m = mp < 10n ? mp + 3n : mp - 9n;
  const y = yoe + era * 400n + (m <= 2n ? 1n : 0n);
  return `${pad(y, 4)}-${pad(m, 2)}-${pad(d, 2)}T${pad(secs / 3_600n, 2)}:${pad((secs % 3_600n) / 60n, 2)}:${pad(secs % 60n, 2)}Z`;
}

/** `ClaimRenderer.Fields`. `chainId` and `oracle` are the rendered texts (Solana, SD-26: the CRE chain selector in
 * decimal and the eros-oracle program id in base58); `outcome` 1 YES, 2 NO, 3 INVALID. Byte fields are raw bytes. */
export type ClaimFields = { marketId: Uint8Array; chainId: string; oracle: string; question: Uint8Array; rules: Uint8Array;
  tau: bigint; outcome: number; evidence: Uint8Array; evidenceHash: Uint8Array };
export class ClaimRenderError extends Error { constructor(readonly code: 'InvalidTemplate' | 'NoOutcome') { super(code); } }

/** `ClaimRenderer.render`: one pass; an invalid template wins over a missing outcome. Every `{{` must start a token;
 * each token exactly once, except TAU_UNIX at most once. */
export function renderClaim(t: Uint8Array, f: ClaimFields): Uint8Array {
  const out: number[] = [], counts = new Array(10).fill(0);
  let i = 0;
  for (let at = indexOf(t, OPEN, i); at >= 0; at = indexOf(t, OPEN, i)) {
    const k = TOKENS.findIndex((tok) => startsAt(t, at, tok));
    if (k < 0) throw new ClaimRenderError('InvalidTemplate');
    counts[k]++;
    out.push(...t.subarray(i, at), ...value(k, f));
    i = at + TOKENS[k].length;
  }
  if (!counts.every((n, k) => (k === TAU_UNIX ? n <= 1 : n === 1))) throw new ClaimRenderError('InvalidTemplate');
  if (f.outcome === 0) throw new ClaimRenderError('NoOutcome');
  out.push(...t.subarray(i));
  return Uint8Array.from(out);
}
function value(k: number, f: ClaimFields): Uint8Array {
  switch (k) {
    case 0: return enc.encode(hex32(f.marketId));
    case 1: return enc.encode(f.chainId);
    case 2: return enc.encode(f.oracle);
    case 3: return f.question;
    case 4: return f.rules;
    case 5: return enc.encode(utc(f.tau));
    case 6: return enc.encode(f.tau.toString());
    case 7: return enc.encode(f.outcome === 1 ? 'YES' : f.outcome === 2 ? 'NO' : 'INVALID');
    case 8: return f.evidence;
    default: return enc.encode(hex32(f.evidenceHash));
  }
}

/** `ClaimRenderer.l1Evidence`. */
export const l1Evidence = (valueHash: Uint8Array, url: Uint8Array) => Uint8Array.from([...enc.encode(`Layer 1 CRE report, value ${hex32(valueHash)}, source `), ...url]);

/** Replaces every `{id}` with `param` (the listing check allows at most one). */
export function substitute(t: Uint8Array, param: Uint8Array): Uint8Array {
  const id = enc.encode('{id}'), out: number[] = [];
  let i = 0;
  for (let at = indexOf(t, id, i); at >= 0; at = indexOf(t, id, i)) { out.push(...t.subarray(i, at), ...param); i = at + id.length; }
  out.push(...t.subarray(i));
  return Uint8Array.from(out);
}

/** `renderClaim(id)` for a market: empty with no proposal; Layer 1 evidence is the value hash and the substituted feed
 * URL, otherwise the recorded evidence URI (eros-oracle `render_claim`). */
export function claimFor(r: Pick<Resolution, 'proposed' | 'path' | 'marketId' | 'valueHash' | 'evidenceUri' | 'evidenceHash'>,
  text: { claimTemplate: Uint8Array; question: Uint8Array; rules: Uint8Array; feed: { urlTemplate: Uint8Array; urlParam: Uint8Array } },
  tau: bigint, chainSelector: bigint, oracleProgram: string): Uint8Array {
  if (r.proposed === 0) return new Uint8Array();
  const evidence = r.path === PATH.L1 ? l1Evidence(Uint8Array.from(r.valueHash), substitute(text.feed.urlTemplate, text.feed.urlParam)) : Uint8Array.from(r.evidenceUri);
  return renderClaim(text.claimTemplate, { marketId: Uint8Array.from(r.marketId), chainId: chainSelector.toString(), oracle: oracleProgram,
    question: text.question, rules: text.rules, tau, outcome: r.proposed, evidence, evidenceHash: Uint8Array.from(r.evidenceHash) });
}
