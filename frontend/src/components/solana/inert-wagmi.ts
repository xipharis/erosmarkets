// Components on the shared path still call wagmi hooks (`useConnection`, `useSwitchChain`, `useConfig`). On Solana
// they need a provider that is never connected and can never reach a network: no connectors, and a transport
// that refuses every request. The chain object is a local placeholder, not a real network.
import { createConfig, createStorage, custom } from "wagmi";
import { defineChain } from "viem";

const placeholder = defineChain({ id: 1, name: "Not used on Solana", nativeCurrency: { name: "-", symbol: "-", decimals: 18 },
  rpcUrls: { default: { http: [] } } });
export const inertWagmi = createConfig({
  chains: [placeholder], connectors: [], multiInjectedProviderDiscovery: false, ssr: true,
  storage: createStorage({ key: "eros-solana-inert" }),
  transports: { [placeholder.id]: custom({ request: async () => { throw new Error("No EVM network on the Solana build."); } }) },
});
