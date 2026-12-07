"use client";
// CP12: the Solana build's `@/components/oracle-actions` (selected by solana-aliases.json). Same panel as EVM: the exact
// assertion claim, the permissionless resolution steps the oracle currently accepts (found by simulating each with the
// connected wallet as payer, as the CP10 keeper decides), a bonded proposal through eros-venue (SD-11), and a bonded
// challenge while the assertion is live. Every action goes through the shared Solana transaction path (simulation,
// wallet-safety on the exact bytes, finality).
import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { address } from "@solana/kit";
import { findAssociatedTokenPda, TOKEN_PROGRAM_ADDRESS } from "@solana-program/token";
import { formatUnits, hexToString, toBytes } from "viem";
import { fmtDuration } from "@/lib/units";
import { deployment } from "@/config/deployment";
import { canDispute, ORACLE_ACTIONS, validEvidence } from "@/lib/oracle-actions";
import { useTx } from "@/lib/solana/tx";
import { useOwner } from "@/components/solana/wallet";
import type { useOracleMarket } from "@/lib/solana/reads";
import { readPinnedAccounts } from "@/lib/solana/reads";
import { rpc } from "@/lib/solana/rpc";
import { simulateView } from "@/lib/solana/simulate";
import { ACTIONS, actionDoesSomething, disputeInstruction, oracleActionInstruction, proposeInstruction, rawReturn, type OracleAction } from "@/lib/solana/oracle-actions";
import { Button, Row } from "../ui";
import { FieldError, useFieldErrors, PendingState } from "../feedback";
import { TxFeedback } from "../tx-feedback";

type Data = NonNullable<ReturnType<typeof useOracleMarket>["data"]>;
// eros-oracle resolution states (lifecycle.rs S_OPEN, proposals.rs S_PROPOSED) and the attempt cap (A_MAX).
const S_OPEN = 6, S_PROPOSED = 7, A_MAX = 3;

