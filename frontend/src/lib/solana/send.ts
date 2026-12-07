// The Solana send flow (CP12 task 4), the counterpart of `useTx`'s call path in `lib/tx.ts`, kept free of React so
// it can be tested on a validator. Order: one transaction per wallet → wallet/session guard → programs allowed →
// simulate (fail before the wallet is asked) → CU limit from simulation → priority fee (CP10's quote rule) → build →
// wallet-safety on the exact bytes → wallet signs → the wallet kept the message → guard → send → `confirmed` →
// optionally `finalized`. Errors carry the phase so the UI keeps its existing wording.
import {
  compressTransactionMessageUsingAddressLookupTables, type AddressesByLookupTableAddress,
  appendTransactionMessageInstructions, compileTransaction, createTransactionMessage, getBase64EncodedWireTransaction,
  getSignatureFromTransaction, getTransactionDecoder, getTransactionEncoder, pipe, setTransactionMessageFeePayer,
  setTransactionMessageLifetimeUsingBlockhash, type Address, type Instruction, type Signature,
} from "@solana/kit";
import { getSetComputeUnitLimitInstruction, getSetComputeUnitPriceInstruction } from "@solana-program/compute-budget";
import { SolanaTransactionError } from "@eros/solana-clients/errors";
import { priorityFeeQuote } from "../../../../packages/solana-tx/src/budget";
import { computeUnitLimitFor, simulateInstructions, type SimulateRpc } from "./simulate";
import { allowedSolanaPrograms, assertAllowedPrograms, assertSafeSolanaTransaction, assertWalletKeptMessage } from "./wallet-safety";
import { finalizedOwnerTransaction, waitForSolanaStatus, type FinalityRpc } from "./finality";

export type SolanaSendPhase = "simulating" | "signing" | "sending" | "confirmed" | "finalized";
type Manifest = { cluster: string; genesisHash: string; programs: Record<string, { address: string }> };
type Guard = { assertCurrent(): void };
export interface SendRpc extends SimulateRpc, FinalityRpc {
  getLatestBlockhash(config: { commitment: "confirmed" }): { send(): Promise<{ value: { blockhash: string; lastValidBlockHeight: bigint } }> };
  getRecentPrioritizationFees(addresses: Address[]): { send(): Promise<readonly { prioritizationFee: bigint }[]> };
  getBalance(address: Address, config: { commitment: "confirmed" }): { send(): Promise<{ value: bigint }> };
  getBlockHeight(config: { commitment: "confirmed" }): { send(): Promise<bigint> };
  sendTransaction(wire: string, config: { encoding: "base64"; preflightCommitment: "confirmed"; skipPreflight: false; maxRetries: bigint }):
    { send(): Promise<Signature> };
}

/** One signature's base fee (lamports); Solana charges it per required signature. */
const BASE_FEE_LAMPORTS = 5_000n;
const active = new Set<string>();
const phaseError = (phase: SolanaSendPhase, error: unknown) => Object.assign(error instanceof Error ? error : new Error(String(error)), { phase });

