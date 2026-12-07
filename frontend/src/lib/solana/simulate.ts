// Solana simulation (CP12 tasks 3 and 4): one unsigned transaction is simulated with the wallet as fee payer.
// Used for computed views (`view_*` instructions return their value as return data), for previews of what a
// built transaction will do (a write followed by a view returns the state after the write), and to size the
// compute-unit limit before signing.
import {
  appendTransactionMessageInstructions, compileTransaction, createTransactionMessage, getBase64EncodedWireTransaction,
  getBase64Encoder, pipe, setTransactionMessageFeePayer, setTransactionMessageLifetimeUsingBlockhash,
  type Address, type Blockhash, type Decoder, type Instruction,
} from "@solana/kit";
import { getSetComputeUnitLimitInstruction } from "@solana-program/compute-budget";
import engineCu from "../../../../solana/snapshots/engine-cu.json";

/** The Solana transaction CU ceiling; simulations run at it so the measurement is never capped below need. */
export const MAX_COMPUTE_UNITS = 1_400_000;

type Simulated = {
  context: { slot: bigint };
  value: { err: unknown; logs: readonly string[] | null; unitsConsumed?: bigint;
    returnData: { programId: Address; data: readonly [string, "base64"] } | null };
};
export interface SimulateRpc {
  simulateTransaction(wire: ReturnType<typeof getBase64EncodedWireTransaction>, config: {
    encoding: "base64"; commitment: "confirmed"; sigVerify: false; replaceRecentBlockhash: true; minContextSlot?: bigint;
  }): { send(): Promise<Simulated> };
}

export type Simulation = { slot: bigint; err: unknown; logs: readonly string[]; unitsConsumed: bigint;
  returnData?: { programAddress: Address; data: Uint8Array } };

// A placeholder lifetime: the RPC replaces it (`replaceRecentBlockhash`), and nothing simulated is ever signed.
const placeholder = { blockhash: "11111111111111111111111111111111" as Blockhash, lastValidBlockHeight: 0n };

export async function simulateInstructions(rpc: SimulateRpc, feePayer: Address, instructions: readonly Instruction[],
  { minContextSlot }: { minContextSlot?: bigint } = {}): Promise<Simulation> {
  const message = pipe(
    createTransactionMessage({ version: 0 }),
    (m) => setTransactionMessageFeePayer(feePayer, m),
    (m) => setTransactionMessageLifetimeUsingBlockhash(placeholder, m),
    (m) => appendTransactionMessageInstructions([getSetComputeUnitLimitInstruction({ units: MAX_COMPUTE_UNITS }), ...instructions], m),
  );
  const r = await rpc.simulateTransaction(getBase64EncodedWireTransaction(compileTransaction(message)), {
    encoding: "base64", commitment: "confirmed", sigVerify: false, replaceRecentBlockhash: true,
    ...(minContextSlot ? { minContextSlot } : {}),
  }).send();
  const ret = r.value.returnData;
  return {
    slot: BigInt(r.context.slot), err: r.value.err, logs: r.value.logs ?? [], unitsConsumed: BigInt(r.value.unitsConsumed ?? 0n),
    ...(ret ? { returnData: { programAddress: ret.programId, data: new Uint8Array(getBase64Encoder().encode(ret.data[0])) } } : {}),
  };
}

/** Runs `instructions` and returns the value the last one (a `view_*`) returned, decoded. Fails closed. */
export async function simulateView<T>(rpc: SimulateRpc, feePayer: Address, instructions: readonly Instruction[], decoder: Decoder<T>,
  options?: { minContextSlot?: bigint }): Promise<{ value: T; slot: bigint; unitsConsumed: bigint }> {
  const sim = await simulateInstructions(rpc, feePayer, instructions, options);
  const view = instructions[instructions.length - 1]!;
  if (sim.err) throw Object.assign(new Error("Simulation failed."), { simulation: sim });
  if (!sim.returnData || sim.returnData.programAddress !== view.programAddress) {
    throw Object.assign(new Error("The view returned no data."), { simulation: sim });
  }
  return { value: decoder.decode(sim.returnData.data), slot: sim.slot, unitsConsumed: sim.unitsConsumed };
}

/**
 * The engine's price sampler finalizes a pending capture only in a later slot than the capture, so a trade that
 * lands a slot or more after its simulation can do one sampler step the simulation did not (measured on the
 * validator: place_order simulated ≈ 46.9k CU, executed > 51.5k). One sampler step costs at most a standalone
 * `sample_perp` (engine CU snapshot), so that is the minimum headroom.
 */
export const SAMPLER_HEADROOM_CU = BigInt(engineCu.units.sample_perp);

/** CU limit for signing: measured units plus the larger of the margin and one sampler step, at most the ceiling. */
export function computeUnitLimitFor(unitsConsumed: bigint, marginBps = 1000n): number {
  const margin = (unitsConsumed * marginBps + 9999n) / 10000n;
  const limit = unitsConsumed + (margin > SAMPLER_HEADROOM_CU ? margin : SAMPLER_HEADROOM_CU);
  return Number(limit > BigInt(MAX_COMPUTE_UNITS) ? BigInt(MAX_COMPUTE_UNITS) : limit);
}
