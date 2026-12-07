import { isAddress as isSolanaAddress } from "@solana/kit";
// CP12: the Solana build's `@/config/chain` (selected by next.config when NEXT_PUBLIC_CHAIN=solana). Same exports
// as `config/chain.ts`. `chain.id` is the CAIP-2 style cluster name, used where the EVM app keys storage by chain.
import { SOLANA_READ_RPC, solanaLinks, solanaManifest } from "./solana";

const manifest = solanaManifest();
export const RPC_URL = SOLANA_READ_RPC;
export const EXPLORER_URL = "https://explorer.solana.com";
export const PRIVY_APP_ID = process.env.NEXT_PUBLIC_PRIVY_APP_ID || "";
/** The indexer's numeric chain label (`--chain-id` of solana/indexer; its schema keys rows by an Int). The EVM app
 * keys storage and history queries by `chain.id`; on Solana it is this configured label (0 = no indexer). */
export const SOLANA_CHAIN_LABEL = Number(process.env.NEXT_PUBLIC_SOLANA_CHAIN_ID || 0);
if (!Number.isSafeInteger(SOLANA_CHAIN_LABEL) || SOLANA_CHAIN_LABEL < 0 || SOLANA_CHAIN_LABEL > 2 ** 31 - 1) throw new Error("NEXT_PUBLIC_SOLANA_CHAIN_ID must be a 32-bit label.");
export const chain = { id: SOLANA_CHAIN_LABEL, name: manifest.cluster === "devnet" ? "Solana devnet" : "Solana localnet", cluster: `solana:${manifest.cluster}` } as const;
/** No log-range cap applies: Solana history comes from the indexer. Kept for the shared import. */
export const LOG_BLOCK_CAP = 100n;
/** Solana RPCs serve only current account state (a slot is a minimum, never a past state). */
export const readsPastState = false;
export const explorerAddress = (a: string) => solanaLinks().address(a);
export const explorerTx = (h: string) => solanaLinks().tx(h);
/** The network name shown in the header and footer. */
export const networkLabel: string = chain.name;
/** True for a well-formed market (engine) address on this chain (base58, 32 bytes). */
export const isEngineAddress = (a: string) => isSolanaAddress(a);
/** Chain-specific words in shared UI copy (`config/chain.ts` has the EVM values). Gas is SOL; the native market's
 * venue is OpenBook v2 (SD-12). Devnet SOL comes from the public Solana faucet; on localnet the app's own faucet
 * airdrops it (no external faucet). */
export const chainCopy = { network: networkLabel, gas: "SOL", testGas: "test SOL", testnetGas: manifest.cluster === "devnet" ? "devnet SOL" : "test SOL",
  venue: "OpenBook", gasFaucetUrl: (manifest.cluster === "devnet" ? "https://faucet.solana.com/" : undefined) as string | undefined,
  gasFaucetName: "Solana faucet", builtOn: "Solana",
  contracts: "programs", networkDetail: `${networkLabel} (genesis ${manifest.genesisHash.slice(0, 8)}…)`, explorerHost: "explorer.solana.com",
  // No measured SOL amount for a first trade is recorded, so no figure is shown.
  firstTradeGas: "", mainnetGasNote: "Mainnet SOL cannot pay devnet or local test fees.",
  // A first funded perp trade measured 0.00355 SOL on devnet (2026-12-07: deposit 0.000623 and allocate 0.002922, both
  // mostly rent for the vault account and market entry, plus a 0.000005 order); 0.01 SOL leaves about 3× room.
  gasDecimals: 9, gasReady: 10_000_000n };
