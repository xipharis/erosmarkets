// CP12: Eros engine events of one landed transaction, in the EVM `parseEventLogs` shape ({ eventName, args }) so the
// order summary and order memory read the same fields on both chains. Same authentication as CP10's
// `packages/chain/src/solana.ts` `transactionEvents` and CP11's indexer: only tag-prefixed self-CPIs of the engine
// program whose single account is the engine's event authority PDA are accepted (any program can emit the tag).
import { getBase58Encoder, getProgramDerivedAddress, type Address, type Signature } from "@solana/kit";
import { decodeAnchorEvents, EVENT_CPI_TAG } from "@eros/solana-clients/events";
import { EROS_ENGINE_PROGRAM_ADDRESS } from "@eros/solana-clients/engine";

export type EngineEvent = { eventName: string; market: string; args: Record<string, unknown> };
type RawIx = { programIdIndex: number; accounts: readonly number[]; data: string };
export type TransactionRpc = {
  getTransaction(signature: Signature, config: { encoding: "json"; commitment: "confirmed" | "finalized"; maxSupportedTransactionVersion: 0 }): {
    send(): Promise<{ transaction: { message: { accountKeys: readonly string[] } };
      meta: { loadedAddresses?: { writable: readonly string[]; readonly: readonly string[] }; innerInstructions?: readonly { instructions: readonly RawIx[] }[] | null } | null } | null>;
  };
};

let authority: Promise<Address> | undefined;

/** The decoded engine events, in order. Throws on a forged event authority. */
export async function engineEvents(keys: readonly string[], inner: readonly { instructions: readonly RawIx[] }[]): Promise<EngineEvent[]> {
  authority ??= getProgramDerivedAddress({ programAddress: EROS_ENGINE_PROGRAM_ADDRESS, seeds: ["__event_authority"] }).then(([k]) => k);
  const out: EngineEvent[] = [];
  for (const group of inner) for (const ix of group.instructions) {
    if (keys[ix.programIdIndex] !== EROS_ENGINE_PROGRAM_ADDRESS) continue;
    const bytes = Uint8Array.from(getBase58Encoder().encode(ix.data));
    if (!EVENT_CPI_TAG.every((b, i) => bytes[i] === b)) continue;
    if (ix.accounts.length !== 1 || keys[ix.accounts[0]] !== await authority) throw new Error("Invalid engine event authority.");
    // The generated decoder already flattens an `EngineEvents` batch: one entry per event, name = its kind, data =
    // { market, ...fields } (solana/clients/events.ts).
    for (const e of decodeAnchorEvents(EROS_ENGINE_PROGRAM_ADDRESS, bytes.slice(EVENT_CPI_TAG.length))) {
      const { market, ...args } = e.data as { market: string } & Record<string, unknown>;
      out.push({ eventName: e.name, market, args });
    }
  }
  return out;
}

/** Reads a landed transaction and returns its engine events. */
export async function transactionEngineEvents(rpc: TransactionRpc, signature: Signature): Promise<EngineEvent[]> {
  const tx = await rpc.getTransaction(signature, { encoding: "json", commitment: "confirmed", maxSupportedTransactionVersion: 0 }).send();
  if (!tx?.meta) throw new Error("The transaction landed but its details are not available yet.");
  const keys = [...tx.transaction.message.accountKeys, ...(tx.meta.loadedAddresses?.writable ?? []), ...(tx.meta.loadedAddresses?.readonly ?? [])];
  return engineEvents(keys, tx.meta.innerInstructions ?? []);
}
