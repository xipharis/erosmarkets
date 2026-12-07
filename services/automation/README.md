# Optional Privy signing and protection

Normal trading uses the selected Privy embedded or connected external wallet. The public App ID already in `frontend/.env.local` enables that flow. The Envio token in `oracle/indexer/.env` enables indexing. Neither is a server authorization key.

## What is implemented

- Selected embedded-wallet export via Privy's UI; MON balance and faucet link.
- User-reviewed, optional one-click order/cancel requests, authenticated with a Privy access token.
- Separately granted background protection: stop loss, take profit, scheduled cancel-all, margin/backing guards, and optional claim delivery.
- Exact policy verification, wallet ownership and revocation checks, block-pinned previews, gas estimates, durable request IDs and an activity journal.
- Manual reconciliation of an ambiguous signature using the original Privy reference and a confirmed chain receipt. Reconciliation makes no transaction request.

External wallets use ordinary wallet confirmations; their private keys are never available to the server.

## Configure before enabling

Use a persistent Node process with `node:sqlite` available (tested with Node 25.9). Run the frontend and worker from `frontend/`, sharing one durable local SQLite file. This implementation is for one host; separate serverless instances with separate disks cannot coordinate requests or rules.

1. Generate review files with `npm run privy:policies`. Review `frontend/privy-policies/eros-trade.json` and `eros-protect.json`. This command does not create policies in Privy.
2. In the existing Privy app, create separate authorization keys, signer quorums and immutable policies for trading and protection. Configure the blank server-only entries in `frontend/.env.example` locally. Never expose them using a `NEXT_PUBLIC_` variable.
3. Verify the policies in Privy using an isolated test wallet: allow the listed engine methods; reject transfers, other engines/chains, arbitrary signing, and a protection order with `reduceOnly=false`. The decoded tuple restriction must be tested against real Privy enforcement before enabling protection. Local SDK doubles establish application checks only.
4. Run `npm run automation` in `frontend/`. Keep the worker supervised and the SQLite file on persistent storage. Keep the database private and back it up using SQLite's backup facility (including active WAL data).
5. Log in, select the embedded wallet, open Trading permissions and explicitly grant the desired signer. The app verifies the remote policy before offering a grant. Users can revoke all additional signers from this panel.

The optional claim payer pays MON only for `claimTrader(owner)` on allowlisted engines; assets are paid to the owner. Leave `CLAIM_DELIVERY_PRIVATE_KEY` blank to disable it. Credentials, policy setup, user grants and real delegated signing have **not** been completed for this environment.

## Execution and recovery

Price rules use the engine mark. IOC reductions can fill partially or not at all. A rule never repeats its transaction to chase remaining size; inspect the result before creating a replacement. Rules stop when the position is flat/reversed, the market halts, or the rule expires. A running worker and network availability are required.

`requests` in SQLite records a stable request/reference ID, wallet ID, intent digest, state and known hash. An uncertain signing response pauses further server sends for that wallet. Do not delete the row or change it back to active. Find the original transaction in Privy's dashboard/logs and run:

```sh
# From frontend/, using the same .env.local and AUTOMATION_DB as the server:
npm run automation:reconcile -- REQUEST_ID PRIVY_TRANSACTION_ID
```

This checks Privy's reference ID, wallet and chain and requires a terminal Privy status and RPC receipt before releasing the wallet. If Privy cannot establish the original result, the pause remains. Normal wallet signing remains available, but the user must inspect pending wallet activity first.

After a worker crash, a rule in `sending` or `uncertain` is never automatically replayed. Inspect its journal/hash and the wallet's activity; reconcile the related request as above when possible. The original rule stays stopped. Create a replacement only after establishing the original transaction's outcome. A confirmed empty IOC is completed, not retried. Existing grants can be revoked from the wallet panel even when the signing service is disabled.

## Checks

```sh
cd frontend
npm run typecheck
npm test
npm run test:integration
npm run build
```

Server integration tests use SDK/RPC doubles. They are not evidence of live Privy policy enforcement, authenticated browser trading, or production uptime.

## Solana selection (CP10)