export function OracleActions({ data: d }: { data: Data }) {
  const owner = useOwner(), tx = useTx();
  const [outcome, setOutcome] = useState(1), [uri, setUri] = useState(""), [hash, setHash] = useState("");
  const [accepted, setAccepted] = useState(false);
  const uriValid = /^(https:\/\/|ipfs:\/\/)/.test(uri) && new TextEncoder().encode(uri).length <= 256;
  const hashValid = /^0x[0-9a-fA-F]{64}$/.test(hash) && !/^0x0+$/.test(hash);
  const validation = useFieldErrors({ uri: uriValid ? "" : "Use an HTTPS or IPFS evidence URL, up to 256 bytes.", hash: hashValid ? "" : "Enter a nonzero 32-byte content hash (0x followed by 64 hex characters)." });
  const r = d.resolution, s = d.solana;
  const busy = tx.state.status === "pending" || tx.state.status === "sent";
  const bondMint = s.core.uma.bondCurrency;

  const info = useQuery({
    queryKey: ["oracle-actions", d.id, owner.address, d.block.toString(), r.state, r.attempts, r.assertionId],
    enabled: !!owner.address, refetchInterval: 15000,
    queryFn: async () => {
      const me = owner.address as string, payer = address(me);
      const allowed = await Promise.all(ACTIONS.map(async (a) => {
        try {
          const ix = await oracleActionInstruction(d, a, me, readPinnedAccounts);
          const { value } = await simulateView(rpc as never, payer, [ix], rawReturn);
          return actionDoesSomething(a, Uint8Array.from(value));
        } catch { return false; }
      }));
      const [token] = await findAssociatedTokenPda({ mint: bondMint, owner: payer, tokenProgram: TOKEN_PROGRAM_ADDRESS });
      const bal = await rpc.getTokenAccountBalance(token, { commitment: "confirmed" }).send().catch(() => undefined);
      const balance = bal ? BigInt(bal.value.amount) : 0n;
      let assertion: { bond: bigint; expiresAt: bigint; disputable: boolean } | undefined;
      if (r.state === S_PROPOSED && !/^0x0+$/.test(r.assertionId)) {
        const dsp = await disputeInstruction(d, me, readPinnedAccounts).catch(() => undefined);
        if (dsp) assertion = { bond: dsp.bond, expiresAt: dsp.expiresAt, disputable: canDispute({ exists: true, disputed: false, settled: false, expiresAt: dsp.expiresAt }, d.now) };
      }
      return { allowed, balance, assertion };
    },
  });
  const current = info.data;
  const propose = r.state === S_OPEN && r.attempts < A_MAX && !!current;
  const dispute = !!current?.assertion?.disputable;
  const ready = !!owner.address && !busy;
  const decimals = d.bondMint?.decimals;
  const amount = (v: bigint) => decimals === undefined ? `${v} atoms` : `${formatUnits(v, decimals)} ${deployment.risk.collateralSymbol}`;

  async function bonded(kind: "propose" | "dispute") {
    if (!owner.address || !accepted) return;
    if (kind === "propose" && !validation.reveal()) return;
    const me = owner.address as string;
    await tx.run(owner.address, [kind === "propose"
      ? { address: s.program, functionName: "proposePermissionless", label: "propose outcome", build: () => proposeInstruction(d, me, outcome, uri, toBytes(hash as `0x${string}`)) }
      : { address: s.venueProgram, functionName: "dispute", label: "dispute assertion", build: async () => (await disputeInstruction(d, me, readPinnedAccounts)).instruction }]);
    setAccepted(false);
  }
  const step = (a: OracleAction, label: string) => owner.address && tx.run(owner.address, [{ address: s.program, functionName: a, label: label.toLowerCase(),
    build: () => oracleActionInstruction(d, a, owner.address as string, readPinnedAccounts) }]);

  return <div className="col-span-full border-t border-line pt-4">
    {d.claim !== "0x" && <details className="mb-4"><summary className="label cursor-pointer text-fg-2">Exact assertion claim</summary><p className="mt-2 whitespace-pre-wrap break-words text-xs text-fg-3">{hexToString(d.claim)}</p></details>}
    {!owner.address && <p className="text-sm text-fg-3">Log in to propose, challenge or advance resolution.</p>}
    {owner.address && !info.isError && !current && <PendingState>Checking available oracle actions…</PendingState>}
    {info.isError && <p role="alert" className="text-sm text-ask">Action checks unavailable. <button className="underline" onClick={() => info.refetch()}>Retry</button></p>}
    {(propose || dispute) && current && <div className="mb-4 grid max-w-xl gap-3 border border-line-strong p-4">
      <h3 className="text-base font-semibold">{propose ? "Propose an outcome" : "Challenge this outcome"}</h3>
      <dl><Row k="Bond at risk" v={amount(propose ? d.bond : current.assertion!.bond)} /><Row k="Challenge window" v={fmtDuration(dispute ? current.assertion!.expiresAt - d.now : d.liveness)} /></dl>
      {propose && <>
        <label className="label">Outcome<select className="mt-1 h-10 w-full border border-line-strong bg-ground px-2" value={outcome} onChange={(e) => setOutcome(Number(e.target.value))}>{["YES", "NO", "INVALID"].map((x, i) => <option key={x} value={i + 1} disabled={!!(r.rejectedMask & (1 << (i + 1)))}>{x}</option>)}</select></label>
        <label className="label">Evidence URL<input className="mt-1 h-10 w-full border border-line-strong bg-ground px-2 normal-case" placeholder="https://… or ipfs://…" value={uri} {...validation.props("uri")} onChange={(e) => setUri(e.target.value)} /><FieldError id={validation.errorId("uri")}>{validation.message("uri")}</FieldError></label>
        <label className="label">Evidence content hash<input className="mt-1 h-10 w-full border border-line-strong bg-ground px-2 normal-case" placeholder="0x… (32 bytes)" value={hash} {...validation.props("hash")} onChange={(e) => setHash(e.target.value)} /><FieldError id={validation.errorId("hash")}>{validation.message("hash")}</FieldError></label>
      </>}
      <label className="flex items-start gap-2 text-xs text-fg-2"><input type="checkbox" className="mt-0.5" checked={accepted} onChange={(e) => setAccepted(e.target.checked)} />I understand this bond can be lost if the decision goes against me.</label>
      <Button variant="primary" size="lg" disabled={!ready || !accepted || current.balance < (propose ? d.bond : current.assertion!.bond) || (propose && (!validEvidence(uri, hash) || !!(r.rejectedMask & (1 << outcome))))} onClick={() => bonded(propose ? "propose" : "dispute")}>{current.balance < (propose ? d.bond : current.assertion!.bond) ? "Insufficient bond tokens" : propose ? "Post proposal and bond" : "Dispute and post bond"}</Button>
    </div>}
    <div className="flex flex-wrap gap-2">{ORACLE_ACTIONS.map(([name, label], i) => current?.allowed[i] && <Button key={name} disabled={!ready} onClick={() => step(name as OracleAction, label)}>{label}</Button>)}</div>
    <TxFeedback state={tx.state} />
  </div>;
}
