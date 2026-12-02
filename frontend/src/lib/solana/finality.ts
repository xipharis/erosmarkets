// Solana finality (CP12 task 4): the counterpart of `lib/finality.ts`. The UI shows a sent transaction at
// `confirmed` (the existing "sent" state); a dependent step waits until the exact owner transaction is
// `finalized`: same message bytes, the owner as fee payer and signer, and it succeeded on chain.
import { getBase64Encoder, getCompiledTransactionMessageDecoder, getTransactionDecoder, type Address, type Signature } from "@solana/kit";

type Commitment = "confirmed" | "finalized";
type Options = { timeoutMs?: number; pollMs?: number };
type Status = { slot: bigint; confirmationStatus: string | null; err: unknown } | null;
export interface FinalityRpc {
  getSignatureStatuses(signatures: Signature[], config: { searchTransactionHistory: boolean }): { send(): Promise<{ value: readonly Status[] }> };
  getTransaction(signature: Signature, config: { commitment: "finalized"; encoding: "base64"; maxSupportedTransactionVersion: 0 }):
    { send(): Promise<{ slot: bigint; transaction: readonly [string, "base64"]; meta: { err: unknown } | null } | null> };
}
export class FinalizedOwnerFailure extends Error {}

const rank = (s: string | null | undefined) => (s === "finalized" ? 2 : s === "confirmed" ? 1 : 0);

/** Waits until the signature reaches `commitment`. A failed transaction still counts as landed. */
export async function waitForSolanaStatus(rpc: FinalityRpc, signature: string, commitment: Commitment, options: Options = {}) {
  const deadline = Date.now() + (options.timeoutMs ?? 180_000);
  for (;;) {
    const [s] = (await rpc.getSignatureStatuses([signature as Signature], { searchTransactionHistory: true }).send()).value;
    if (s && rank(s.confirmationStatus) >= rank(commitment)) return { slot: BigInt(s.slot), err: s.err };
    if (Date.now() >= deadline) {
      throw new Error(commitment === "finalized"
        ? "Transaction included; finality is still pending. Review the transaction before retrying."
        : "Transaction not confirmed yet. Review the transaction before retrying.");
    }
    await new Promise((ok) => setTimeout(ok, options.pollMs ?? 500));
  }
}

/** Confirm the exact owner transaction at `finalized` before a dependent step. */
export async function finalizedOwnerTransaction(rpc: FinalityRpc, signature: string,
  expected: { owner: Address; messageBytes: Uint8Array }, options: Options = {}) {
  const status = await waitForSolanaStatus(rpc, signature, "finalized", options);
  const got = await rpc.getTransaction(signature as Signature, { commitment: "finalized", encoding: "base64", maxSupportedTransactionVersion: 0 }).send();
  if (!got) throw new Error("Transaction identity or finalized slot changed. Remaining steps were stopped.");
  const tx = getTransactionDecoder().decode(getBase64Encoder().encode(got.transaction[0]));
  const message = getCompiledTransactionMessageDecoder().decode(tx.messageBytes);
  const same = tx.messageBytes.length === expected.messageBytes.length && tx.messageBytes.every((b, i) => b === expected.messageBytes[i]);
  if (!same || message.staticAccounts[0] !== expected.owner || !tx.signatures[expected.owner] || BigInt(got.slot) !== status.slot) {
    throw new Error("Transaction identity or finalized slot changed. Remaining steps were stopped.");
  }
  if (got.meta?.err ?? status.err) throw new FinalizedOwnerFailure(`Transaction failed in slot ${got.slot}.`);
  return { slot: BigInt(got.slot) };
}