export async function sendSolanaTransaction({ rpc, manifest, owner, guard, signTransaction, instructions, onPhase,
  waitFor = "confirmed", maxPriorityFeeMicroLamports = 0n, lookupTables }: {
  rpc: SendRpc; manifest: Manifest; owner: Address; guard: Guard;
  /** Privy's `signTransaction`: wire bytes in, signed wire bytes out. */
  signTransaction: (wire: Uint8Array) => Promise<Uint8Array>;
  instructions: readonly Instruction[]; onPhase?: (phase: SolanaSendPhase) => void;
  waitFor?: "confirmed" | "finalized"; maxPriorityFeeMicroLamports?: bigint;
  /** The deployment's verified lookup tables (manifest `addressLookupTables`, re-read by `ensureDeployment`). Program
   * ids and signers always stay static keys (kit never moves them into a lookup). */
  lookupTables?: AddressesByLookupTableAddress;
}) {
  // Same rule and wording as `lockWalletTransaction`; base58 keys compare exactly.
  const key = `${manifest.genesisHash}:${owner}`;
  if (active.has(key)) throw new Error("Another transaction is already in progress for this wallet. Wait for its result before continuing.");
  active.add(key);
  try {
    guard.assertCurrent();
    const allowed = allowedSolanaPrograms(manifest);
    for (const ix of instructions) if (!allowed.has(ix.programAddress)) throw new Error("Transaction calls an unexpected program. Nothing was signed.");

    onPhase?.("simulating");
    const sim = await simulateInstructions(rpc, owner, instructions);
    if (sim.err) {
      throw phaseError("simulating", new SolanaTransactionError({ error: sim.err as never, logs: [...sim.logs],
        programAddresses: instructions.map((ix) => ix.programAddress) }));
    }
    const computeUnitLimit = computeUnitLimitFor(sim.unitsConsumed);
    const writable = [...new Set(instructions.flatMap((ix) => (ix.accounts ?? []).filter((a) => a.role === 1 || a.role === 3).map((a) => a.address)))];
    const [recent, { value: available }, { value: lifetime }] = await Promise.all([
      rpc.getRecentPrioritizationFees(writable.slice(0, 128)).send(), rpc.getBalance(owner, { commitment: "confirmed" }).send(),
      rpc.getLatestBlockhash({ commitment: "confirmed" }).send(),
    ]);
    const fee = priorityFeeQuote({ recent: recent.map((r) => BigInt(r.prioritizationFee)), computeUnitLimit, baseFeeLamports: BASE_FEE_LAMPORTS,
      availableFeeLamports: BigInt(available), maxPriorityFeeMicroLamports });
    // The price is always stated, even when it is 0: a wallet that finds no price inserts its own priority fee
    // (Solflare does), which changes the message and is refused by `assertWalletKeptMessage`.
    const budget = [getSetComputeUnitLimitInstruction({ units: computeUnitLimit }),
      getSetComputeUnitPriceInstruction({ microLamports: fee.microLamports })];
    const unsigned = compileTransaction(pipe(createTransactionMessage({ version: 0 }), (m) => setTransactionMessageFeePayer(owner, m),
      (m) => setTransactionMessageLifetimeUsingBlockhash(lifetime as never, m),
      (m) => appendTransactionMessageInstructions([...budget, ...instructions], m),
      (m) => (lookupTables && Object.keys(lookupTables).length ? compressTransactionMessageUsingAddressLookupTables(m, lookupTables) : m)));
    const wire = new Uint8Array(getTransactionEncoder().encode(unsigned));
    assertSafeSolanaTransaction(wire, { feePayer: owner, allowed, lookupTables: new Set(Object.keys(lookupTables ?? {})) });

    onPhase?.("signing");
    let signed: Uint8Array;
    try { signed = await signTransaction(wire); } catch (e) { throw phaseError("signing", e); }
    assertWalletKeptMessage(unsigned, signed);
    assertAllowedPrograms(signed, allowed);
    guard.assertCurrent();

    onPhase?.("sending");
    const signedTx = getTransactionDecoder().decode(signed);
    const signature = getSignatureFromTransaction(signedTx);
    const wireB64 = getBase64EncodedWireTransaction(signedTx);
    const broadcast = (skipPreflight: boolean) => rpc.sendTransaction(wireB64, {
      encoding: "base64", preflightCommitment: "confirmed", skipPreflight: skipPreflight as false, maxRetries: 0n }).send();
    const sent = await broadcast(false).catch((e: unknown) => { throw phaseError("sending", e); });
    if (sent !== signature) throw phaseError("sending", new Error("The RPC reported a different transaction. Review your balances before retrying."));
    // Solana may drop a transaction. Re-broadcast the same signed bytes (same signature, so it can land at most
    // once) until it is seen or its blockhash expires; after expiry it can never land.
    const lastValid = BigInt((lifetime as { lastValidBlockHeight: bigint }).lastValidBlockHeight);
    for (;;) {
      const [status] = (await rpc.getSignatureStatuses([signature], { searchTransactionHistory: false }).send()).value;
      if (status) break;
      if (BigInt(await rpc.getBlockHeight({ commitment: "confirmed" }).send()) > lastValid) {
        const [late] = (await rpc.getSignatureStatuses([signature], { searchTransactionHistory: true }).send()).value;
        if (late) break;
        throw phaseError("sending", new Error("The transaction expired before it landed. Nothing was charged; you can retry."));
      }
      await new Promise((ok) => setTimeout(ok, 2000));
      await broadcast(true).catch(() => {}); // a duplicate is harmless; errors are judged by the status above
    }
    const confirmed = await waitForSolanaStatus(rpc, signature, "confirmed");
    if (confirmed.err) throw phaseError("confirmed", new SolanaTransactionError({ error: confirmed.err as never, logs: [], signature,
      programAddresses: instructions.map((ix) => ix.programAddress) }));
    onPhase?.("confirmed");
    let slot = confirmed.slot;
    if (waitFor === "finalized") {
      // The message that was sent: the wallet's, which `assertWalletKeptMessage` held to the app's except for fee values.
      slot = (await finalizedOwnerTransaction(rpc, signature, { owner, messageBytes: Uint8Array.from(signedTx.messageBytes) })).slot;
      onPhase?.("finalized");
    }
    return { signature, slot, computeUnitLimit, simulatedUnits: sim.unitsConsumed, priorityFeeMicroLamports: fee.microLamports };
  } finally { active.delete(key); }
}

