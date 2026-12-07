# Privy delegated signing and protection

Normal trading uses the selected Privy embedded wallet or a connected Solana wallet, and needs only the public Privy app id in `frontend/.env.local`. This service adds optional server-side signing for Privy embedded wallets: one-click trades and background protection rules (stop loss, take profit, cancel before close, margin and backing guards).

## How it is constrained

- Each mode is a separate Privy signer bound to a policy that allows only `eros-engine`'s `place_order`, `cancel` and `cancel_all` for the listed markets, plus the Compute Budget limit and price instructions, both capped. Protection orders are reduce-only IOC. Nothing else is signed: no transfers, withdrawals, releases or other programs.
- The service only signs (`signTransaction`). The shared transaction journal (`packages/solana-tx`) broadcasts the signed bytes and reconciles them through finalization, so an uncertain request is reconciled, never sent twice.
- Users grant and revoke each signer from **Background permissions** in the wallet menu. Revoking stops new signatures; transactions already broadcast may still confirm.

## Run it

1. Generate the policy definitions from `frontend/` with `npm run privy:policies -- src/config/public-manifest.solana.json <automation-config.json>` and create the signers and policies in the Privy app. Put their ids and authorization keys in the server-only entries of `frontend/.env.local`; never in a `NEXT_PUBLIC_` variable.
2. Copy `solana.example.json` outside the repository, set the RPC, the trust file, a private state directory and the fee budgets, and point `SOLANA_AUTOMATION_CONFIG` at it.
3. Run the worker from `frontend/`: `npm run automation`. It is a single persistent process with its journal on durable storage.

`solana.ts` runs single commands against the same configuration (`run`, `once`, `trade`, `create-rule`, `reconcile`, `cancel-rule`).

Price rules use the engine mark. A triggered IOC can fill partially or not at all; a rule never repeats its transaction to chase the remaining size. After a crash, a rule in `sending` or `uncertain` is never replayed automatically: inspect its journal and the wallet's activity, then reconcile it.
