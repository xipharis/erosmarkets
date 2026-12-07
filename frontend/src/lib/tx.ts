"use client";
// CP12 task 4: `@/lib/tx`. Same exports and state machine as `lib/tx.ts` (`useTx` → idle /
// pending / sent / done / error with completed steps and phase), so the ticket, funding, open-orders and claim
// controls are unchanged. Calls run through `run-calls.ts` (→ `send.ts`); the order summary is read from the
// landed transaction's engine events, which carry the same names and fields as the EVM logs.
import { useRef, useState } from "react";
import { useQueryClient } from "@tanstack/react-query";
import type { Address, Hash, Hex } from "viem";
import { chain } from "@/config/chain";
import { deployment, markets } from "@/config/deployment";
import { SOLANA_MAX_PRIORITY_FEE_MICROLAMPORTS, solanaManifest } from "@/config/solana";
import { ensureDeployment } from "@/lib/deployment-check";
import { useWalletSession } from "@/components/wallet-session";
import { useSolanaSigner } from "@/components/solana/privy-provider";
import { rememberOrders } from "./orders";
import { instantAllowed } from "./instant-calls";
import { ledgerFlow, recordFlow } from "./money-ledger";
import { revertMessage } from "./transaction-errors";
import { rpc } from "./solana/rpc";
import { runSolanaCalls, type CallResult, type SolanaCall } from "./solana/run-calls";
import type { DelegatedIntent } from "./delegated-intent";
import { privyRequest } from "./privy-api";
import { sendSolanaDelegated, solanaDelegatedIntent, type SolanaDelegatedResult } from "./solana/delegated";

/** A saved delegated request awaiting recovery (`useTx().recovery`); none is saved across page loads on Solana yet. */
type DelegatedAttempt = {
  version: 1; chainId: number; body: DelegatedIntent; calldata: Hex;
  connectorUid: string; sessionVersion: number; createdAt: number; hash?: Hex;
};
export { revertMessage } from "./transaction-errors";
export { summarizeOrder } from "./solana/order-summary";

type TxPhase = "preflight" | "signature" | "confirmation" | "post-confirmation";
type CompletedStep = { hash: Hash; label: string };
export type TxState =
  | { status: "idle" }
  | { status: "pending"; step: string }
  | { status: "sent"; hash: Hash; step: string }
  | { status: "done"; hash: Hash; summary: string; tone: "bid" | "ask" | "neutral" }
  | { status: "error"; message: string; hash?: Hash; step?: string; phase?: TxPhase; completed?: CompletedStep[] };
type Call = SolanaCall & { abi?: unknown; account?: Address; chainId?: number };
type Summary = { summary: string; tone: "bid" | "ask" | "neutral" };

const PHASE: Record<string, TxPhase> = { preflight: "preflight", simulating: "preflight", signing: "signature", sending: "confirmation",
  confirmed: "confirmation", finalized: "post-confirmation" };
type SolanaRefs = { book: string; traders: string; observations: string; reserve: string };
const marketMap = () => new Map(markets.map((m) => {
  const s = (m as unknown as { solana: SolanaRefs }).solana;
  return [m.engine as string, { engine: m.engine as string, book: s.book, traders: s.traders, observations: s.observations, reserve: s.reserve }] as const;
}));
async function faucet(owner: string) {
  const r = await fetch("/api/solana-faucet", { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ address: owner, kind: "usdc" }) });
  if (!r.ok) throw new Error(((await r.json().catch(() => ({}))) as { error?: string }).error ?? "Test collateral is not available right now.");
}

