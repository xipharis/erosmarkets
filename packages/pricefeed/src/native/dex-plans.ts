import { UINT64_MAX, WAD } from '../math.js';

export const WAD_PER_TICK = WAD / 1000n;
export type Top = { tick: bigint; lots: bigint };
export type ArbitrageSide = 'split-sell' | 'buy-merge';

export function arbitragePlan(side: ArbitrageSide, claims: bigint, yes: Top, no: Top) {
  const atoms = claims * 1_000_000n, lots = claims * 1000n;
  if (claims <= 0n || atoms > UINT64_MAX || [yes, no].some(x => x.tick <= 0n || x.tick >= 1000n || x.lots < lots))
    throw new Error('INSUFFICIENT_EXECUTABLE_TOP');
  const spread = side === 'split-sell' ? yes.tick + no.tick - 1000n : 1000n - yes.tick - no.tick;
  if (spread <= 0n) throw new Error('NO_COMPLETE_SET_ARBITRAGE');
  return { atoms, lots, grossAtoms: lots * spread };
}

export function quoteTicks(indexWad: bigint, half: bigint) {
  const mid = (indexWad + WAD_PER_TICK / 2n) / WAD_PER_TICK;
  const bid = mid - half, ask = mid + half;
  if (half <= 0n || bid < 1n || ask > 999n) throw new Error('QUOTES_OUT_OF_DOMAIN');
  return { bid, ask };
}

export function breakerReady(now: bigint, since: bigint, stableSecs: bigint, monitorRestricted: boolean, a: bigint | null, b: bigint | null) {
  return !monitorRestricted && stableSecs > 0n && since > 0n && now >= since + stableSecs && a !== null && b !== null &&
    (a > b ? a - b : b - a) <= WAD / 10n;
}
