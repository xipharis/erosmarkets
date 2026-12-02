// Solana pinned reads (CP12 task 3): the counterpart of `lib/pinned-read.ts`. An EVM read pins a block number;
// a Solana RPC can only read the present, so every account a render needs is fetched in one
// `getMultipleAccounts` batch, which the RPC answers at a single slot. A batch larger than one call is split;
// later calls require the first call's slot (`minContextSlot`), and if the chain moved in between, the whole
// batch is read again at the newer slot. Slots shown to a user never go backwards.
import type { Address, Base64EncodedDataResponse, Slot, UnixTimestamp } from "@solana/kit";

export interface SolanaPinnedRead<T> { value: T; slot: bigint; timestamp: bigint }
export type SolanaAccount = { lamports: bigint; owner: Address; data: Uint8Array; executable: boolean };

type AccountInfo = { lamports: bigint; owner: Address; data: Base64EncodedDataResponse; executable: boolean } | null;
/** The two RPC methods used (a `@solana/kit` RPC satisfies this). */
export interface PinnedReadRpc {
  getMultipleAccounts(addresses: Address[], config: { encoding: "base64"; commitment: "confirmed"; minContextSlot?: Slot }):
    { send(): Promise<{ context: { slot: Slot }; value: readonly AccountInfo[] }> };
  getBlockTime(slot: Slot): { send(): Promise<UnixTimestamp | null> };
}

/** RPC limit for `getMultipleAccounts`. */
const MAX_PER_CALL = 100;
const decode = (a: AccountInfo): SolanaAccount | null => a && ({
  lamports: BigInt(a.lamports), owner: a.owner, executable: a.executable,
  data: Uint8Array.from(atob(a.data[0]), (c) => c.charCodeAt(0)),
});

export function createSolanaPinnedReader(rpc: PinnedReadRpc, { maxPerCall = MAX_PER_CALL, waitMs = 16, maxAttempts = 4 }:
  { maxPerCall?: number; waitMs?: number; maxAttempts?: number }) {
  let shown = 0n; // the newest slot already returned: later reads never show an older chain
  let queue: { address: Address; ok: (r: SolanaPinnedRead<SolanaAccount | null>) => void; fail: (e: unknown) => void }[] = [];
  let timer: ReturnType<typeof setTimeout> | undefined;

  async function readAccounts(addresses: readonly Address[]): Promise<SolanaPinnedRead<(SolanaAccount | null)[]>> {
    let min = shown;
    for (let attempt = 0; attempt < maxAttempts; attempt++) {
      let slot: bigint | undefined;
      const value: AccountInfo[] = [];
      for (let i = 0; i < Math.max(addresses.length, 1) && (slot === undefined || i < addresses.length); i += maxPerCall) {
        const res = await rpc.getMultipleAccounts(addresses.slice(i, i + maxPerCall), {
          encoding: "base64", commitment: "confirmed", ...(min > 0n ? { minContextSlot: min as Slot } : {}),
        }).send();
        const at = BigInt(res.context.slot);
        if (slot === undefined) slot = at;
        else if (at !== slot) { slot = undefined; min = at; break; } // the chain moved mid-read: start over at `at`
        value.push(...res.value);
        min = at;
      }
      if (slot === undefined) continue;
      const time = await rpc.getBlockTime(slot as Slot).send();
      if (time === null) throw new Error("Read slot has no block time. Refresh and retry.");
      if (slot > shown) shown = slot;
      return { value: value.map(decode), slot, timestamp: BigInt(time) };
    }
    throw new Error("The chain kept moving during the read. Refresh and retry.");
  }

  /** Accounts requested in the same render (within `waitMs`) are read together at one slot. */
  function readAccount(address: Address): Promise<SolanaPinnedRead<SolanaAccount | null>> {
    return new Promise((ok, fail) => {
      queue.push({ address, ok, fail });
      timer ??= setTimeout(async () => {
        const batch = queue;
        queue = []; timer = undefined;
        try {
          const r = await readAccounts(batch.map((b) => b.address));
          batch.forEach((b, i) => b.ok({ value: r.value[i]!, slot: r.slot, timestamp: r.timestamp }));
        } catch (e) { batch.forEach((b) => b.fail(e)); }
      }, waitMs);
    });
  }

  return { readAccounts, readAccount, get shownSlot() { return shown; } };
}

/** `pinnedReadCurrent` for slots: not ahead of the slot on screen, and its block is at most 30 s old. */
export function solanaPinnedReadCurrent(data: SolanaPinnedRead<unknown> | undefined, currentSlot: bigint | undefined, now = Date.now()) {
  if (!data || currentSlot === undefined || data.slot > currentSlot) return false;
  const age = now - Number(data.timestamp) * 1000;
  return age >= -5000 && age <= 30000;
}
