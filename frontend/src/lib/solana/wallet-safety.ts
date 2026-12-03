// Solana wallet safety (CP12 task 2): the Solana counterpart of `lib/wallet-safety.ts`. A transaction is
// signed only if every instruction targets a manifest program or a standard program the app itself uses, its
// fee payer is the connected wallet, the RPC is the manifest's cluster, and the wallet returns the exact
// message it was given. `runWalletCalls` from the EVM module is chain-neutral and is reused unchanged.
import {
  getCompiledTransactionMessageDecoder, getTransactionDecoder, getTransactionEncoder,
  type Transaction,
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

/** The wallet may only add signatures: the message must be byte-identical and the fee payer must have signed. */
export function assertWalletKeptMessage(sent: Transaction, signedWire: Uint8Array) {
  const signed = getTransactionDecoder().decode(signedWire);
  const a = sent.messageBytes, b = signed.messageBytes;
  if (a.length !== b.length || a.some((x, i) => x !== b[i])) {
    throw new Error("The wallet changed the transaction. It was not sent.");
  }
  const payer = Object.keys(sent.signatures)[0] as keyof typeof signed.signatures | undefined;
  if (!payer || !signed.signatures[payer]) throw new Error("The wallet has not signed the transaction. It was not sent.");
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
