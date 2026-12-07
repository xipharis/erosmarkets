"use client";
// CP12 tasks 2 and 6: the Solana build's `@/components/wallet-tools`. Same sections and markup as the EVM panel:
// gas balance and where to get it (SOL airdrop on localnet/devnet), the test USDC faucet, instant trading and
// Privy wallet export, and background permissions (task 8: grant or revoke the Privy Solana signers; "not
// configured" until the signer and policy ids and the automation service are set up).
import { useState } from "react";
import { useExportWallet } from "@privy-io/react-auth/solana";
import { useSigners } from "@privy-io/react-auth";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { address as toAddress } from "@solana/kit";
import { findAssociatedTokenPda, TOKEN_PROGRAM_ADDRESS } from "@solana-program/token";
import { deployment } from "@/config/deployment";
import { chainCopy } from "@/config/solana-chain";
import { usePermissions } from "@/lib/privy-api";
import { PendingState } from "../feedback";
import { rpc as client } from "@/lib/solana/rpc";
import { atomsToUsdc } from "@/lib/units";
import { Button, cx } from "../ui";
import { useWalletSession } from "../wallet-session";

const SOL = 1_000_000_000n;
const fmtSol = (l: bigint) => `${(Number(l) / Number(SOL)).toLocaleString(undefined, { maximumFractionDigits: 4 })} SOL`;
async function faucet(addr: string, kind: "sol" | "usdc") {
  const r = await fetch("/api/solana-faucet", { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify({ address: addr, kind }) });
  if (!r.ok) throw new Error(((await r.json().catch(() => ({}))) as { error?: string }).error ?? "Request failed.");
}

