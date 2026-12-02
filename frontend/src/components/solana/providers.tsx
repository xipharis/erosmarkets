"use client";
// CP12 task 2: the Solana build's `@/components/providers` (selected by next.config when NEXT_PUBLIC_CHAIN=solana).
// Same behaviour as `components/providers.tsx`: public reads work without Privy; the wallet provider is loaded only
// after browser storage is confirmed, and a load failure leaves public markets available.
import { useEffect, useState, type ComponentType, type ReactNode } from "react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { WagmiProvider } from "wagmi";
import { PRIVY_APP_ID } from "@/config/chain";
import { WalletSessionContext, unavailableWalletSession } from "../wallet-session";
import { inertWagmi } from "./inert-wagmi";

export const PRIVY_ENABLED = PRIVY_APP_ID.length > 0;

export function Providers({ children }: { children: ReactNode }) {
  const [queryClient] = useState(() => new QueryClient({ defaultOptions: { queries: { retry: 1, staleTime: 3500, refetchOnWindowFocus: false } } }));
  const [WalletProvider, setWalletProvider] = useState<ComponentType<{ children: ReactNode }>>();
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (!PRIVY_ENABLED) return;
    let cancelled = false;
    try {
      const key = `eros:storage-check:${Date.now()}`;
      for (const storage of [window.localStorage, window.sessionStorage]) {
        storage.setItem(key, "1");
        storage.removeItem(key);
      }
    } catch {
      setError("Wallet login needs browser storage. Allow storage for this site and reload. Public markets remain available.");
      return;
    }
    void import("./privy-provider").then(({ SolanaPrivyProvider }) => {
      if (!cancelled) setWalletProvider(() => SolanaPrivyProvider);
    }).catch(() => {
      if (!cancelled) setError("Wallet services could not load. Reload to retry; public markets remain available.");
    });
    return () => { cancelled = true; };
  }, []);

  return <QueryClientProvider client={queryClient}>
    <WagmiProvider config={inertWagmi}>
      {WalletProvider ? <WalletProvider>{children}</WalletProvider>
        : <WalletSessionContext.Provider value={{ ...unavailableWalletSession, configured: PRIVY_ENABLED, error }}>{children}</WalletSessionContext.Provider>}
    </WagmiProvider>
  </QueryClientProvider>;
}
