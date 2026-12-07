// CP12 task 8: the Solana delegated-trading request (`POST /api/trade`) for one ticket call, in the exact shape the
// CP10 service validates (`validateSolanaIntent` in server/solana-automation.ts): `chain: "solana"`, the preview's
// slot, and the order with `expirySlot` (the engine's place_order field) in place of EVM's `expiryBlock`.
import type { SolanaCall } from "./run-calls";

export type SolanaDelegatedResult = { id: string; signature: string | null; status: string; outcome?: string; complete: boolean; failed: boolean };

export function solanaDelegatedIntent(wallet: string, call: Pick<SolanaCall, "address" | "functionName" | "args">, previewSlot: bigint, clientNonce: string) {
  const base = { chain: "solana" as const, wallet, engine: call.address, previewSlot: previewSlot.toString(), clientNonce };
  const a = call.args ?? [];
  if (call.functionName === "placeOrder") {
    const p = a[0] as { kind: number; isBuy: boolean; reduceOnly: boolean; tick: number; size: bigint; maxFills: number; expiryBlock: number | bigint };
    return { ...base, action: "placeOrder" as const, place: { kind: p.kind, isBuy: p.isBuy, reduceOnly: p.reduceOnly, tick: p.tick,
      size: p.size.toString(), maxFills: p.maxFills, expirySlot: BigInt(p.expiryBlock).toString() } };
  }
  if (call.functionName === "cancel") return { ...base, action: "cancel" as const, orderId: Number(a[0]) };
  if (call.functionName === "cancelAll") return { ...base, action: "cancelAll" as const };
  throw new Error("This action requires wallet confirmation.");
}

/** Sends the request, then reconciles it until the transaction is finalized (or the service says it failed). */
export async function sendSolanaDelegated(post: (body: unknown) => Promise<SolanaDelegatedResult>, intent: ReturnType<typeof solanaDelegatedIntent>,
  onStep: (step: string, signature?: string) => void, { attempts = 60, waitMs = 2000 } = {}): Promise<SolanaDelegatedResult> {
  onStep("Signing with your Privy trading permission");
  let r = await post(intent);
  for (let i = 0; !r.complete; i++) {
    if (i >= attempts) throw new Error("The order was sent but is not final yet. Check your open orders before retrying.");
    onStep("Background order: waiting for finality", r.signature ?? undefined);
    await new Promise((done) => setTimeout(done, waitMs));
    r = await post({ reconcile: r.id });
  }
  if (r.failed) throw new Error(`The background order did not succeed (${r.outcome ?? r.status}).`);
  return r;
}