The EVM worker remains the default. From `frontend/`, use Node 24 and select the additive worker with `EROS_AUTOMATION_CHAIN=solana SOLANA_AUTOMATION_CONFIG=/private/automation.json npm run automation`, or run the private operator CLI:

```sh
node --import tsx ../services/automation/solana.ts run /private/automation.json
node --import tsx ../services/automation/solana.ts once /private/automation.json
node --import tsx ../services/automation/solana.ts create-rule /private/automation.json /private/rule.json
node --import tsx ../services/automation/solana.ts trade /private/automation.json /private/trade.json
node --import tsx ../services/automation/solana.ts reconcile /private/automation.json /private/request.json
node --import tsx ../services/automation/solana.ts cancel-rule /private/automation.json /private/cancellation.json
```

Copy `solana.example.json` outside the repository and configure independently reviewed manifest/trust paths, a persistent private state directory and explicit server fee budgets for each role. Every wallet uses its role's configured caps; users cannot override them. `totalFeeLamports` and `maxTransactions` reset at 00:00 UTC, with attempts counted on their signing day. Updated caps apply when the wallet journal next opens, including reductions below spending already recorded. Existing history remains intact; only chain, role and payer are immutable. The example's zero spend/transaction caps intentionally cannot fund execution. All CP10 write launchers currently require an owned local validator; a loopback proxy to a public cluster is also refused. No keys or credentials belong in these files in the repository.

Solana credentials are separate: `PRIVY_SOLANA_APP_ID`, `PRIVY_SOLANA_APP_SECRET`, and for each `TRADE` and `PROTECT` role, `PRIVY_SOLANA_<ROLE>_SIGNER_ID`, `PRIVY_SOLANA_POLICY_<ROLE>_ID`, `PRIVY_SOLANA_<ROLE>_AUTHORIZATION_PRIVATE_KEY`. The service rejects authorization keys, signer IDs or policy IDs shared across roles or with EVM. It verifies user ownership of a Solana embedded wallet, its exact policy, and its delegated grant immediately before signing. Only `signTransaction` is used: W1 journals signed bytes before broadcasting. Confirmed requests remain unresolved until finalized. All public keys retain their case.

The rule JSON contains `user`, `wallet`, `engine` and the existing `rule` shape. The trade JSON contains `user`, `mode` (`trade` or `protect`) and `intent`: `chain:"solana"`, `wallet`, allowlisted `engine`, `previewSlot` (decimal string), `clientNonce`, and the existing action. An order uses decimal `place.expirySlot` in place of EVM `expiryBlock`. Reconciliation input contains the returned request `id`; cancellation input contains `user` and rule `id`. This CLI is an operator tool, not a public API accepting unauthenticated user IDs. Browser enrollment and authenticated Solana UI routing belong to CP12.

Keep the entire state directory. It contains case-sensitive Solana rules/requests and one W1 transaction journal per wallet/role. Missing journals fail closed once requests exist. Reconciliation resumes the original operation and signature; expired operations are retired rather than rebuilding a stale trading intent. A finalized failure is recorded once and stops its rule, allowing independent requests to progress. Both Solana worker entrypoints share one loop and a process lock in this directory. Protection keeps the existing rule limits and `protectionDecision`, caps reductions to the actual position and preview, persists the trigger before signing, and completes after a finalized outcome. Unsigned view simulations perform reads without granting the delegated key permission to sign view instructions. No ALTs are used because Privy must inspect static market-account keys.

Optional claim delivery uses `claim:{keypairPath,budget}` with a separate private local Solana fee payer. It sends the existing permissionless `claimTrader` instruction to the owner's derived collateral ATA, through its own W1 journal. It does not create/fund token accounts or read the EVM claim key.

The owner approved the narrow Compute Budget extension in SD-40: `SetComputeUnitLimit` up to 1,400,000 CU and `SetComputeUnitPrice` up to each role's explicit budget. Both policies include exactly these two additional instructions, and the runtime compares against the cap in its private configuration. Regenerate policies using that configuration as described in [`frontend/privy-policies/SOLANA.md`](../../frontend/privy-policies/SOLANA.md). Live Privy acceptance/rejection, including native one-byte IDL support, remains **unverified** without a real Solana app; local structural/SQLite tests do not prove remote enforcement.
