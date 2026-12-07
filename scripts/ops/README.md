# Solana market-ops supervisor

`solana-supervisor.mjs` runs one Solana deployment's workers as supervised processes, each with its own key and journal: market-ops (keeper, buy and sell makers, sampler), plus any INDEX publishers (`publishers`) and native-market keepers (`nativeTargets`) listed in the configuration.

```sh
npm --prefix oracle/services/market-ops run build:solana   # writes out/solana-main.js
npm --prefix packages/pricefeed run build                  # publishers and native keepers
node scripts/ops/solana-supervisor.mjs check|runway|run <supervisor.json>
```

`check` verifies the deployment, the build trust and every role key; `runway` reports fee runway; `run` checks the same and then starts the workers. The configuration is `solana-supervisor.example.json` copied outside the repository: the verified manifest and trust file, the RPC URL, a private state directory, and each role's keypair path and fee budget.

- One supervisor per state directory: it holds an exclusive lock and writes `supervisor-status.json`.
- A worker that exits is restarted or blocked by `exit-policy.mjs`: transient RPC failures, a fenced writer and out-of-memory restart with backoff; integrity, identity, money and lock failures block for operator review. A blocked worker stops its group; a fenced writer stops every writer.
- Worker output is logged with secrets and provider URLs redacted.

The hosted devnet stack runs the same roles through `solana/scripts/devnet/services.sh` instead.
