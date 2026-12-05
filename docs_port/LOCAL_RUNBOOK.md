# Local runbook: the Solana product on one private validator (CP13)

One command brings up the whole Solana product locally: the programs, listed markets, the shipped services, the CP11 indexer and, if you want it, the app. It then runs market-lifecycle scenarios against it and audits the result. Nothing touches devnet or mainnet.

## Prerequisites

The pinned tools from `docs_port/TESTING.md`: Node 24.21.0, Python 3.15 (`.python-version`), Rust 1.96.0, Anchor 1.2.2, Agave 4.1.2 (`solana-test-validator`, `agave-ledger-tool`) and Foundry 1.8.3. You also need:

- SBF programs built (R7/R9b) and the mock forwarder (`bash solana/scripts/cre/build-forwarder.sh`).
- `solana/clients`, `packages/chain` and `packages/solana-tx` built, then `frontend` and `oracle` installed (the CP09 order).
- The CRE CLI 1.36.0 on `PATH`. The launcher reads the forwarder-state address that the CLI's simulation pins for `solana-devnet` from cre-cli's `supported_chains.go`; that address is never typed in.
- For the real-LLM panel row: in the git-ignored `.env`, an aicredits.in key as `AI_CREDITS_API_KEY` (or `CREDITED_API_KEY`), plus `GEMINI_API_KEY` and `GROQ_API_KEY`. The panel needs three models from three providers. The launcher passes on only these lines.
- Each stack's validator takes its own free port block (the driver locks it), so stacks can run side by side; `--parallel` does this for you.

## Bring the stack up (for a person)

```
python3 solana/scripts/local_stack.py
```

It deploys, lists the markets in `solana/scripts/local_stack_scenarios.json`, funds the makers, starts market-ops (keeper, makers, sampler), the CRE listener, the watchdog and the indexer, and then serves the app on http://localhost:3000 with `NEXT_PUBLIC_CHAIN=solana`. Ctrl-C stops everything and removes the validator, its ledger and the keys.

To move a market through its lifecycle while the stack is up, use another terminal:

```
python3 solana/scripts/local_stack.py advance --to wind-down|reduce-only|halt|resolved
```

**Clock limit (Agave 4.1.2):** the first jump lands exactly. After a jump the chain clock stops advancing while slots keep going, and every later jump overshoots by hours. Choose the one stage you want to show and jump to it once. Restart the stack to show another stage. On devnet, scheduled markets show the full lifecycle in real time (CP14).

## Scenarios, audit and the chaos pass (R11)

```
python3 solana/scripts/local_stack.py --scenario all            # or a comma-separated list of rows
python3 solana/scripts/local_stack.py --scenario all --chaos     # randomly kills services; the runner restarts them
python3 solana/scripts/local_stack.py --scenario all --parallel  # one stack per row, at most --jobs (3) at once
```

`--parallel` gives each row its own validator, indexer port, keys and output directory (`tmp/solana-dev/<row>/`, with its own audit), so one row's failure cannot hide another's. Three stacks at once suit a 10-core, 16 GB Mac; more turn confirmation waits into false failures. A row marked `blocked` in the table is skipped by `all` (with its reason) and still runs by name.

Each row of `local_stack_scenarios.json` is one listed market on the shared validator and clock. The runner (`frontend/tests/support/cp13-stack.mts`):

1. trades against the makers' quotes;
2. `native_market`: splits USDC into YES and NO, buys YES on the OpenBook book and merges a pair (each balance checked against the table's hand arithmetic);
3. `liquidation`: waits until the keeper promotes the market's pricing (leverage admitted), opens a leveraged long sized from the Python reference (250 lots on 81,910 atoms, below MM once the mark is under 0.3488), steps the INDEX down 0.030 every 130 s to 0.290 (under the 0.10-in-300 s movement guard) and waits for the keeper to liquidate it;
4. makes the run's one exact clock jump (T + 360 s of the resolving markets, inside their CRE L1 window and inside the reduce-only companion's last hour);
5. checks reduce-only admission once the keeper has rolled the accounting epoch;
6. waits for the keeper to halt and request resolution, and for the CRE listener to deliver the L1 report;
7. `perp_invalid` (no feed): waits for the shipped panel runner to submit the real models' result (through aicredits; the placeholder calibration routes it to review), then two committee members sign the table's outcome in the shipped committee console and its relayer submits;
8. `disputed_resolution`: a scripted disputer posts the assertion's bond in eros-venue and the venue arbiter answers;
9. jumps past liveness, then claims and checks every payout and the refused second claim, and redeems the native YES and NO.

Then `solana/scripts/audit_local_run.py` checks, from chain state, the indexer and the service journals:

- vault atom conservation;
- one indexed `Paid` per claimant, equal to the wallet delta;
- for the liquidation row (no resolution), one finalized indexed `LiquidationOutcome` closing exactly the lots the chain shows;
- finalized indexer rows that match the oracle accounts;
- no stuck journal entries;
- at least one finalized forwarder report (CRE `ReportAttempt`) per resolved market.

Output goes to `tmp/solana-dev/`:

- `cp13-stack.log` holds every runner and service line. A stalled step repeats `still waiting at: <step>` each minute.
- `cp13-result.json` and `cp13-audit.json` hold the results.
- `cp13-chaos.log` lists the kills in a chaos pass.

Exit 0 only if every scenario and every audit check passes.

## Keys and safety

Every key is generated per run in a private temporary directory outside the repository (mode 0700) and is removed on exit. Manifests and results in `tmp/solana-dev/` are public data. A manifest from one run is meaningless on another machine, because each run has its own chain.

## Handoff

```
python3 solana/scripts/export_local_handoff.py
```

This writes `tmp/solana-local-handoff.zip`. It contains the uncommitted tracked changes as a patch, the new Solana-port sources, this runbook and the last run's public results. The EVM exporter's path rules apply unchanged: no keys, dotenv files, journals or ledgers. Review the patch before you share it.

## When something fails

- **`transaction … not confirmed`:** the line has the signature, its status and the processed/confirmed/finalized slots. A transaction that expired without landing is resent at most twice; anything else fails the run.
- **`<service> exited …; restarting` right after a clock jump:** usually `Block not available for slot N`, because the services read a block that the jump skipped. They recover on restart.
- **`still waiting at: <market>: leverage admitted`:** pricing promotion needs valid INDEX, perp and basis windows; the runner prints each window once a minute. Empty perp and basis windows mean the makers' quotes are not resting (check the market-ops `cleanup` lines).
- **The panel row waits at `in committee review`:** the panel runner needs `CREDITED_API_KEY` (from `.env`); its errors are the `[panel-runner]` lines.
- **The stack stops at setup:** check for another validator on the machine (`ps -ax | grep solana-test-validator`).
