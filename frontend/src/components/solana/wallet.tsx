"use client";
// CP12 task 2: the Solana build's `@/components/wallet`. Same exports and markup as `components/wallet.tsx`; the
// connection is the selected Privy Solana wallet (there is no wagmi connection and no chain to switch).
import { Wallet, ChevronDown } from "lucide-react";
import { Button } from "../ui";
import { useWalletSession } from "../wallet-session";
import { chain } from "@/config/chain";
import { shortAddr } from "@/lib/units";

export function useOwner() {
  const { address } = useWalletSession();
  return { address, chainId: chain.id, connected: !!address, wrongChain: false };
}
export function useLoginAction() {
  const { ready, open } = useWalletSession();
  return { ready, login: open };
}
export function WalletButton() {
  const session = useWalletSession();
  const owner = useOwner();
  const label = !session.configured || (!session.ready && session.error) ? "Wallet unavailable"
    : session.busy ? "Updating wallet…"
    : !session.ready ? "Loading wallet…"
    : owner.address ? shortAddr(owner.address)
    : session.authenticated ? "Choose wallet" : "Log in";
  return (
    <div className="relative">
      <Button variant={owner.address ? "secondary" : "primary"} size="sm" disabled={!session.ready}
        onClick={session.open} aria-haspopup="dialog" aria-label={owner.address ? `Manage wallet ${owner.address}` : label}>
        <Wallet size={14} aria-hidden />
        {label}
        {owner.address && <ChevronDown size={12} aria-hidden />}
      </Button>
      {session.error && <p role="alert" className="absolute right-0 top-full z-30 mt-2 w-64 border border-line-strong bg-ground p-3 text-xs text-signal-text">{session.error}</p>}
    </div>
  );
}
