"use client";
// CP12 task 7: `@/lib/native`: a native market's outcome vault (counterpart of the
// NativeOutcomeVault reads). Vault, mints and engine are checked against the verified manifest binding; issuance is
// the native program's own `view_issuance_open`. Redeemable value uses the same single floor as the program's
// `view_redeem_value` (YES·p + NO·(1−p), p in WAD).
import { useQuery } from "@tanstack/react-query";
import { address, getBooleanDecoder, getU256Decoder } from "@solana/kit";
import type { Address } from "viem";
import { findAssociatedTokenPda, getTokenDecoder, TOKEN_PROGRAM_ADDRESS } from "@solana-program/token";
import * as native from "@eros/solana-clients/native";
import { solanaManifest } from "@/config/solana";
import { nativeBinding, nativeBindingForTarget, nativeBindingForVault, type NativeBinding } from "@/config/native";
import { readPinnedAccounts } from "./reads";
import { simulateView } from "./solana/simulate";
import { rpc } from "./solana/rpc";

export type NativeSnapshot = {
  binding: NativeBinding & { engine: Address }; block: bigint;
  resolved: boolean; payoutYesWad: bigint; outstandingSets: bigint; totalRedeemed: bigint; issuanceOpen: boolean;
  wallet?: { yes: bigint; no: bigint; redeemable: bigint };
};
const WAD = 10n ** 18n, u256 = (b: ArrayLike<number>) => getU256Decoder().decode(Uint8Array.from(b as number[]));

export async function ensureNativeVault(vault: string): Promise<void> {
  if (!nativeBindingForVault(vault)) throw new Error("This vault is not part of the verified deployment.");
}
export async function ensureNativeTarget(target: string): Promise<void> {
  if (!nativeBindingForTarget(target)) throw new Error("This address is not part of the verified deployment.");
}

export async function readNative(engine: string, owner: string | undefined, _block: bigint): Promise<NativeSnapshot | undefined> {
  const found = nativeBinding(engine);
  if (!found) return undefined;
  const binding = { ...(found as NativeBinding), engine: found.engine };
  const who = owner ? address(owner) : undefined;
  const atas = who ? await Promise.all([binding.yesToken, binding.noToken].map(async (m) =>
    (await findAssociatedTokenPda({ owner: who, mint: address(m), tokenProgram: TOKEN_PROGRAM_ADDRESS }))[0])) : [];
  const r = await readPinnedAccounts([address(binding.vault), ...atas]);
  const a = r.value[0];
  if (!a || a.owner !== native.EROS_NATIVE_PROGRAM_ADDRESS) throw new Error("The outcome vault is missing.");
  const v = native.getOutcomeVaultDecoder().decode(a.data);
  if (v.engine !== engine || v.yes !== binding.yesToken || v.no !== binding.noToken) throw new Error("The outcome vault does not match the verified deployment.");
  const m = solanaManifest();
  const issuanceOpen = (await simulateView(rpc as never, address(m.programs.engine.upgradeAuthority ?? m.configuration.governance),
    [native.getViewIssuanceOpenInstruction({ vault: address(binding.vault), market: address(engine) })], getBooleanDecoder())).value;
  const payoutYesWad = u256(v.payoutYesWad);
  const snap: NativeSnapshot = { binding: binding as NativeSnapshot["binding"], block: r.slot, resolved: v.resolved, payoutYesWad,
    outstandingSets: u256(v.outstandingSets), totalRedeemed: u256(v.totalRedeemedAtoms), issuanceOpen };
  if (who) {
    const bal = (i: number) => { const t = r.value[1 + i]; return t && t.owner === TOKEN_PROGRAM_ADDRESS ? getTokenDecoder().decode(t.data).amount : 0n; };
    const yes = bal(0), no = bal(1);
    snap.wallet = { yes, no, redeemable: v.resolved ? (yes * payoutYesWad + no * (WAD - payoutYesWad)) / WAD : 0n };
  }
  return snap;
}

export function useNative(engine: string, owner: string | undefined, block: bigint | undefined) {
  return useQuery({ queryKey: ["native", engine, owner], enabled: !!nativeBinding(engine) && block !== undefined,
    queryFn: () => readNative(engine, owner, block!), refetchInterval: 8000 });
}

/** One oracle, engine or vault event in a market's resolution history. */
export type ResolutionEvent = { source: "oracle" | "engine" | "vault"; kind: string; block: number; logIndex: number; timestamp: number; txHash: string; args: Record<string, string | number | boolean | string[]> };

/** Resolution history is not indexed on Solana yet: the route answers "not available" and the story shows current state. */
export function useResolutionEvents(engine: string) {
  return useQuery({ queryKey: ["resolution-events", engine], refetchInterval: 15000, retry: 2,
    queryFn: async ({ signal }) => {
      const response = await fetch(`/api/resolution-events/${engine}`, { signal, cache: "no-store" });
      if (!response.ok) throw new Error("Resolution history unavailable.");
      return (await response.json()) as { through: number; events: never[] };
    } });
}
