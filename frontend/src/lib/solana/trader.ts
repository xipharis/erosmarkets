// The Solana trader client (CP12 tasks 3–4): the counterpart of `lib/trader.ts` (`ownerTrader`). Every account
// is derived from the verified manifest market and the owner, never typed in. Builders return instructions; the
// caller simulates, signs and sends them (`simulate.ts`, `tx.ts`).
import { getAddressEncoder, getProgramDerivedAddress, type Address, type TransactionSigner } from "@solana/kit";
import { findAssociatedTokenPda, TOKEN_PROGRAM_ADDRESS } from "@solana-program/token";
import * as engine from "@eros/solana-clients/engine";

/** The manifest's market entry (`public-manifest.solana.json` `markets[]`). */
export type SolanaMarketAccounts = { engine: string; book: string; traders: string; observations: string; reserve: string };
/** The EVM ticket's `placeOrder` argument, with an expiry slot in place of an expiry block. */
export type SolanaPlaceOrder = { kind: number; isBuy: boolean; reduceOnly: boolean; tick: number; size: bigint; maxFills: number; expirySlot: bigint };
export const SIDE_BUY = 0, SIDE_SELL = 1;

const program = engine.EROS_ENGINE_PROGRAM_ADDRESS;
const seed = (a: string) => Uint8Array.from(getAddressEncoder().encode(a as Address));

/** `ownerToken` defaults to the owner's associated token account for the collateral mint. */
export async function solanaTrader(market: SolanaMarketAccounts, owner: TransactionSigner, mint: Address, token?: Address) {
  const core = {
    market: market.engine as Address, traders: market.traders as Address, observations: market.observations as Address,
    reserve: market.reserve as Address, program,
    eventAuthority: (await getProgramDerivedAddress({ programAddress: program, seeds: ["__event_authority"] }))[0],
  };
  const [global] = await engine.findGlobalPda();
  const [vaultAccount] = await engine.findVaultAccountPda({ owner: owner.address });
  const ownerToken = token ?? (await findAssociatedTokenPda({ owner: owner.address, mint, tokenProgram: TOKEN_PROGRAM_ADDRESS }))[0];
  const [traderIndex] = await getProgramDerivedAddress({ programAddress: program, seeds: ["trader", seed(market.engine), seed(owner.address)] });
  const custody = { global, collateralVault: (await engine.findCollateralVaultPda())[0], vaultToken: (await engine.findVaultTokenPda())[0],
    mint, ownerToken, vaultAccount, owner, eventAuthority: core.eventAuthority, program };
  const trade = { ...core, owner, book: market.book as Address, traderIndex };
  return {
    core, accounts: { vaultAccount, ownerToken, traderIndex, book: trade.book },
    deposit: (atoms: bigint) => engine.getDepositInstruction({ ...custody, atoms }),
    withdraw: (atoms: bigint) => engine.getWithdrawInstruction({ ...custody, atoms }),
    allocate: (atoms: bigint) => engine.getAllocateInstruction({ ...trade, global, vaultAccount, atoms }),
    release: (atoms: bigint) => engine.getReleaseInstruction({ ...trade, vaultAccount, atoms }),
    placeOrder: (args: SolanaPlaceOrder) => engine.getPlaceOrderInstruction({ ...trade, args }),
    cancel: (orderId: number) => engine.getCancelInstruction({ ...trade, orderId }),
    cancelAll: () => engine.getCancelAllInstruction(trade),
    /** `previewOrder(trader, side, tick, lots, reduceOnly)`, read by simulation. */
    previewOrder: (trader: number, args: Pick<SolanaPlaceOrder, "isBuy" | "tick" | "size" | "reduceOnly">) =>
      engine.getViewPreviewOrderInstruction({ ...core, trader, side: args.isBuy ? SIDE_BUY : SIDE_SELL,
        limitTick: args.tick, lots: args.size, reduceOnly: args.reduceOnly }),
    accountRisk: (trader: number) => engine.getViewAccountRiskInstruction({ ...core, trader }),
  };
}
export type SolanaTrader = Awaited<ReturnType<typeof solanaTrader>>;
