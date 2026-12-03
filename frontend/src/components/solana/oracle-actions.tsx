"use client";
// CP12: the Solana build's `@/components/oracle-actions` (selected by solana-aliases.json). Shows the same read-only
// facts as EVM from the Solana oracle snapshot: the exact assertion claim, the bond and the challenge window. The
// resolution actions (propose and dispute through eros-venue, SD-11; the permissionless steps) are not wired on Solana
// yet, and say so instead of offering buttons that cannot work.
import { formatUnits, hexToString } from "viem";
import { fmtDuration } from "@/lib/units";
import { deployment } from "@/config/deployment";
import type { useOracleMarket } from "@/lib/solana/reads";
import { Row } from "../ui";

type Data = NonNullable<ReturnType<typeof useOracleMarket>["data"]>;

export function OracleActions({ data: d }: { data: Data }) {
  return <div className="col-span-full border-t border-line pt-4">
    {d.claim !== "0x" && <details className="mb-4"><summary className="label cursor-pointer text-fg-2">Exact assertion claim</summary><p className="mt-2 whitespace-pre-wrap break-words text-xs text-fg-3">{hexToString(d.claim)}</p></details>}
    {d.bond > 0n && d.bondMint && <dl className="mb-4 max-w-xl"><Row k="Proposal bond" v={`${formatUnits(d.bond, d.bondMint.decimals)} ${deployment.risk.collateralSymbol}`} /><Row k="Challenge window" v={fmtDuration(d.liveness)} /></dl>}
    <p className="text-sm text-fg-3">Proposing, challenging and advancing resolution are not available on Solana yet.</p>
  </div>;
}
