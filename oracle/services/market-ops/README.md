# market-ops

The Solana market operator: one process that runs each market's keeper, buy and sell perp makers and depth sampler as separate roles, each with its own key, fee budget and transaction journal.

```sh
node --import tsx src/solana-main.ts check  <market-ops.json>   # verify the manifest, build trust and every role key
node --import tsx src/solana-main.ts runway <market-ops.json>   # fee runway per role
node --import tsx src/solana-main.ts run    <market-ops.json>   # run the roles every intervalMs
npm run build:solana                                            # out/solana-main.js for the supervisor image
```

The configuration (outside the repository) names the RPC, the verified manifest and trust file, a private state directory and, per role, a keypair path and fee budget. Keypairs inside the repository are refused.

- **Keeper:** drives every market through its stages: `touch`, epoch rollovers, floor sweeps, liquidations, halt, resolution requests, snapshot and payout preparation, finalization.
- **Makers:** quote both sides around the INDEX and repair after epoch changes; they never leave orders at a stale epoch.
- **Sampler:** records book depth with `sample_perp`.

Each role holds an exclusive lock on its journal; a restart reconciles in-flight transactions before sending anything new. On devnet the roles run from `solana/scripts/devnet/services.sh`.
