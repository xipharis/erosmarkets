// CP12: the Solana build's `@/lib/trader`. Components build owner calls through `ownerTrader(engine, owner)` and
// spread them into `useTx().run`. On Solana the same method names return the same call descriptions as the EVM SDK
// (`@eros-oracle/oracle-sdk` `createTraderClient`): target, function name and arguments, with the vault PDA and the
// collateral mint in place of the vault and token contracts. So the money ledger (`ledgerFlow`), the instant-signing
// rule (`instantAllowed`) and every component stay unchanged; `lib/solana/run-calls.ts` turns each description into
// the engine instruction. Only markets in the verified manifest are accepted.
import type { Abi } from "viem";
import { deployment, marketByEngine } from "@/config/deployment";

const U64_MAX = (1n << 64n) - 1n;
const atomsOf = (atoms: bigint) => {
  if (typeof atoms !== "bigint" || atoms <= 0n || atoms > U64_MAX) throw new Error("Enter an amount greater than zero.");
  return atoms;
};
const orderIdOf = (id: number) => {
  if (!Number.isSafeInteger(id) || id < 1 || id > 0xffffffff) throw new Error("Invalid order id.");
  return id;
};
export type PlaceOrder = { kind: number; isBuy: boolean; reduceOnly: boolean; tick: number; size: bigint; maxFills: number; expiryBlock: number | bigint };

export function ownerTrader(engine: string, owner: string) {
  const market = marketByEngine(engine);
  if (!market) throw new Error("This market is not in a verified deployment.");
  const vault = deployment.risk.collateralVault, token = deployment.risk.collateralToken;
  const call = (address: string, functionName: string, args?: readonly unknown[]) =>
    ({ address: address as `0x${string}`, abi: [] as Abi, functionName, ...(args ? { args } : {}) });
  return {
    approve: (atoms: bigint) => call(token, "approve", [vault, atomsOf(atoms)]),
    deposit: (atoms: bigint) => call(vault, "deposit", [atomsOf(atoms)]),
    allocate: (atoms: bigint) => call(vault, "allocate", [market.engine, atomsOf(atoms), false]),
    placeOrder: (value: PlaceOrder) => call(market.engine, "placeOrder", [value]),
    cancel: (orderId: number) => call(market.engine, "cancel", [orderIdOf(orderId)]),
    cancelAll: () => call(market.engine, "cancelAll"),
    release: (atoms: bigint) => call(market.engine, "release", [atomsOf(atoms)]),
    withdraw: (atoms: bigint) => call(vault, "withdraw", [atomsOf(atoms)]),
    claim: () => call(vault, "claim", [market.engine, owner]),
  };
}
