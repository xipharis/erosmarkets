// CP12 task 4: the Solana counterpart of `useTx().run`'s call loop, free of React so it runs on a validator in tests.
// Each EVM-shaped call description from `trader-sdk.ts` becomes one engine instruction, sent through `send.ts`
// (simulate before the wallet is asked, CU from simulation, wallet safety on the exact bytes, explicit
// re-broadcast, finality). Calls run strictly in order and stop at the first failure; completed steps are reported.
// - `approve` is skipped: on Solana the deposit instruction moves tokens with the owner's own signature.
// - `mint` (test collateral) is the faucet API, not a wallet transaction (CP07's faucet instruction exists only in
//   the oracle's testnet build).
// - Each call's `validate(slot)` runs before simulation, as on EVM (the ticket's "preview still admits this exact
//   size" and the funding gate read through the Solana `client`); the engine re-checks everything in simulation.
// - Delegated (background) trading is CP12 task 8 and is refused until configured.
import { address, createNoopSigner, type AddressesByLookupTableAddress, type Instruction, type Signature } from "@solana/kit";
import { findAssociatedTokenPda, TOKEN_PROGRAM_ADDRESS } from "@solana-program/token";
import * as engine from "@eros/solana-clients/engine";
import { sendSolanaTransaction, type SendRpc, type SolanaSendPhase } from "./send";
import { solanaTrader, type SolanaMarketAccounts } from "./trader";
import { transactionEngineEvents, type EngineEvent, type TransactionRpc } from "./events";

/** `validate(slot)`: the caller's own pre-sign check (EVM: `validate(block)`), run at the current confirmed slot. */
export type SolanaCall = { address: string; functionName: string; args?: readonly unknown[]; label: string; validate?: (slot: bigint) => Promise<void>;
  /** Prebuilt instructions, sent as one transaction (resolution actions; spot trading, e.g. create the token account
   * then trade); they still go through simulation, wallet-safety and finality. */
  build?: () => Promise<Instruction | readonly Instruction[]> };
export type CallContext = {
  rpc: SendRpc & TransactionRpc;
  manifest: { cluster: string; genesisHash: string; programs: Record<string, { address: string }> };
  /** Verified markets by engine (market account) address. */
  markets: ReadonlyMap<string, SolanaMarketAccounts>;
  mint: string; vault: string; owner: string;
  guard: { assertCurrent(): void };
  signTransaction: (wire: Uint8Array, silent: boolean) => Promise<Uint8Array>;
  instant?: (call: SolanaCall) => boolean;
  /** Test collateral (the `mint` call). */
  faucet?: (owner: string) => Promise<void>;
  onState?: (s: { step: string; phase: SolanaSendPhase | "preflight"; signature?: Signature }) => void;
  /** Verified lookup tables and the priority-fee cap, passed to `send.ts`. */
  lookupTables?: AddressesByLookupTableAddress;
  maxPriorityFeeMicroLamports?: bigint;
};
export type CallResult = { signature?: Signature; label: string; events: EngineEvent[]; call: SolanaCall };


function marketFor(ctx: CallContext, engineAddress: unknown) {
  const m = typeof engineAddress === "string" ? ctx.markets.get(engineAddress) : undefined;
  if (!m) throw new Error("This market is not part of the verified deployment.");
  return m;
}
const atoms = (v: unknown) => { if (typeof v !== "bigint" || v <= 0n) throw new Error("Enter an amount greater than zero."); return v; };

