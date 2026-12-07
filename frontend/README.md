# Eros Markets frontend

The Next.js trading app for Eros Markets on Solana: markets, the perp terminal, OpenBook spot trading, portfolio, resolution and docs.

## Run locally

The app trusts one deployment: the verified manifest committed at `src/config/public-manifest.solana.json` (Solana devnet). Before reading or writing it checks the RPC's genesis hash, every program's deployed bytes against the pinned build hash, upgrade authorities, PDAs and lookup tables, and it never builds a transaction for a market outside the manifest.

1. Build the local packages the app imports, then install:

   ```sh
   for p in ../solana/clients ../packages/chain ../packages/solana-tx; do npm ci --prefix $p && npm run build --prefix $p; done
   (cd ../oracle && bun install --frozen-lockfile)
   npm ci
   ```

2. Copy `.env.example` to `.env.local` and set at least `NEXT_PUBLIC_PRIVY_APP_ID`, `SOLANA_RPC_URL` (and `SOLANA_HISTORY_RPC_URL` for a provider without archived history) and `SOLANA_INDEXER_URL`. Allow your local URL in the Privy app. Without a Privy app id you can still browse, you just can't sign anything.

3. `npm run dev`, then open `http://localhost:3000`.

Provider URLs that contain keys stay server-side: the browser reaches the RPC through `/api/solana-rpc` and the indexer through `/api/solana-indexer`. Prices, the chart and history need the devnet services (publisher, makers, keeper, sampler) and the indexer; the hosted devnet stack provides them.

Other ways to run it:

- `scripts/solana-devnet-app.sh` serves the app against devnet with a local indexer.
- `scripts/solana-dev-stack.sh` and `scripts/solana-dev-app.sh` run it against a private local validator with a verified localnet manifest.

## Wallets

Login is through Privy: an embedded Solana wallet (email), or Phantom, Solflare, Backpack or another detected Solana wallet. Deposits are owner-signed token transfers, so there is no approval step. Each transaction states its compute-unit limit and price; a wallet may change only those values (some, like Solflare, set their own price), and the app refuses to send a transaction changed in any other way.

With an embedded wallet, **Instant trading** signs orders, cancels and the deposits that fund them without a prompt; withdrawals, releases and transfers always ask. Optional delegated signing for one-click trades and protection rules runs in `services/automation`.

## Appearance

Use the theme icon in the header to select **Light**, **Dark**, or **System** (the default). The choice is stored locally and synchronized across tabs.

## Verification

```sh
npm run typecheck
npm run test:unit
npm run test:integration
npm run test:validator   # needs a local validator stack (Agave 4.1.2)
npm run build
npm run test:e2e:solana  # Playwright on the local Solana stack
```

The storage-restriction browser check runs against a production preview: start Chrome with `--remote-debugging-port=9232`, then `node scripts/check-browser-storage.mjs http://localhost:3000 9232`. It blocks storage, checks the public UI and restores storage; it does not authenticate or send transactions.
