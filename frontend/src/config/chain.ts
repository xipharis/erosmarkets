import { defineChain, isAddress } from "viem";
import { monadTestnet as base } from "viem/chains";
import { deployment } from "./deployment";

if (deployment.chainId !== base.id || (process.env.NEXT_PUBLIC_CHAIN_ID && Number(process.env.NEXT_PUBLIC_CHAIN_ID) !== deployment.chainId)) {
  throw new Error("Frontend network must match the verified deployment.");
}

export const RPC_URL = process.env.NEXT_PUBLIC_RPC_URL || "https://testnet-rpc.monad.xyz";
export const EXPLORER_URL = process.env.NEXT_PUBLIC_EXPLORER_URL || "https://testnet.monadscan.com";
export const PRIVY_APP_ID = process.env.NEXT_PUBLIC_PRIVY_APP_ID || "";

export const chain = defineChain({
  ...base,
  rpcUrls: { default: { http: [RPC_URL] } },
});

/** Public RPC log reads are capped at 100 blocks. */
/** True for a well-formed market (engine) address on this chain. */
export const isEngineAddress = (a: string) => isAddress(a);
/** The network name shown in the header and footer. */
export const networkLabel = "Monad testnet";
/** Chain-specific words in shared UI copy (the Solana build has its own values); EVM text is unchanged. */
export const chainCopy = { network: "Monad testnet", gas: "MON", testGas: "test MON", testnetGas: "testnet MON", venue: "Kuru",
  gasFaucetUrl: "https://faucet.monad.xyz/" as string | undefined, gasFaucetName: "Monad faucet", builtOn: "Monad",
  contracts: "contracts", networkDetail: "Monad testnet (chain ID 10143)", explorerHost: "testnet.monadscan.com",
  firstTradeGas: " 0.2 MON covers a first funded trade.", mainnetGasNote: "Mainnet MON cannot pay testnet gas.",
  /** The gas token's decimals, and the balance the Start page treats as enough for a first funded trade. */
  gasDecimals: 18, gasReady: 2n * 10n ** 17n };
export const LOG_BLOCK_CAP = 100n;
/** Contract state can be read at a past block (archive `eth_call`). */
export const readsPastState = true;

export const explorerAddress = (a: string) => `${EXPLORER_URL}/address/${a}`;
export const explorerTx = (h: string) => `${EXPLORER_URL}/tx/${h}`;
