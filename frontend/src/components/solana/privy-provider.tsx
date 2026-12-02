"use client";
// CP12 task 2: Privy on Solana. Embedded Solana wallets and external Solana wallets (wallet-standard, through
// Privy's connectors) behind the same `WalletSession` and wallet dialog the EVM app uses, so components are
// unchanged. The selected wallet signs transaction bytes (`useSignTransaction`); sending, confirmation and the
// wallet-safety checks stay in `lib/solana/send.ts`.
import { createContext, useCallback, useContext, useEffect, useRef, useState, type ReactNode } from "react";
import { PrivyProvider, useLinkAccount, useLogin, usePrivy } from "@privy-io/react-auth";
import { toSolanaWalletConnectors, useCreateWallet, useSignTransaction, useWallets } from "@privy-io/react-auth/solana";
import { useQueryClient } from "@tanstack/react-query";
import { PRIVY_APP_ID } from "@/config/chain";
import { solanaManifest } from "@/config/solana";
import { WalletSessionContext } from "../wallet-session";
import { WalletDialog } from "../wallet-dialog";

const message = (e: unknown) => (e instanceof Error ? e.message : String(e));
const instantKey = (address: string) => `eros:instant-off:${address}`;
const readInstantOff = (address?: string) => { try { return !!address && localStorage.getItem(instantKey(address)) === "1"; } catch { return false; } };

export type SolanaSigner = {
  address: string; chain: string;
  /** Wire bytes in, signed wire bytes out. `silent` skips Privy's confirmation screen (embedded wallets only). */
  signTransaction: (wire: Uint8Array, silent?: boolean) => Promise<Uint8Array>;
};
const SolanaSignerContext = createContext<SolanaSigner | undefined>(undefined);
export const useSolanaSigner = () => useContext(SolanaSignerContext);

export function SolanaPrivyProvider({ children }: { children: ReactNode }) {
  const cluster = solanaManifest().cluster;
  return (
    <PrivyProvider
      appId={PRIVY_APP_ID}
      config={{
        legal: { termsAndConditionsUrl: "/terms", privacyPolicyUrl: "/privacy" },
        appearance: {
          theme: "#000000", accentColor: "#FF5A36", logo: "/brand/eros-markets-lockup-on-dark.svg",
          landingHeader: "Log in to trade", loginMessage: "Connect a wallet or sign in.",
          walletChainType: "solana-only",
          walletList: ["detected_solana_wallets", "phantom", "solflare", "backpack"],
        },
        externalWallets: { solana: { connectors: toSolanaWalletConnectors({ shouldAutoConnect: false }) } },
        embeddedWallets: { ethereum: { createOnLogin: "off" }, solana: { createOnLogin: "users-without-wallets" } },
      }}
    >
      <SolanaWalletSessionProvider chain={`solana:${cluster}`}>{children}</SolanaWalletSessionProvider>
    </PrivyProvider>
  );
}

type DialogWallet = { address: string; walletClientType: string; meta: { name: string } };

