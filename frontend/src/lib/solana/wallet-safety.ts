// Solana wallet safety (CP12 task 2): the Solana counterpart of `lib/wallet-safety.ts`. A transaction is
// signed only if every instruction targets a manifest program or a standard program the app itself uses, its
// fee payer is the connected wallet, the RPC is the manifest's cluster, and the wallet returns the exact
// message it was given. `runWalletCalls` from the EVM module is chain-neutral and is reused unchanged.
import {
  getCompiledTransactionMessageDecoder, getTransactionDecoder, getTransactionEncoder,
  type ReadonlyUint8Array, type Transaction,
} from "@solana/kit";
import { COMPUTE_BUDGET_PROGRAM_ADDRESS } from "@solana-program/compute-budget";
import { SYSTEM_PROGRAM_ADDRESS } from "@solana-program/system";
import { ASSOCIATED_TOKEN_PROGRAM_ADDRESS, TOKEN_PROGRAM_ADDRESS } from "@solana-program/token";
import { OPENBOOK_V2_PROGRAM_ADDRESS } from "@eros/solana-clients/openbook";

type ManifestPrograms = { cluster: string; genesisHash: string; programs: Record<string, { address: string }> };

/** The programs an Eros transaction may call: the manifest's programs plus the standard ones the app uses. A
 * deployment with the native program also trades its YES/NO books on the pinned OpenBook v2 program (CP08 DEX; the id
 * is the generated client's, from solana/tests/fixtures/openbook-pin.json), CP12 task 7. */
export function allowedSolanaPrograms(manifest: ManifestPrograms): ReadonlySet<string> {
  return new Set([
    ...Object.values(manifest.programs).map((p) => p.address),
    COMPUTE_BUDGET_PROGRAM_ADDRESS, SYSTEM_PROGRAM_ADDRESS, TOKEN_PROGRAM_ADDRESS, ASSOCIATED_TOKEN_PROGRAM_ADDRESS,
    ...("native" in manifest.programs ? [OPENBOOK_V2_PROGRAM_ADDRESS] : []),
  ]);
}

/** Rejects a wire transaction that calls an unexpected program, is paid for by anyone but the wallet, or loads
 * accounts from a lookup table outside `lookupTables` (the deployment's verified tables; none allowed by default). */
export function assertSafeSolanaTransaction(wire: Uint8Array, { feePayer, allowed, lookupTables = new Set<string>() }:
  { feePayer: string; allowed: ReadonlySet<string>; lookupTables?: ReadonlySet<string> }) {
  const keys = assertAllowedPrograms(wire, allowed);
  if (keys[0] !== feePayer) throw new Error("Transaction fee payer is not the connected wallet. Nothing was signed.");
  const message = getCompiledTransactionMessageDecoder().decode(getTransactionDecoder().decode(wire).messageBytes);
  const lookups = message.version === 0 ? (message as { addressTableLookups?: readonly { lookupTableAddress: string }[] }).addressTableLookups ?? [] : [];
  if (lookups.some((l) => !lookupTables.has(l.lookupTableAddress))) throw new Error("Transaction uses an unknown address lookup table. Nothing was signed.");
}

/** Every instruction targets an allowed program (program ids are static keys); returns the static keys. */
export function assertAllowedPrograms(wire: Uint8Array, allowed: ReadonlySet<string>): readonly string[] {
  const tx = getTransactionDecoder().decode(wire);
  const message = getCompiledTransactionMessageDecoder().decode(tx.messageBytes);
  // Wallets and the app build legacy or v0 messages; anything else is not signed.
  if (message.version !== "legacy" && message.version !== 0) throw new Error("Unsupported transaction version. Nothing was signed.");
  const keys = message.staticAccounts;
  for (const ix of message.instructions) {
    // Program ids must be static keys (never loaded from a lookup table).
    const program = keys[ix.programAddressIndex];
    if (program === undefined || !allowed.has(program)) {
      throw new Error("Transaction calls an unexpected program. Nothing was signed.");
    }
  }
  return keys;
}

/** The wallet may add signatures and set its own fee, nothing else: the message must be byte-identical except for the
 * values of Compute Budget instructions the app already placed (owner, 2026-12-07: Solflare rewrites the stated
 * compute-unit price/limit before signing). The fee payer must have signed. */
export function assertWalletKeptMessage(sent: Transaction, signedWire: Uint8Array) {
  const signed = getTransactionDecoder().decode(signedWire);
  const a = sent.messageBytes, b = signed.messageBytes;
  if (a.length !== b.length || a.some((x, i) => x !== b[i])) {
    let change: string | null | undefined;
    try { change = messageChange(a, b); } catch { change = undefined; }
    if (change !== null) throw new Error(`The wallet changed the transaction${change ? ` (${change})` : ""}. It was not sent.`);
  }
  const payer = Object.keys(sent.signatures)[0] as keyof typeof signed.signatures | undefined;
  if (!payer || !signed.signatures[payer]) throw new Error("The wallet has not signed the transaction. It was not sent.");
}

