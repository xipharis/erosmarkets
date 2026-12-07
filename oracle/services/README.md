# Oracle and market services

Each service has a Solana entry point (`src/solana-main.ts`, run with `npm run start:solana`; most read their configuration from `SOLANA_SERVICE_CONFIG`) and signs only with its own role key, kept outside the repository. Every transaction is journaled before it is sent (`packages/solana-tx`), and state counts as final only at `finalized` commitment.

| Service | Role |
|---|---|
| `market-ops` | Keeper, perp makers and sampler for every market (see its README) |
| `keeper` | The keeper's job planners (resolution and engine stages), used by `market-ops` |
| `panel-runner` | The AI panel: snapshots the evidence, asks three models from three providers, calibrates, signs the result with ed25519 and submits it; complete only once the matching `PanelResultAccepted` is finalized |
| `committee-console` | The human committee's review console; members sign proposals with ed25519 and its relayer submits `submit_reviewed_proposal` |
| `watchdog` | Re-checks proposals against the feed and the model, sends heartbeats and disputes a wrong assertion through `dispute_via_venue` |
| `snapshotter` | Builds the evidence snapshot (allow-listed pages, size limits) and its canonical hash |
| `local-integration` | The read model and listing helper for local runs |

The CRE listener and the resolution workflow are in `oracle/workflows`. The whole set runs together on a private validator with `python3 solana/scripts/local_stack.py`.

Keep each service's state directory on persistent storage and run one process per role and deployment: the journals and locks assume a single writer.
