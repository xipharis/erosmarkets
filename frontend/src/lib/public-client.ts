// CP12: `@/lib/public-client`. Shared modules read the engine through the EVM viem client
// (`readContract` / `multicall` / `getBlock`) by engine function name. On Solana the same calls are served for the
// reads the trading path needs, each from its Solana source and converted to the EVM ABI type of that function
// (`asEvm`), so the shared code and its checks run unchanged:
// - engine views (`previewOrder`, `previewRelease`, `previewAccount`, `accountRiskView`, `marketRiskView`,
//   `getSettlementStatus`, `activeProfile`, `bookDepth`) → the matching simulated `view_*` instruction;
// - `participantId(owner)` → the owner's TraderIndex PDA (0 when absent); `active`/`halted`/`work` → the market
//   account; `maxFills` → the book account; vault `freeAtoms(owner)` → the VaultAccount; mint `balanceOf(owner)` →
//   the owner's associated token account;
// - `getBlock` → the slot's header: number = slot, its block time and its real blockhash.
// A `blockNumber` is a minimum slot: Solana RPCs cannot read past state, so reads run at that slot or later and
// report the slot they ran at (`readPinned`/`canonicalRead` then compare it). Any other function, contract or
// client method fails loudly by name instead of returning an invented value.
import { address, getAddressEncoder, getProgramDerivedAddress, type Address, type Decoder, type Instruction } from "@solana/kit";
import { findAssociatedTokenPda, TOKEN_PROGRAM_ADDRESS } from "@solana-program/token";
import * as engine from "@eros/solana-clients/engine";
import { decodeEngineServiceState, getBookMaxFillsDecoder } from "@eros/solana-clients/layouts";
import type { PublicClient } from "viem";
import { chain } from "@/config/chain";
import { deployment, marketByEngine } from "@/config/deployment";
import { solanaManifest } from "@/config/solana";
import { asEvm, previewAccount } from "./solana/market-snapshot";
import { simulateView } from "./solana/simulate";
import { rpc } from "./solana/rpc";

type ReadArgs = { address: string; functionName: string; args?: readonly unknown[]; blockNumber?: bigint };
const unsupported = (what: string) => new Error(`EVM read not available on Solana: ${what}`);
const seed = (a: string) => Uint8Array.from(getAddressEncoder().encode(address(a)));
const b64 = (s: string) => Uint8Array.from(atob(s), (c) => c.charCodeAt(0));
const limbs = (xs: readonly bigint[]) => xs.reduce((acc, x, i) => acc | (BigInt(x) << BigInt(64 * i)), 0n);
const viewPayer = () => {
  const m = solanaManifest();
  return address(m.programs.engine.upgradeAuthority ?? m.configuration.governance);
};

async function account(key: Address, minSlot: bigint) {
  const r = await rpc.getAccountInfo(key, { encoding: "base64", commitment: "confirmed", minContextSlot: minSlot }).send();
  return { slot: BigInt(r.context.slot), value: r.value ? { owner: r.value.owner as string, data: b64(r.value.data[0]) } : null };
}
function refs(engineAddress: string) {
  const m = marketByEngine(engineAddress) as unknown as { engine: string; solana: { book: string; traders: string; observations: string; reserve: string } } | undefined;
  if (!m) throw new Error("This market is not part of the verified deployment.");
  const core = { market: address(m.engine), traders: address(m.solana.traders), observations: address(m.solana.observations), reserve: address(m.solana.reserve) };
  return { core, book: address(m.solana.book) };
}
const u32 = (v: unknown) => { const n = Number(v); if (!Number.isInteger(n) || n < 0 || n > 0xffffffff) throw new Error("Invalid trader id."); return n; };