export function WalletTools({ address, embedded, close, reopen }: { address: string; embedded: boolean; close: () => void; reopen: () => void }) {
  const { exportWallet } = useExportWallet(), { addSigners, removeSigners } = useSigners();
  const session = useWalletSession();
  const q = usePermissions(embedded ? address : undefined), qc = useQueryClient();
  const [consent, setConsent] = useState<string>();
  // As EVM: grant or revoke through Privy, then re-read the server's view (the server checks the policy itself).
  async function signerAction(fn: () => Promise<unknown>) {
    setBusy(true); setError(""); close();
    try { await fn(); await qc.invalidateQueries({ queryKey: ["permissions"] }); setConsent(undefined); }
    catch { setError("Wallet action could not be completed. No new permission is assumed; check its status and retry."); }
    finally { setBusy(false); reopen(); }
  }
  const [busy, setBusy] = useState(false), [error, setError] = useState(""), [note, setNote] = useState("");
  const { collateralSymbol: symbol } = deployment.risk;
  const balance = useQuery({ queryKey: ["native-balance", address], refetchInterval: 15000,
    queryFn: async () => BigInt((await client.getBalance(toAddress(address), { commitment: "confirmed" }).send()).value) });
  const usdc = useQuery({ queryKey: ["test-usdc-balance", address], refetchInterval: 15000, queryFn: async () => {
    const [ata] = await findAssociatedTokenPda({ owner: toAddress(address), mint: toAddress(deployment.risk.collateralToken), tokenProgram: TOKEN_PROGRAM_ADDRESS });
    const a = await client.getTokenAccountBalance(ata, { commitment: "confirmed" }).send().catch(() => undefined);
    return a ? BigInt(a.value.amount) : 0n;
  } });
  async function request(kind: "sol" | "usdc") {
    setBusy(true); setError(""); setNote("");
    try { await faucet(address, kind); setNote(kind === "sol" ? "1 SOL requested. It appears after confirmation." : `Test ${symbol} requested.`); }
    catch (e) { setError(e instanceof Error ? e.message : String(e)); }
    finally { setBusy(false); setTimeout(() => { void balance.refetch(); void usdc.refetch(); }, 1500); }
  }
  return <section className="mt-4 border-t border-line pt-4" aria-label="Wallet tools">
    <div className="flex items-center justify-between gap-3"><span className="text-xs">Fees: {balance.data !== undefined ? fmtSol(balance.data) : balance.isPending ? "Reading…" : "unavailable"}</span>
      <button className="text-xs text-signal-text underline" disabled={busy} onClick={() => request("sol")}>Get test SOL</button></div>
    <p className="mt-2 break-all text-xs text-fg-3">Transaction fees are paid in SOL from this selected address. Test SOL has no value.</p>
    <div className="mt-4 border-t border-line pt-4" aria-label={`${symbol} faucet`}>
      <div className="flex items-center justify-between gap-3">
        <span className="label text-fg-2">{symbol} faucet</span>
        <span className="tnum text-xs">Wallet: {usdc.data !== undefined ? `${atomsToUsdc(usdc.data)} ${symbol}` : usdc.isPending ? "Reading…" : "unavailable"}</span>
      </div>
      <p className="mt-2 text-xs text-fg-3">Free test collateral with no monetary value. Fund a market from your wallet after minting.</p>
      <div className="mt-3 grid grid-cols-1 gap-2"><Button disabled={busy} onClick={() => request("usdc")}>Get 1,000 {symbol}</Button></div>
    </div>
    {embedded && <>
      <button type="button" role="switch" aria-checked={session.instant} onClick={() => session.setInstant(!session.instant)}
        className="mt-4 flex w-full items-start justify-between gap-3 border-t border-line pt-4 text-left focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-signal">
        <span className="grid gap-1 text-sm font-medium">Instant trading
          <span className="text-xs font-normal leading-relaxed text-fg-3">Orders, cancels and the deposits that fund them are signed without a pop-up. Withdrawals, releases and transfers always ask first.</span>
        </span>
        <span aria-hidden className={cx("relative mt-0.5 h-5 w-9 shrink-0 rounded-full transition-colors duration-200", session.instant ? "bg-signal" : "bg-press shadow-[inset_0_0_0_1px_var(--color-line-strong)]")}>
          <span className={cx("absolute top-0.5 h-4 w-4 rounded-full transition-[left] duration-200", session.instant ? "left-[18px] bg-on-signal" : "left-0.5 bg-fg-3")} />
        </span>
      </button>
      <Button className="mt-3 w-full" disabled={busy} onClick={async () => { setBusy(true); close(); try { await exportWallet({ address }); } catch { setError("Wallet action could not be completed."); } finally { setBusy(false); reopen(); } }}>Export Privy wallet</Button>
      <details className="mt-4"><summary className="label cursor-pointer text-fg-2">Background permissions</summary>
        {q.isPending ? <div className="mt-3"><PendingState>Checking trading permissions…</PendingState></div> : q.isError ? <p className="mt-3 text-xs text-ask">Permission verification failed. <button className="underline" onClick={() => q.refetch()}>Retry</button></p> : !q.data?.configured ? <p className="mt-3 text-xs text-fg-3">Background protection (stop loss, take profit) needs the signing service, which is not configured on this server. Instant trading above works without it.</p> : q.data.modes.map((p) => <div key={p.mode} className="mt-3 border border-line p-3">
          <p className="text-sm font-medium">{p.mode === "trade" ? "Server-signed trading" : "Background protection"}</p>
          <p className="mt-2 text-xs text-fg-3">{p.mode === "trade" ? "Place and cancel orders from this wallet." : "Place reduce-only orders and cancel orders from this wallet."} {chainCopy.network} only. Cannot transfer tokens, withdraw, release collateral, or post oracle bonds.</p>
          <p className="mt-2 break-all text-xs text-fg-3">Signer: {p.signer}<br />Policy: {p.policy}<br />Markets: {p.engines.join(", ")}</p>
          {p.granted ? <p className="mt-2 text-xs text-bid">Granted</p> : <>
            <label className="mt-3 flex gap-2 text-xs"><input type="checkbox" checked={consent === p.mode} onChange={(e) => setConsent(e.target.checked ? p.mode : undefined)} />Allow these actions until I revoke this signer.</label>
            <Button className="mt-2" disabled={busy || consent !== p.mode} onClick={() => signerAction(() => addSigners({ address, signers: [{ signerId: p.signer, policyIds: [p.policy] }] }))}>Grant permission</Button>
          </>}
        </div>)}
        {q.data?.modes.some((p) => p.granted) && <Button className="mt-3 w-full" disabled={busy} onClick={() => signerAction(() => removeSigners({ address }))}>Revoke all additional signers</Button>}
        <p className="mt-2 text-xs text-fg-3">Revocation prevents new signatures. Transactions already broadcast can still confirm.</p>
      </details>
    </>}
    {note && <p className="mt-3 text-xs text-fg-3">{note}</p>}
    {error && <p role="alert" className="mt-3 text-xs text-ask">{error}</p>}
  </section>;
}