/** The engine instruction for one call; `undefined` for a step that has nothing to sign on Solana. */
export async function callInstruction(ctx: CallContext, call: SolanaCall): Promise<Instruction | readonly Instruction[] | undefined> {
  if (call.build) return call.build();
  const owner = createNoopSigner(address(ctx.owner)), mint = address(ctx.mint);
  const args = call.args ?? [];
  const custodyMarket = ctx.markets.values().next().value; // custody instructions use no market account
  const trader = async (m: SolanaMarketAccounts) => solanaTrader(m, owner, mint);
  const isVault = call.address === ctx.vault;
  switch (call.functionName) {
    case "approve": if (call.address !== ctx.mint || args[0] !== ctx.vault) break; return undefined;
    case "deposit": if (!isVault || !custodyMarket) break; return (await trader(custodyMarket)).deposit(atoms(args[0]));
    case "withdraw": if (!isVault || !custodyMarket) break; return (await trader(custodyMarket)).withdraw(atoms(args[0]));
    case "allocate": if (!isVault || args[2] !== false) break; return (await trader(marketFor(ctx, args[0]))).allocate(atoms(args[1]));
    case "release": return (await trader(marketFor(ctx, call.address))).release(atoms(args[0]));
    case "cancel": return (await trader(marketFor(ctx, call.address))).cancel(Number(args[0]));
    case "cancelAll": return (await trader(marketFor(ctx, call.address))).cancelAll();
    case "placeOrder": {
      const p = args[0] as { kind: number; isBuy: boolean; reduceOnly: boolean; tick: number; size: bigint; maxFills: number; expiryBlock: number | bigint };
      return (await trader(marketFor(ctx, call.address))).placeOrder({ kind: p.kind, isBuy: p.isBuy, reduceOnly: p.reduceOnly, tick: p.tick,
        size: p.size, maxFills: p.maxFills, expirySlot: BigInt(p.expiryBlock) });
    }
    case "claim": {
      if (!isVault || args[1] !== ctx.owner) break;
      const t = await trader(marketFor(ctx, args[0]));
      const [ownerToken] = await findAssociatedTokenPda({ owner: owner.address, mint, tokenProgram: TOKEN_PROGRAM_ADDRESS });
      return engine.getClaimInstruction({ ...t.core, owner, global: (await engine.findGlobalPda())[0],
        collateralVault: (await engine.findCollateralVaultPda())[0], vaultToken: (await engine.findVaultTokenPda())[0], mint, ownerToken });
    }
  }
  throw new Error(`${call.label}: this action is not available on Solana yet.`);
}

export async function runSolanaCalls(ctx: CallContext, calls: readonly SolanaCall[]): Promise<CallResult[]> {
  const done: CallResult[] = [];
  for (const call of calls) {
    try { await runOne(ctx, call, done); }
    catch (e) { throw Object.assign(e instanceof Error ? e : new Error(String(e)), { completed: [...done], step: call.label }); }
  }
  return done;
}

async function runOne(ctx: CallContext, call: SolanaCall, done: CallResult[]) {
    ctx.guard.assertCurrent();
    if (call.functionName === "mint") {
      if (!ctx.faucet || call.address !== ctx.mint) throw new Error(`${call.label}: test collateral is not available on this network.`);
      ctx.onState?.({ step: `Requesting ${call.label}`, phase: "preflight" });
      await ctx.faucet(ctx.owner);
      done.push({ label: call.label, events: [], call });
      return;
    }
    ctx.onState?.({ step: `Simulating ${call.label}`, phase: "preflight" });
    const ix = await callInstruction(ctx, call);
    if (!ix) return;
    if (call.validate) await call.validate(BigInt(await (ctx.rpc as unknown as { getSlot(c: object): { send(): Promise<bigint> } }).getSlot({ commitment: "confirmed" }).send()));
    ctx.guard.assertCurrent();
    const silent = ctx.instant?.(call) ?? false;
    const sent = await sendSolanaTransaction({ rpc: ctx.rpc, manifest: ctx.manifest, owner: address(ctx.owner), guard: ctx.guard,
      signTransaction: (wire) => ctx.signTransaction(wire, silent), instructions: Array.isArray(ix) ? ix : [ix as Instruction], waitFor: "finalized",
      lookupTables: ctx.lookupTables, maxPriorityFeeMicroLamports: ctx.maxPriorityFeeMicroLamports,
      onPhase: (phase) => ctx.onState?.({ phase, step: phase === "signing" ? `Confirm ${call.label} in your wallet`
        : phase === "simulating" ? `Simulating ${call.label}` : `${call.label}: waiting for finality` }) });
    ctx.onState?.({ step: `${call.label}: waiting for finality`, phase: "finalized", signature: sent.signature });
    done.push({ signature: sent.signature, label: call.label, events: await transactionEngineEvents(ctx.rpc, sent.signature), call });
}
