// CP12 task 1: `NEXT_PUBLIC_CHAIN=evm|solana` selects the chain adapter and manifest. EVM stays the default until
// CP15. Next inlines NEXT_PUBLIC_* at build time, so a mistyped value must stop the build rather than silently
// ship the other chain.
export type ChainKind = "evm" | "solana";

export function parseChainKind(value: string | undefined): ChainKind {
  if (value === undefined || value === "" || value === "evm") return "evm";
  if (value === "solana") return "solana";
  throw new Error(`NEXT_PUBLIC_CHAIN must be "evm" or "solana" (got ${JSON.stringify(value)}).`);
}

export const ACTIVE_CHAIN: ChainKind = parseChainKind(process.env.NEXT_PUBLIC_CHAIN);
export const isSolana = ACTIVE_CHAIN === "solana";