export function useTx() {
  const qc = useQueryClient();
  const { getSnapshot, instant } = useWalletSession();
  const signer = useSolanaSigner();
  const running = useRef(false);
  const [result, setResult] = useState<{ scope: string; state: TxState }>({ scope: "", state: { status: "idle" } });
  const current = getSnapshot();
  const scope = `${current.address}:${current.connectorUid}:${current.version}`;
  const state: TxState = result.scope === scope ? result.state : { status: "idle" };
  /** Delegated requests are reconciled until final inside run(); none is saved across page loads on Solana yet. */
  const recovery = undefined as DelegatedAttempt | undefined;

  async function run(account: Address, calls: Call[], summarize?: (events: readonly unknown[]) => Summary, delegated?: { previewBlock: bigint }): Promise<boolean> {
    if (running.current) return false;
    running.current = true;
    const setState = (s: TxState) => setResult({ scope, state: s });
    let terminal: TxState | undefined, landed = false, phase: TxPhase | undefined, sig: Hash | undefined;
    try {
      if (delegated) {
        // CP12 task 8: the Privy trading permission signs on the server (CP10 automation); the wallet is not asked.
        const c = calls[0];
        if (calls.length !== 1 || !c || !["placeOrder", "cancel", "cancelAll"].includes(c.functionName)) throw new Error("This action requires wallet confirmation.");
        const s0 = getSnapshot();
        if (!s0.ready || s0.address !== account) throw new Error("Select a connected wallet before continuing.");
        await ensureDeployment(c.address);
        const intent = solanaDelegatedIntent(account, c, delegated.previewBlock, crypto.randomUUID());
        const r = await sendSolanaDelegated((body) => privyRequest<SolanaDelegatedResult>("/api/trade", body), intent, (step, signature) => {
          if (signature) { sig = signature as unknown as Hash; landed = true; setState({ status: "sent", hash: sig, step }); }
          else setState({ status: "pending", step });
        });
        landed = true;
        terminal = { status: "done", hash: (r.signature ?? "") as unknown as Hash, summary: `${c.label} confirmed`, tone: "neutral" };
        return true;
      }
      const initial = getSnapshot();
      if (!initial.ready || !initial.address || initial.address !== account || !signer || signer.address !== account)
        throw new Error("Select a connected wallet before continuing.");
      for (const c of calls) if (c.account && c.account !== account) throw new Error("Transaction belongs to a different wallet or network.");
      const guard = { assertCurrent() {
        const s = getSnapshot();
        if (!s.ready || s.address !== initial.address || s.version !== initial.version || s.connectorUid !== initial.connectorUid)
          throw new Error("Wallet or network changed. Remaining steps were stopped. Review your balances before retrying.");
      } };
      // As on EVM: every target (and the market named by `allocate`) is verified against the reviewed deployment
      // before anything is signed; the verification also re-reads the lookup tables used below.
      const targets = new Set(calls.flatMap((c) => [c.address, ...(c.functionName === "allocate" && typeof c.args?.[0] === "string" ? [c.args[0]] : [])]));
      await Promise.all([...targets].map((t) => ensureDeployment(t)));
      guard.assertCurrent();
      const m = solanaManifest();
      const tables = (m as unknown as { addressLookupTables?: { address: string; addresses: string[] }[] }).addressLookupTables ?? [];
      const done = await runSolanaCalls({
        lookupTables: Object.fromEntries(tables.map((t) => [t.address, t.addresses])) as never,
        maxPriorityFeeMicroLamports: SOLANA_MAX_PRIORITY_FEE_MICROLAMPORTS,
        rpc: rpc as never, manifest: m, markets: marketMap(), mint: deployment.risk.collateralToken, vault: deployment.risk.collateralVault,
        owner: account, guard, signTransaction: (wire, silent) => signer.signTransaction(wire, silent),
        instant: (c) => instant && instantAllowed(c), faucet,
        onState: (s) => {
          phase = PHASE[s.phase];
          if (s.signature) { sig = s.signature as unknown as Hash; landed = true; setState({ status: "sent", hash: sig, step: s.step }); }
          else setState({ status: "pending", step: s.step });
        },
      }, calls);
      afterLanding(account, done);
      const last = [...done].reverse().find((d) => d.signature);
      const events = done.flatMap((d) => d.events);
      const out = summarize ? summarize(events) : { summary: `${calls[calls.length - 1]?.label ?? "Transaction"} confirmed`, tone: "neutral" as const };
      terminal = { status: "done", hash: (last?.signature ?? "") as unknown as Hash, ...out };
    } catch (e) {
      const err = e as Error & { completed?: CallResult[]; step?: string };
      if (err.completed) afterLanding(account, err.completed);
      const completed = (err.completed ?? []).filter((d) => d.signature).map((d) => ({ hash: d.signature as unknown as Hash, label: d.label }));
      if (completed.length) landed = true;
      const failedStepLanded = sig && !completed.some((c) => c.hash === sig);
      terminal = { status: "error", message: revertMessage(e), ...(failedStepLanded ? { hash: sig } : {}),
        ...(err.step ? { step: err.step, phase } : {}), ...(completed.length ? { completed } : {}) };
    } finally {
      running.current = false;
      if (terminal) setState(terminal);
      if (landed) void qc.invalidateQueries().catch(() => {});
    }
    return terminal?.status === "done";
  }

  function afterLanding(account: string, done: readonly CallResult[]) {
    for (const d of done) {
      if (!d.signature) continue;
      const flow = ledgerFlow(d.call);
      if (flow) { recordFlow(window.localStorage, chain.id, flow.engine, account, flow.atoms, Date.now()); window.dispatchEvent(new Event("eros:ledger")); }
      const placed = d.events.filter((e) => e.eventName === "OrderPlaced").map((e) => Number(e.args.id));
      if (placed.length) rememberOrders(chain.id, d.call.address, account, placed);
    }
  }

  async function recover(_account: Address) {
    setResult({ scope, state: { status: "error", message: "No saved trading request remains. Review the order before submitting." } });
  }
  return { state, run, recovery, recover, reset: () => setResult({ scope, state: { status: "idle" } }) };
}