const PROGRAM_NAMES: Record<string, string> = {
  [COMPUTE_BUDGET_PROGRAM_ADDRESS]: "the Compute Budget program", [SYSTEM_PROGRAM_ADDRESS]: "the System program",
  [TOKEN_PROGRAM_ADDRESS]: "the Token program", [ASSOCIATED_TOKEN_PROGRAM_ADDRESS]: "the Associated Token program",
};
/** SetComputeUnitLimit and SetComputeUnitPrice: the only instructions whose value a wallet may change. */
const FEE_KINDS = new Set([2, 3]);

/** `null` when the only differences are fee values in Compute Budget instructions; otherwise what changed, in words, so a
 * refused wallet can be told apart from a broken app. */
function messageChange(sentBytes: Transaction["messageBytes"], signedBytes: Transaction["messageBytes"]): string | null {
  const decode = getCompiledTransactionMessageDecoder();
  const [a, b] = [decode.decode(sentBytes), decode.decode(signedBytes)];
  if (a.version === 1 || b.version === 1 || a.version !== b.version) return "it changed the transaction format";
  const programs = (m: typeof a & { version: "legacy" | 0 }): string[] =>
    m.instructions.map((ix) => m.staticAccounts[ix.programAddressIndex] as string);
  const [pa, pb] = [programs(a), programs(b)];
  const name = (p: string) => PROGRAM_NAMES[p] ?? `program ${p}`;
  const list = (ps: string[]) => [...new Set(ps)].map(name).join(", ");
  const added = pb.filter((p, i) => pb.slice(0, i + 1).filter((x) => x === p).length > pa.filter((x) => x === p).length);
  const removed = pa.filter((p, i) => pa.slice(0, i + 1).filter((x) => x === p).length > pb.filter((x) => x === p).length);
  if (added.length) return `it added ${added.length === 1 ? "an instruction" : `${added.length} instructions`} for ${list(added)}`;
  if (removed.length) return `it removed ${removed.length === 1 ? "an instruction" : `${removed.length} instructions`} for ${list(removed)}`;
  if (pa.some((p, i) => p !== pb[i])) return "it reordered the instructions";
  if (a.staticAccounts[0] !== b.staticAccounts[0]) return "it changed the fee payer";
  if (a.lifetimeToken !== b.lifetimeToken) return "it changed the recent blockhash";
  const json = (v: unknown) => JSON.stringify(v ?? null);
  const lookups = (m: typeof a) => (m.version === 0 ? (m as { addressTableLookups?: unknown }).addressTableLookups : undefined);
  if (json(a.header) !== json(b.header) || json(a.staticAccounts) !== json(b.staticAccounts) || json(lookups(a)) !== json(lookups(b)))
    return "it changed the account list";
  const same = (x: ReadonlyUint8Array | undefined, y: ReadonlyUint8Array | undefined) =>
    (x?.length ?? 0) === (y?.length ?? 0) && (x ?? []).every((v, i) => v === y![i]);
  const changed = pa.filter((p, i) => {
    const [x, y] = [a.instructions[i], b.instructions[i]];
    if (json(x.accountIndices) !== json(y.accountIndices)) return true;
    if (same(x.data, y.data)) return false;
    // A fee value may differ; the instruction's kind may not.
    return !(p === COMPUTE_BUDGET_PROGRAM_ADDRESS && x.data?.[0] === y.data?.[0] && FEE_KINDS.has(x.data?.[0] ?? -1));
  });
  return changed.length ? `it changed the instruction${changed.length === 1 ? "" : "s"} for ${list(changed)}` : null;
}

export const solanaWireBytes = (tx: Transaction) => new Uint8Array(getTransactionEncoder().encode(tx));

/** The RPC must serve the manifest's cluster; a wallet that reports its chain must report the same one. */
export function assertSolanaCluster(manifest: ManifestPrograms, { rpcGenesisHash, walletChain }: { rpcGenesisHash: string; walletChain?: string }) {
  if (rpcGenesisHash !== manifest.genesisHash) throw new Error("The Solana RPC is on another cluster than this deployment.");
  if (walletChain !== undefined && walletChain !== `solana:${manifest.cluster}`) {
    throw new Error(`Switch your wallet to the Solana ${manifest.cluster} cluster before continuing.`);
  }
}

export type SolanaWalletSnapshot = { address?: string; chain?: string; walletId?: string; ready: boolean; version: number };

/** `createWalletGuard` for Solana: base58 addresses compare exactly (they are case-sensitive). */
export function createSolanaWalletGuard(read: () => SolanaWalletSnapshot, account: string, chain: string) {
  const initial = read();
  if (!initial.ready || !initial.walletId || initial.address !== account) {
    throw new Error("Select a connected wallet before continuing.");
  }
  if (initial.chain !== chain) throw new Error(`Switch your wallet to ${chain.replace("solana:", "Solana ")} before continuing.`);
  let changed = false;
  const observe = () => {
    const next = read();
    changed ||= !next.ready || next.address !== initial.address || next.walletId !== initial.walletId
      || next.chain !== initial.chain || next.version !== initial.version;
  };
  return {
    initial,
    observe,
    assertCurrent() {
      observe();
      if (changed) throw new Error("Wallet or network changed. Remaining steps were stopped. Review your balances before retrying.");
    },
  };
}
