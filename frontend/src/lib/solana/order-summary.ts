// CP12: the order result line shown after a trade, from the landed transaction's engine events. Same wording and
// rules as the EVM `summarizeOrder` (lib/tx.ts), which reads the same events from logs (R8: fills, rejections and
// removed makers come only from events). Kept free of React so a validator test can check it.
import { REJECT, CANCEL_REASON } from "../enums";
import { lotsToClaims } from "../units";
import type { EngineEvent } from "./events";

export type OrderSummary = { summary: string; tone: "bid" | "ask" | "neutral" };

export function summarizeOrder(events: readonly unknown[]): OrderSummary {
  const ev = events as EngineEvent[];
  const rejected = ev.find((e) => e.eventName === "OrderRejected");
  if (rejected) return { summary: `Rejected: ${REJECT[Number(rejected.args.reason)] || "order not admitted"}`, tone: "ask" };
  const fills = ev.filter((e) => e.eventName === "Fill");
  const filled = fills.reduce((s, f) => s + BigInt(f.args.size as bigint), 0n);
  const notional = fills.reduce((s, f) => s + BigInt(f.args.size as bigint) * BigInt(f.args.tick as number), 0n);
  const placed = ev.find((e) => e.eventName === "OrderPlaced");
  const pruned = ev.filter((e) => e.eventName === "OrderCancelled");
  const parts: string[] = [];
  if (filled > 0n) parts.push(`Filled ${lotsToClaims(filled)} claims at avg 0.${(notional / filled).toString().padStart(3, "0")}`);
  if (placed) parts.push(`resting ${lotsToClaims(BigInt(placed.args.size as bigint))} claims (order ${placed.args.id})`);
  if (pruned.length) parts.push(`${pruned.length} maker${pruned.length > 1 ? "s" : ""} removed (${CANCEL_REASON[Number(pruned[0].args.reason)] ?? "pruned"})`);
  if (parts.length === 0) parts.push("No fill and nothing rested (IOC remainder dropped or step limit reached)");
  return { summary: parts.join("; "), tone: filled > 0n || placed ? "bid" : "neutral" };
}
