// The EVM build: the ticket keeps its MarginLens and rejection-driven funding (`ticket.tsx`), so this hook is inert.
// The Solana build replaces this module (solana-aliases.json) with `lib/solana/collateral-topup.ts`, which asks the
// engine how much collateral an order needs.
import type { TopUpRequest, TopUpState } from "./solana/collateral-topup-core";

export function useCollateralTopUp(_request: TopUpRequest): TopUpState {
  return { supported: false, data: undefined, isError: false };
}