async function readEngine({ address: target, functionName: fn, args = [], blockNumber = 0n }: ReadArgs): Promise<unknown> {
  const { core, book } = refs(target);
  const view = async <T,>(ix: Instruction, d: Decoder<T>) => (await simulateView(rpc as never, viewPayer(), [ix], d, { minContextSlot: blockNumber })).value;
  switch (fn) {
    case "previewOrder": return asEvm(fn, await view(engine.getViewPreviewOrderInstruction({ ...core, trader: u32(args[0]), side: Number(args[1]),
      limitTick: Number(args[2]), lots: BigInt(args[3] as bigint), reduceOnly: args[4] === true }), engine.getViewPreviewOrderReturnDecoder()));
    case "previewRelease": return asEvm(fn, await view(engine.getViewPreviewReleaseInstruction({ ...core, trader: u32(args[0]), atoms: BigInt(args[1] as bigint) }),
      engine.getViewPreviewReleaseReturnDecoder()));
    case "previewAccount": return previewAccount(rpc as never, viewPayer(), core, u32(args[0]), { minContextSlot: blockNumber });
    case "accountRiskView": return asEvm(fn, await view(engine.getViewAccountRiskInstruction({ ...core, trader: u32(args[0]) }), engine.getViewAccountRiskReturnDecoder()));
    case "marketRiskView": return asEvm(fn, await view(engine.getViewMarketRiskInstruction(core), engine.getViewMarketRiskReturnDecoder()));
    case "getSettlementStatus": return asEvm(fn, await view(engine.getViewSettlementStatusInstruction(core), engine.getViewSettlementStatusReturnDecoder()));
    case "activeProfile": return asEvm(fn, await view(engine.getViewActiveProfileInstruction(core), engine.getViewActiveProfileReturnDecoder()));
    case "bookDepth": return asEvm(fn, await view(engine.getViewBookDepthInstruction({ ...core, book }), engine.getViewBookDepthReturnDecoder()));
    case "participantId": {
      if (typeof args[0] !== "string") throw new Error("Invalid owner.");
      const [index] = await getProgramDerivedAddress({ programAddress: engine.EROS_ENGINE_PROGRAM_ADDRESS, seeds: ["trader", seed(core.market), seed(args[0])] });
      const a = await account(index, blockNumber);
      return a.value && a.value.owner === engine.EROS_ENGINE_PROGRAM_ADDRESS ? engine.getTraderIndexDecoder().decode(a.value.data).id : 0;
    }
    case "active": case "halted": case "work": {
      const a = await account(core.market, blockNumber);
      if (!a.value || a.value.owner !== engine.EROS_ENGINE_PROGRAM_ADDRESS) throw new Error("Market account not found for this deployment.");
      const svc = decodeEngineServiceState(engine.getMarketAccountDecoder().decode(a.value.data).engine);
      return fn === "work" ? svc.work : (fn === "active" ? svc.active : svc.halted) !== 0;
    }
    case "maxFills": {
      const a = await account(book, blockNumber);
      if (!a.value || a.value.owner !== engine.EROS_ENGINE_PROGRAM_ADDRESS) throw new Error("Book account not found for this deployment.");
      return getBookMaxFillsDecoder().decode(a.value.data);
    }
  }
  throw unsupported(fn);
}

async function readContract(p: ReadArgs): Promise<unknown> {
  const minSlot = p.blockNumber ?? 0n;
  if (p.address === deployment.risk.collateralVault && p.functionName === "freeAtoms" && typeof p.args?.[0] === "string") {
    const [vaultAccount] = await engine.findVaultAccountPda({ owner: address(p.args[0]) });
    const a = await account(vaultAccount, minSlot);
    return a.value && a.value.owner === engine.EROS_ENGINE_PROGRAM_ADDRESS ? limbs(engine.getVaultAccountDecoder().decode(a.value.data).freeAtoms) : 0n;
  }
  if (p.address === deployment.risk.collateralToken && p.functionName === "balanceOf" && typeof p.args?.[0] === "string") {
    const [ata] = await findAssociatedTokenPda({ owner: address(p.args[0]), mint: address(p.address), tokenProgram: TOKEN_PROGRAM_ADDRESS });
    const a = await account(ata, minSlot);
    return a.value && a.value.owner === TOKEN_PROGRAM_ADDRESS ? new DataView(a.value.data.buffer).getBigUint64(64, true) : 0n;
  }
  if (marketByEngine(p.address)) return readEngine(p);
  throw unsupported(`${p.functionName} on ${p.address}`);
}

async function getBlock(p: { blockNumber?: bigint; blockTag?: string } = {}) {
  const slot = p.blockNumber ?? BigInt(await rpc.getSlot({ commitment: p.blockTag === "latest" ? "confirmed" : "finalized" }).send());
  const block = await rpc.getBlock(slot, { commitment: "confirmed", transactionDetails: "none", rewards: false, maxSupportedTransactionVersion: 0 }).send();
  if (!block || block.blockTime === null) throw new Error("RPC slot has no block.");
  return { number: slot, timestamp: BigInt(block.blockTime), hash: block.blockhash as unknown as `0x${string}` };
}

const methods: Record<string, unknown> = {
  readContract,
  multicall: async ({ contracts, allowFailure = true, blockNumber }: { contracts: readonly ReadArgs[]; allowFailure?: boolean; blockNumber?: bigint }) => {
    const settled = await Promise.allSettled(contracts.map((c) => readContract({ ...c, blockNumber })));
    if (!allowFailure) return settled.map((r) => { if (r.status === "rejected") throw r.reason; return r.value; });
    return settled.map((r) => (r.status === "fulfilled" ? { status: "success", result: r.value } : { status: "failure", error: r.reason }));
  },
  getBlock,
  /** The address's SOL balance in lamports (the gas token's smallest unit, as wei is on EVM). */
  getBalance: async ({ address: owner }: { address: string }) => BigInt((await rpc.getBalance(address(owner), { commitment: "confirmed" }).send()).value),
  getBlockNumber: async () => (await getBlock()).number,
  getChainId: async () => chain.id,
};
export const client = new Proxy(methods, {
  get: (target, key) => (key === "then" ? undefined : key in target ? target[key as string] : () => { throw unsupported(String(key)); }),
}) as unknown as PublicClient;
