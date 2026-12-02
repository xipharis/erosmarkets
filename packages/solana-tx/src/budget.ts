import type { Address } from '@solana/kit';
import type { SolanaFeeBudget, SolanaRpc } from './types.js';

const MILLION = 1_000_000n;
export const MAX_TRANSACTION_COMPUTE_UNITS = 1_400_000;

/** Six explicit decimal-string fields from a role's config; no defaults. */
export function parseFeeBudget(env: unknown): SolanaFeeBudget {
  const fields = ['computeUnitMarginBps', 'maxPriorityFeeMicroLamports', 'maxFeeLamports',
    'totalFeeLamports', 'maxTransactions', 'minBalanceLamports'] as const;
  if (!env || typeof env !== 'object' || Object.keys(env).length !== fields.length) {
    throw new Error('Every Solana fee budget field is required.');
  }
  const budget = {} as SolanaFeeBudget;
  for (const field of fields) {
    const value = (env as Record<string, unknown>)[field];
    if (typeof value !== 'string' || !/^(0|[1-9]\d*)$/.test(value)) throw new Error('Solana fee budgets require unsigned decimal strings.');
    budget[field] = BigInt(value);
  }
  validateBudget(budget);
  return budget;
}

export function validateBudget(b: SolanaFeeBudget): void {
  for (const [name, value] of Object.entries(b)) {
    if (typeof value !== 'bigint' || value < 0n) throw new Error(`Invalid Solana fee budget ${name}.`);
  }
  if (!b.maxFeeLamports || !b.totalFeeLamports || !b.maxTransactions || b.maxFeeLamports > b.totalFeeLamports) {
    throw new Error('A positive, internally consistent Solana fee budget is required.');
  }
}

export function sizeComputeUnits(consumed: bigint, marginBps: bigint): number {
  if (consumed <= 0n || marginBps < 0n) throw new Error('Invalid compute estimate or margin.');
  const limit = (consumed * (10_000n + marginBps) + 9_999n) / 10_000n;
  if (limit > BigInt(MAX_TRANSACTION_COMPUTE_UNITS)) throw new Error('Simulation plus margin exceeds the Solana transaction compute limit.');
  return Number(limit);
}

/** Largest observed quote, capped before signing by the operator's remaining budget. */
export function priorityFeeQuote({ recent, computeUnitLimit, baseFeeLamports, availableFeeLamports, maxPriorityFeeMicroLamports }: {
  recent: readonly bigint[]; computeUnitLimit: number; baseFeeLamports: bigint;
  availableFeeLamports: bigint; maxPriorityFeeMicroLamports: bigint;
}): { microLamports: bigint; feeLamports: bigint } {
  if (!Number.isSafeInteger(computeUnitLimit) || computeUnitLimit <= 0 || computeUnitLimit > MAX_TRANSACTION_COMPUTE_UNITS ||
      baseFeeLamports < 0n || availableFeeLamports < baseFeeLamports || maxPriorityFeeMicroLamports < 0n || recent.some(f => f < 0n)) {
    throw new Error('Solana fee quote exceeds the remaining budget or contains invalid input.');
  }
  const perUnitCap = (availableFeeLamports - baseFeeLamports) * MILLION / BigInt(computeUnitLimit);
  let microLamports = recent.reduce((max, fee) => fee > max ? fee : max, 0n);
  if (microLamports > maxPriorityFeeMicroLamports) microLamports = maxPriorityFeeMicroLamports;
  if (microLamports > perUnitCap) microLamports = perUnitCap;
  return { microLamports, feeLamports: baseFeeLamports + (BigInt(computeUnitLimit) * microLamports + MILLION - 1n) / MILLION };
}

export type SolRoleBudget = { role: string; address: Address; stopLamports: bigint; feeLamportsPerHour: bigint };
export type SolRunwayConfig = { launchMinutes: bigint; alertMinutes: bigint };

/** Rates come from each service's configured cadence/action policy, never an EVM gas conversion. */
export function roleFeeBudgets(roles: readonly {
  role: string; address: Address; maxFeeLamports: bigint; transactionsPerHour: bigint; reserveLamports: bigint;
}[]): SolRoleBudget[] {
  return roles.map(r => {
    if (!r.role || r.maxFeeLamports <= 0n || r.transactionsPerHour <= 0n || r.reserveLamports < 0n) throw new Error('Invalid Solana runway role.');
    return { role: r.role, address: r.address, stopLamports: r.maxFeeLamports + r.reserveLamports,
      feeLamportsPerHour: r.maxFeeLamports * r.transactionsPerHour };
  });
}

export function assessSolRunway({ budget, balanceLamports, config }: {
  budget: SolRoleBudget; balanceLamports: bigint; config: SolRunwayConfig;
}) {
  if (balanceLamports < 0n || budget.stopLamports < 0n || budget.feeLamportsPerHour <= 0n ||
      config.alertMinutes <= 0n || config.launchMinutes <= config.alertMinutes) throw new Error('Invalid Solana runway input.');
  const headroom = balanceLamports > budget.stopLamports ? balanceLamports - budget.stopLamports : 0n;
  const minutes = headroom * 60n / budget.feeLamportsPerHour;
  const level = balanceLamports < budget.stopLamports ? 'stopped' : minutes < config.alertMinutes ? 'alert' :
    minutes < config.launchMinutes ? 'low' : 'ok';
  const needed = budget.stopLamports + (budget.feeLamportsPerHour * config.launchMinutes + 59n) / 60n;
  return { ...budget, balanceLamports, minutes, level, topUpForLaunchLamports: needed > balanceLamports ? needed - balanceLamports : 0n };
}

export async function readSolRunway({ rpc, roles, config }: { rpc: SolanaRpc; roles: readonly SolRoleBudget[]; config: SolRunwayConfig }) {
  const slot = await rpc.getSlot({ commitment: 'finalized' }).send();
  const rows = [];
  for (const budget of roles) {
    const value = await rpc.getBalance(budget.address, { commitment: 'finalized', minContextSlot: slot }).send();
    rows.push({ slot: value.context.slot, ...assessSolRunway({ budget, balanceLamports: value.value, config }) });
  }
  return { slot, rows };
}