function SolanaWalletSessionProvider({ chain, children }: { chain: string; children: ReactNode }) {
  const dialog = useRef<HTMLDialogElement>(null);
  const { ready: authReady, authenticated, user, logout: privyLogout } = usePrivy();
  const { wallets, ready: walletsReady } = useWallets();
  const { createWallet } = useCreateWallet();
  const { signTransaction } = useSignTransaction();
  const qc = useQueryClient();
  const [selectedAddress, setSelectedAddress] = useState<string>();
  const [instantOff, setInstantOff] = useState<Record<string, boolean>>({});
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);
  const { login } = useLogin({ onError: (e) => { if (message(e) !== "exited_auth_flow") setError("Could not log in. Please try again."); } });
  const { linkWallet } = useLinkAccount({
    onSuccess: () => dialog.current?.showModal(),
    onError: (e) => {
      if (message(e) !== "exited_link_flow" && message(e) !== "exited_auth_flow") setError("Could not connect the wallet. Unlock it and try again.");
      dialog.current?.showModal();
    },
  });

  const embeddedAddresses = new Set((user?.linkedAccounts ?? []).flatMap((a) =>
    a.type === "wallet" && a.chainType === "solana" && (a.walletClientType === "privy" || a.walletClientType === "privy-v2") ? [a.address] : []));
  // Default to the embedded wallet, else the first connected one; a selection only holds while that wallet is connected.
  const selected = wallets.find((w) => w.address === selectedAddress) ?? wallets.find((w) => embeddedAddresses.has(w.address)) ?? wallets[0];
  const ready = authReady && walletsReady && !busy;
  const identity = `${ready}:${authenticated}:${user?.id ?? ""}:${selected?.address ?? ""}`;
  const live = useRef({ identity, version: 0, ready: false, selected });
  if (live.current.identity !== identity) live.current.version++;
  live.current = { ...live.current, identity, ready: ready && authenticated && !!selected, selected };

  const getSnapshot = useCallback(() => {
    const s = live.current.selected;
    return { address: s?.address as never, walletId: s ? `${s.standardWallet.name}:${s.address}` : undefined, connectorUid: s?.standardWallet.name,
      chain, ready: live.current.ready, version: live.current.version };
  }, [chain]);

  useEffect(() => { if (!authenticated) dialog.current?.close(); }, [authenticated]);

  function begin() { live.current.ready = false; live.current.version++; setBusy(true); setError(null); setNotice(null); }
  function open() {
    setError(null); setNotice(null);
    if (!ready) return;
    if (!authenticated) login(); else dialog.current?.showModal();
  }
  async function select(w: DialogWallet) {
    begin();
    setSelectedAddress(w.address);
    setBusy(false);
    dialog.current?.close();
  }
  async function create() {
    if (busy) return;
    begin(); dialog.current?.close();
    try { await createWallet(); setNotice("Your new wallet is ready. Select it below to use it for trading."); }
    catch (e) { setError(message(e)); }
    finally { setBusy(false); dialog.current?.showModal(); }
  }
  function connect() { setError(null); dialog.current?.close(); linkWallet({ walletChainType: "solana-only" }); }
  async function logout() {
    if (busy) return;
    begin();
    try {
      await privyLogout();
      setSelectedAddress(undefined);
      const keys = ["trader", "trading-snapshot", "previewOrder"];
      await qc.cancelQueries({ predicate: (q) => keys.includes(String(q.queryKey[0])) });
      qc.removeQueries({ predicate: (q) => keys.includes(String(q.queryKey[0])) });
      dialog.current?.close();
    } catch (e) { setError(message(e)); }
    finally { setBusy(false); }
  }

  const address = live.current.ready ? selected?.address : undefined;
  const embedded = !!address && embeddedAddresses.has(address);
  const instant = embedded && !(instantOff[address!] ?? readInstantOff(address));
  function setInstant(on: boolean) {
    if (!address) return;
    try { if (on) localStorage.removeItem(instantKey(address)); else localStorage.setItem(instantKey(address), "1"); } catch { /* this page session only */ }
    setInstantOff((all) => ({ ...all, [address]: !on }));
  }
  const signer: SolanaSigner | undefined = address && selected ? {
    address, chain,
    signTransaction: async (wire, silent) => {
      const { signedTransaction } = await signTransaction({ transaction: wire, wallet: selected,
        ...(chain === "solana:devnet" ? { chain: "solana:devnet" as const } : {}),
        options: { uiOptions: { showWalletUIs: !(silent && instant) } } });
      return signedTransaction;
    },
  } : undefined;
  const dialogWallets: DialogWallet[] = wallets.map((w) => ({ address: w.address,
    walletClientType: embeddedAddresses.has(w.address) ? "privy" : w.standardWallet.name, meta: { name: w.standardWallet.name } }));

  return (
    <WalletSessionContext.Provider value={{ configured: true, ready, authenticated, busy, embedded, address: address as never, error,
      open, logout, getSnapshot: getSnapshot as never, instant, setInstant }}>
      <SolanaSignerContext.Provider value={signer}>
        {children}
        <WalletDialog dialogRef={dialog} wallets={dialogWallets as never} activeAddress={address}
          hasEmbedded={embeddedAddresses.size > 0} busy={busy} error={error} notice={notice} wrongChain={false}
          onSelect={select as never} onCreate={create} onConnect={connect} onSwitchChain={async () => {}} onLogout={logout} />
      </SolanaSignerContext.Provider>
    </WalletSessionContext.Provider>
  );
}
