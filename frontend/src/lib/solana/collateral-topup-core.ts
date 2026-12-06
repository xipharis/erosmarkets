// CP14 (owner, 2026-12-06): how much collateral an order needs, from the engine itself (Solana build).
// The EVM ticket reads a fresh order's initial margin from the MarginLens contract, which Solana does not have, and
// funds an open position only when the engine rejects an order outright. Here the caller simulates
// "add X to this market, then previewOrder" (`simulate`) and this planner turns the engine's answer into the amount
// the ticket moves from the wallet. No margin maths is re-implemented: the initial margin and the equity come from
// the engine's preview, and `requiredCollateralQ` is the ticket's existing leverage formula. Every amount it returns
// was admitted by a simulation of exactly that amount; the order is previewed again before it is sent.
import { qToAtomsCeil, requiredCollateralQ } from "../required-collateral";

export type TopUpPreview = { rejection: number; acceptedCapLots: bigint; eMinQ: bigint; requiredImQ: bigint };
export type TopUpOrder = {
  lots: bigint; tick: number; isBuy: boolean;
  /** No position and no orders yet: the user chooses the leverage, as in the EVM ticket. */
  fresh: boolean; leverage?: number; markWad?: bigint;
  /** Collateral already in this market (fresh accounts) and what the wallet plus free vault balance can add. */
  marketCashAtoms: bigint; budgetAtoms: bigint;
};
export type TopUp =
  /** Add `atoms` to this market with the order. For a fresh account, `requiredAtoms` is the total it needs there. */
  | { kind: "add"; atoms: bigint; requiredAtoms?: bigint }
  /** Even everything the wallet and vault hold would not admit this size. */
  | { kind: "wallet" }
  /** The engine refuses this order even fully backed (price band, stage, coverage…); the order preview says why. */
  | { kind: "refused"; rejection: number };

const ATOM_Q = 10n ** 18n;
const admitted = (p: TopUpPreview, lots: bigint) => p.rejection === 0 && p.acceptedCapLots >= lots;
/** The EVM shortfall's buffer for time and rounding: +1% and one atom. */
const buffered = (atoms: bigint) => (atoms * 101n) / 100n + 1n;

export async function planTopUp(o: TopUpOrder, simulate: (addAtoms: bigint) => Promise<TopUpPreview>): Promise<TopUp> {
  // Full backing always satisfies margin; simulate with it (or all the user has) to read the engine's numbers.
  const fullAtoms = qToAtomsCeil(requiredCollateralQ({ lots: o.lots, tick: o.tick, isBuy: o.isBuy, leverage: 1 }));
  const probe = fullAtoms < o.budgetAtoms ? fullAtoms : o.budgetAtoms;
  if (probe <= 0n) return { kind: "wallet" };
  const p = await simulate(probe);
  if (!admitted(p, o.lots)) {
    if (probe < fullAtoms) return { kind: "wallet" };
    return { kind: "refused", rejection: p.rejection === 0 ? 8 : p.rejection };
  }
  // Equity grows one-for-one with collateral and the margin need does not depend on it, so the slack at `probe`
  // says how much less would still cover the margin.
  const slackQ = p.eMinQ - p.requiredImQ;
  const slackAtoms = slackQ > 0n ? slackQ / ATOM_Q : 0n;
  const marginAtoms = probe > slackAtoms ? buffered(probe - slackAtoms) : 0n;

  let add = marginAtoms, requiredAtoms: bigint | undefined;
  if (o.fresh && o.leverage !== undefined && o.leverage > 1) {
    // The chosen leverage: about 1/x of the value plus the spread, never less than margin (the ticket's formula,
    // with the engine's initial margin for this size).
    const need = qToAtomsCeil(requiredCollateralQ({ lots: o.lots, tick: o.tick, isBuy: o.isBuy, leverage: o.leverage,
      markWad: o.markWad, imQ: p.requiredImQ }));
    requiredAtoms = need + (need + 99n) / 100n;
    // The margin path can need slightly more (its own buffer); the total covers both, so what the ticket adds
    // (required minus what is already there) is exactly the amount verified below.
    if (o.marketCashAtoms + marginAtoms > requiredAtoms) requiredAtoms = o.marketCashAtoms + marginAtoms;
    add = requiredAtoms > o.marketCashAtoms ? requiredAtoms - o.marketCashAtoms : 0n;
  }
  if (add > o.budgetAtoms) { add = o.budgetAtoms; if (requiredAtoms !== undefined) requiredAtoms = o.marketCashAtoms + add; }
  // Nothing to add means the order is admitted as the account stands (the ticket's own preview confirms it).
  if (add > 0n && add !== probe && !admitted(await simulate(add), o.lots)) {
    // Something besides margin limits the size (the engine halves it): find the smallest admitted amount between
    // this refused one and `probe`, which was admitted, to within 1% of `probe` (at most ~7 simulations).
    let lo = add, hi = probe;
    const step = probe / 100n > 1n ? probe / 100n : 1n;
    while (hi - lo > step) {
      const mid = lo + (hi - lo) / 2n;
      if (admitted(await simulate(mid), o.lots)) hi = mid; else lo = mid;
    }
    // The same 1% buffer for time and rounding, never past the amount already shown to work.
    add = hi === probe ? probe : buffered(hi) < probe ? buffered(hi) : probe;
    if (requiredAtoms !== undefined) requiredAtoms = o.marketCashAtoms + add;
  }
  return requiredAtoms === undefined ? { kind: "add", atoms: add } : { kind: "add", atoms: add, requiredAtoms };
}

/** What the ticket asks for (both builds); `enabled` is false when the order needs no top-up check. */
export type TopUpRequest = {
  enabled: boolean; engine: string; owner?: string; traderId: number; participants?: bigint; block?: bigint;
  order?: { lots: bigint; tick: number; isBuy: boolean };
  fresh: boolean; leverage: number; markWad?: bigint; marketCashAtoms: bigint;
  free?: bigint; wallet?: bigint;
};
export type TopUpState = { supported: boolean; data: TopUp | undefined; isError: boolean };
