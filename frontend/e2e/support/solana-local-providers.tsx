"use client";
/** Solana test build replacement for `@/components/providers` and `@/components/solana/privy-provider` (selected by
 * next.config only with EROS_E2E_SOLANA=1 and the local dev-stack manifest; never by a public build). Same role as
 * `local-providers.tsx` on EVM: no Privy, and no key in the browser. The Playwright process exposes
 * `__erosSolanaAddress()` and `__erosSolanaSign(wireBase64)`; it signs with a disposable local keypair, exactly as
 * Privy's `signTransaction` does (bytes in, signed bytes out). Everything else (simulation, wallet-safety on the exact
 * bytes, the wallet-kept-the-message check, sending, finality) is the shipped `lib/solana/send.ts`. */
import { createContext, useCallback, useContext, useRef, useState, type ReactNode } from "react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { WagmiProvider } from "wagmi";
import { WalletSessionContext } from "@/components/wallet-session";
import { inertWagmi } from "@/components/solana/inert-wagmi";
import { solanaManifest } from "@/config/solana";

export const PRIVY_ENABLED = false;
export type SolanaSigner = { address: string; chain: string; signTransaction: (wire: Uint8Array, silent?: boolean) => Promise<Uint8Array> };
const SolanaSignerContext = createContext<SolanaSigner | undefined>(undefined);
export const useSolanaSigner = () => useContext(SolanaSignerContext);

type Bridge = { __erosSolanaAddress?: () => Promise<string>; __erosSolanaSign?: (wire: string) => Promise<string> };
const toB64 = (b: Uint8Array) => btoa(String.fromCharCode(...b));
const fromB64 = (s: string) => Uint8Array.from(atob(s), (c) => c.charCodeAt(0));

function Session({ children }: { children: ReactNode }) {
  const chain = `solana:${solanaManifest().cluster}`;
  const [address, setAddress] = useState<string>();
  const [error, setError] = useState<string | null>(null);
  const version = useRef(0), live = useRef<string | undefined>(undefined);
  live.current = address;
  const getSnapshot = useCallback(() => ({ address: live.current as never, walletId: live.current ? `Local E2E wallet:${live.current}` : undefined,
    connectorUid: live.current ? "Local E2E wallet" : undefined, chain, ready: !!live.current, version: version.current }), [chain]);
  async function open() {
    try {
      if (location.hostname !== "127.0.0.1" && location.hostname !== "localhost") throw new Error("Local test host required");
      const bridge = window as unknown as Bridge;
      if (!bridge.__erosSolanaAddress) throw new Error("No local test wallet");
      version.current++; setAddress(await bridge.__erosSolanaAddress()); setError(null);
    } catch (e) { setError((e as Error).message); }
  }
  const signer: SolanaSigner | undefined = address ? { address, chain, signTransaction: async (wire) => {
    const bridge = window as unknown as Bridge;
    if (!bridge.__erosSolanaSign) throw new Error("No local test wallet");
    return fromB64(await bridge.__erosSolanaSign(toB64(wire)));
  } } : undefined;
  return <WalletSessionContext.Provider value={{ embedded: false, configured: true, ready: true, authenticated: !!address, busy: false,
    address: address as never, error, getSnapshot: getSnapshot as never, instant: false, setInstant: () => {}, open: () => { void open(); },
    logout: async () => { version.current++; setAddress(undefined); } }}>
    <SolanaSignerContext.Provider value={signer}>
      <div role="status" className="bg-signal px-4 py-2 text-sm text-on-signal">LOCAL E2E FIXTURE · Solana localnet · Disposable wallet · Synthetic data</div>
      {children}
    </SolanaSignerContext.Provider>
  </WalletSessionContext.Provider>;
}

export function Providers({ children }: { children: ReactNode }) {
  const [client] = useState(() => new QueryClient({ defaultOptions: { queries: { retry: 1, staleTime: 3500, refetchOnWindowFocus: false } } }));
  return <QueryClientProvider client={client}><WagmiProvider config={inertWagmi}><Session>{children}</Session></WagmiProvider></QueryClientProvider>;
}
/** Same export as the Privy module; the local Providers already supply the session. */
export const SolanaPrivyProvider = ({ children }: { children: ReactNode }) => <>{children}</>;
