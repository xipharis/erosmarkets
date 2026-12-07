# @eros/pricefeed

The INDEX price publisher and the native-market spot tools for Eros Markets on Solana.

## What is here

| Path | Role |
|---|---|
| `src/polymarket.ts`, `collector.ts`, `book.ts`, `source-buffer.ts` | Collect a Polymarket order book, keep raw snapshot evidence and compute the impact-VWAP INDEX over a listed depth |
| `src/native/dex-observation.ts`, `dex-publisher.ts` | The same INDEX from a native market's finalized OpenBook YES book |
| `src/solana-service.ts`, `solana-pipeline.ts`, `solana-publication.ts` | Sign each observation with the publisher's ed25519 key and submit `submit_observation`; the journal advances only when the matching `ObservationAccepted` is finalized, and settled evidence older than `SOLANA_PUBLISHER_KEEP_HOURS` is pruned |
| `src/native/dex-spot.ts`, `spot-follow.ts` | The spot maker's ladder on both outcome books, centred where net YES demand moved it |
| `src/native/dex-keeper.ts`, `dex.ts`, `dex-chain.ts` | OpenBook crank, complete-set split/merge/redeem and the native keeper |
| `scripts/native-spot/solana-ops.ts` | The operator CLI (below) |

## CLI

```sh
npm run build
scripts/native-market/solana-ops.sh <command> <engine> [arguments]   # from the repository root
```

Commands include `publish` (the INDEX publisher), `spot-follow` and `spot-quotes` (spot maker), `cancel-spot`, `crank`, `split`, `merge`, `redeem`, `keeper` and `cp10-keeper`; run with `--help` for the full list. Keypairs are read from files outside the repository (`SOLANA_KEYPAIR`, `SOLANA_PUBLISHER_KEYPAIR`, `SOLANA_MAKER_KEYPAIR`), and devnet writes require `EROS_ALLOW_DEVNET_WRITES=1`.

## Tests

```sh
npm test                 # builds, then runs every test in dist/test
npm run test:reference   # the independent impact-vector fixtures (Python)
```

On macOS, run the tests with `TMPDIR` set to its real path (`/private/var/...`): the journals refuse a directory reached through a symlink.
