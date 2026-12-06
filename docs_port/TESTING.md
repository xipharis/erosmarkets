# Testing during the port

Testing has two layers:
1. **Checkpoint workflow tests.** Each checkpoint file lists these under "Workflow tests". They are written first and committed with that checkpoint.
2. **The standing regression suite.** It's defined below and run in full at the end of every checkpoint, so earlier work and the live EVM product are re-checked every time.

## What a good test looks like here

- **Do test** multi-step journeys, state transitions and invariants across sequences. Good examples:
  - deposit → place a resting order → partial fill → cancel the rest → withdraw, with balances checked at each step;
  - a market walked through the leverage wind-down schedule;
  - a liquidation cascade with an adversarial book;
  - halt → bounded payout preparation in chunks → each trader claims exactly once.
- **Do test** adversarial orderings: stale epochs, replayed signatures, wrong accounts passed into an instruction, the same mutable account passed twice, actions in the same slot, a CU-exhausting book, a cancel racing a fill.
- **Do test** differential checks against an independent source: Python `Fraction` vectors, or the EVM implementation for parity. The expected numbers always come from the independent source.
- **Don't** write one test per getter, constant or trivial helper. **Don't** copy and paste near-identical cases. Use a table- or property-driven test with good generators instead. **Don't** re-test what a lower layer already proves unless the composition itself is what's being tested.
- Name each test after the workflow it proves (`deposit_trade_halt_claim_conserves_atoms`), not after a function.

## Standing regression suite

Run it from the repo root at the end of every checkpoint. Record each command and its exit code in the turn log. Rows marked "from CPxx" apply once that checkpoint is `done`.

| # | Area | Command | Since |
|---|---|---|---|
| R1 | EVM engine (untouched) | From `contracts/`: `FOUNDRY_PROFILE=ci FOUNDRY_FUZZ_RUNS=256 FOUNDRY_INVARIANT_RUNS=16 FOUNDRY_INVARIANT_DEPTH=32 forge build --sizes && FOUNDRY_PROFILE=ci FOUNDRY_FUZZ_RUNS=256 FOUNDRY_INVARIANT_RUNS=16 FOUNDRY_INVARIANT_DEPTH=32 forge test` on Foundry 1.8.3. The `ci` profile lifts the harness code-size limit, and the env vars give CI-sized fuzzing (~15 s locally for 930 tests). The EVM Solidity test suites were removed (owner, 2026-12-04); what remains are the port harnesses the Solana tooling generates and runs, and the vectors the Python reference reads. | CP00 |
| R2 | EVM oracle (untouched) | `cd oracle && forge build && forge test`. The full build is needed because the UMA sandbox artifacts (`Finder.json` etc.) are only produced by `forge build` and are loaded with `vm.getCode`. | CP00 |
| R3 | Python reference | `python3 -m unittest discover -s reference/tests/a -p 'test_a00[!2].py' && for d in b audit integration; do python3 -m unittest discover -s reference/tests/$d -p 'test_*.py' \|\| exit 1; done`. `test_a002` (the old task-runner tooling, which shells out to forge for every task) runs in `evm-deep.yml`. | CP00 |
| R4 | Frontend unit (EVM path) | `npm test --prefix frontend` and `npm run typecheck --prefix frontend`. `npm test` runs `test:unit` (no validator) and then `test:validator`: the seven Solana validator files (transport: `solana-finality`, `-pinned-read`, `-rpc-proxy`, `-send`, which share one validator; programs: `solana-ticket-preview`, `-ui-calls`, `-spot`, each on the CP09 fixture). CI runs `test:unit` in `frontend` and `test:validator` in the `service-validators` cp09 leg, which fails on any fail, skip, todo or cancel in either group. | CP00 |
| R5 | Rust workspace | `cd solana && cargo-build-sbf --tools-version v1.57 --arch v3 --manifest-path tests/math-bench/Cargo.toml && cargo test --workspace`. The CU benchmark loads the SBF build; it fails loudly if the build is missing. Also scan the SBF build output for "overflows the maximum allowed frame space": `cargo-build-sbf` prints it but exits 0. | CP02 |
| R6 | Reference-vector parity | `python3 solana/scripts/export_math_vectors.py --check && cd solana && cargo test -p eros-math` (reference vectors, directed rounding, domain/bounds, Solidity parity). After `forge build`: `python3 solana/scripts/sample_solidity_kernel.py --check` `python3 solana/scripts/sample_solidity_book.py --check` and `python3 solana/scripts/sample_solidity_engine.py --check` (the Solidity outputs the Rust kernel, book and risk engine are compared against; the engine sessions run only under the generator, which sets `EROS_ENGINE_SAMPLE` and lifts forge's per-test gas and memory caps). | CP02 |
| R6c | Preview package | `sh solana/clients/preview-math/build.sh && npm test --prefix solana/clients/preview-math`: the WASM build of `eros-math` on the same vectors (Python reference, and bit-exact against the Solidity sample). Needs the `wasm32-unknown-unknown` target and `wasm-bindgen-cli` 0.2.130. | CP02 |
| R7 | Program tests + CU snapshot | `cd solana && anchor build -p eros_engine && diff <(python3 -m json.tool target/idl/eros_engine.json) <(python3 -m json.tool idl/eros_engine.json) && cargo test -p eros-engine-tests`. The tests load the SBF build and the committed IDL; `tests/cu.rs` fails on any instruction over the 1.4M limit or more than 5% above `solana/snapshots/engine-cu.json` (`EROS_CU_WRITE=1` rewrites it after a reviewed change). The test `every_instruction_fits_and_matches_the_snapshot` also checks all 55 mapped IDL event variants (SD-18); `every_mapped_event_is_emitted_by_some_workflow` is its helper, not a separate test. CI runs the workflows after its `cargo-build-sbf` step, excluding the snapshot test there so `cu-check.sh` runs it once. It also rebuilds the engine with `--config 'profile.release.package.eros-risk.debug-assertions=true'` and reruns every workflow, including all CU journeys, to check pricing memo invalidation in SBF; with `EROS_MEMO_SBF` set the snapshot test skips only its CU comparison. `EROS_MEMO_SBF` selects that artifact and grants 4× CU for assertion overhead; the normal release suite retains the real CU limit. CI job `idl-diff` runs the five normalized IDL diffs (engine, oracle, oracle_testnet, venue, native) with the hash-pinned Anchor 1.2.2 release binary (`anchor idl build`), only when `solana/programs/**` or `solana/idl/**` changed in the push or PR (owner decision, 2026-12-02; a new branch or unreachable base always runs it). A change only in `solana/crates/**` or `Cargo.lock` that alters an IDL type does not trigger it; run the diff locally then. Also `python3 solana/scripts/gen_engine_bindings.py --check` and `python3 -m unittest solana/scripts/test_gen_engine_bindings.py` (the generator refuses an engine error it cannot name). and `bash solana/scripts/cu-check.sh` (CP06: fails above the snapshot + 5%) | CP05 |
| R8 | EVM↔Solana parity harness | `bash solana/scripts/parity.sh` | CP06 |
| R9 | Oracle program tests and CU snapshot | From `solana/`: `anchor build`, `cargo-build-sbf --tools-version v1.57 --arch v3 --manifest-path programs/eros-oracle/Cargo.toml --sbf-out-dir target/deploy-testnet --features testnet`, and `bash scripts/cre/build-forwarder.sh`. Then `cargo test -p eros-oracle-tests`, `cargo test -p eros-oracle-tests --features testnet --test faucet_journey`, `node scripts/oracle_sig_vectors.ts --check`, and `bash scripts/cu-check.sh`. The CU script checks engine, oracle/venue and (from CP08) native snapshots, requires every instruction to be measured and enforces at least 10% headroom below 1.4M CU. Rewrite only the reviewed snapshot using the scoped collector, e.g. `EROS_CU_WRITE=1 python3 scripts/oracle_cu.py --native`; never refresh a frozen baseline as a side effect. Scan all SBF logs for stack-frame overflow. | CP07 |
| R9b | Native markets and DEX | From `solana/`: `bash scripts/fetch_dex.sh`, fresh `anchor build`, `diff <(python3 -m json.tool target/idl/eros_native.json) <(python3 -m json.tool idl/eros_native.json)`, and `cargo test -p eros-native-tests`. From the repository root: `npm run build --prefix packages/pricefeed && node --test packages/pricefeed/dist/test/native-dex.test.js` (the root cwd is required to reproduce CI). The fixture is the SHA-256-pinned official OpenBook source build approved in SD-12: `fetch_dex.sh` verifies source/dependency/IDL/artifact pins for the native build host (`darwin-arm64` or `linux-x86_64`) and uses legacy platform-tools v1.37 directly for OpenBook while preserving the managed Eros v1.57 toolchain. The two host distributions produce distinct reproducible ELFs; fixture readers require one of the recorded exact hash/size pairs. The old devnet dump lacks FillOrKill; a mock does not satisfy this row. Back in `solana/`, `python3 scripts/native_vectors.py --check` validates Python-reference payouts. `python3 scripts/oracle_cu.py --native` checks every native instruction and each new oracle spot CPI path against `snapshots/native-cu.json` at +5%, with ≥10% headroom under 1.4M CU. The same lifecycle must also pass `bash scripts/native-validator.sh`; first install the pinned packages with `npm ci --prefix packages/pricefeed` and `npm ci --prefix frontend` from the repository root, and provide `solana-test-validator` plus `agave-ledger-tool` 4.1.2. The driver uses private ledgers and verified rooted snapshots to advance actual Clock without changing program deadlines. The driver runs the shipped publisher, spot quotes, complete-set arbitrage, crank and keeper against real programs and checks actual `dexTrades` RPC history. It compares the submitted 280-byte packet to Rust on unchanged finalized DEX accounts. The LiteSVM INVALID lifecycle covers the full 24-hour index window at 0.53; the private validator retains the missing-data 0.5 fallback (owner-approved audit scope). The 12-case solvency property includes a real OpenBook place/fill/consume/settle operation, plus fractional-atom bilateral SPL transfers, burns and donations. Shared Rust/TS book vectors, including a nonzero-price packet and out-of-domain depth boundary, live once in `tests/fixtures/openbook-devnet-book.json`. | CP08 |
| R10 | Services unit/integration | the individual commands in “CP10 service validation” below | CP10 |
| R10b | Indexer | `cd solana/indexer && npm ci && npx tsc --noEmit -p . && npm test` (store, Hasura-shaped API vs Envio's surface, every extracted consumer query, handlers, decoder, projector incl. `fork_skipped_confirmed_slot_leaves_no_rows`, replay reset: `interrupted_replay_is_completed_on_next_start`, `interrupted_replay_never_keeps_advanced_cursors`, `replay_refused_at_verification_keeps_last_projection`; service: `poll_waits_leave_no_listeners_and_shutdown_is_prompt`, HTTP `operationName` selection). CI (`solana-port.yml`): typecheck and this suite in the `frontend` job; the `indexer` service-validator job runs it with `EROS_CP11_VALIDATOR=1` and fails on any fail, skip, todo or cancel or fewer than 50 passes. On a private validator (after `anchor build`, `bash scripts/fetch_dex.sh` and the CP08 driver's `npm ci`): `EROS_CP11_VALIDATOR=1 node --import tsx --test test/workflows.test.ts` runs `cp11_validator_scenario` (engine-tests) and `cp11_validator_dispute` (oracle-tests) and checks the lifecycle projections, restart/replay and `consumer_queries_match_evm_fixture_shapes`. Regenerate the EVM fixture only from `oracle/indexer` (after its `pnpm install`): `npx vitest run --root . --dir ../../solana/indexer evm-fixture/export`. All of this runs on SQLite; the Postgres store (`--postgres`) is **unverified** until it is run against a Postgres server. | CP11 |
| R11 | Local end-to-end | `python3 solana/scripts/local_stack.py --scenario all` (seven rows, including liquidation since CP14, then `audit_local_run.py`; `--parallel` runs one stack per row, three at once), and the chaos pass `--scenario all --parallel --chaos`. Needs `CREDITED_API_KEY` (or `AI_CREDITS_API_KEY` in `.env`) for the real panel; `docs_port/LOCAL_RUNBOOK.md`. CI: `workflow_dispatch` or a tag only (owner). | CP13 |
| R12 | **Browser check** | the protocol below, **only when a change can affect what the browser shows**: anything under `frontend/`, the SDKs or ABIs/IDLs it imports, the deployment manifest, or the contracts/programs/services/indexer it reads from a running deployment. Checkpoints that only add new code under `solana/` (CP02–CP04, for example) skip it; record the skip and the reason. | CP12 (and any earlier change that touches the frontend's inputs) |
| R14 | Mapping and spec-delta guards | after `forge build` in `contracts/` and `oracle/`: `python3 solana/scripts/check_mapping.py && python3 -m unittest solana/scripts/test_check_mapping.py solana/scripts/test_check_deltas.py && python3 solana/scripts/check_deltas.py` (`--strict` from CP15; it exits 1 while SD-31's CP14 test is missing and SD-04 is open, both recorded in STATUS.md) | CP01 |


If a row's tool is missing, that row is `unverified`, not passed.

## CP15 fuzzing

Coverage-guided fuzzing with `cargo-fuzz` 0.13.1 (libFuzzer, `libfuzzer-sys` 0.4.13) on the pinned nightly `nightly-2026-06-05`. `solana/fuzz` is its own workspace, and its `Cargo.lock` started as a copy of `solana/Cargo.lock`, so shared dependencies match the tested build. Install the tool with `cargo +nightly-2026-06-05 install cargo-fuzz --version =0.13.1 --locked`.

| Target | What it drives | What must hold |
|---|---|---|
| `book_ops` | `eros-book` with the scripted risk double of its tests: place (limit/IOC/post-only, expiry, max fills), cancel, cancel-all, slot advance, failing makers | the tests' `check_invariants` after every accepted step, and the book is never crossed |
| `risk_engine` | `eros-risk` + `eros-book` on the CP04 leveraged (calibrated 5x) market with four funded traders: places, cancels, top-ups, index/perp observations, time steps, rollovers, liquidations; a failed instruction is rolled back | the vault custody identity in Q and INV-03 (`custody_check`) after every step; no panic |
| `oracle_host` | the listing rules' URL, host, template and parameter parsers (`eros-oracle-core::host`) | no panic; a found substring is really there; a host is a slice of its URL |
| `sig_parsers` | eros-oracle `sig::signers` and eros-engine `verified_signer` over arbitrary Ed25519-precompile instruction data in a real instructions-sysvar layout | no panic; only precompile instructions are accepted, with exactly the declared entry count (oracle) or one entry (engine), and the returned digest is in that instruction's own data |

The recorded duration is **one hour per target**, with all four run in parallel (owner-approved CP15 task, 2026-12-06):

```
cd solana/fuzz
for t in book_ops risk_engine oracle_host sig_parsers; do
  case $t in book_ops|risk_engine) L=1200;; *) L=4096;; esac
  cargo +nightly-2026-06-05 fuzz run -O $t -- -max_total_time=3600 -max_len=$L -print_final_stats=1 &
done; wait
```

Every crash (`solana/fuzz/artifacts/<target>/crash-*`) becomes a regression test in the crate it exercises before the fix. Corpora and artifacts are not committed. The results are in `docs_port/SECURITY_REVIEW.md`.

## CP09 reproducible package and live workflows

Use the existing pinned Node **24.21.0**, Python **3.15** (`.python-version`, with `numpy==2.5.2` for R3; CI's `setup-python` reads the same file), Bun **1.3.13**, Foundry **1.8.3**, Rust **1.96.0**, Anchor **1.2.2** and Agave **4.1.2**. Build the SBF programs and the approved OpenBook fixture with the R7/R9b commands first. Serialize Cargo/Anchor commands sharing `solana/target`; the TypeScript harness explicitly selects Rust 1.96.0. No public RPC, wallet or deployment is used by these workflows.

From the repository root, prepare local compiled dependencies before npm packs the frontend's file dependencies:

```sh
npm ci --prefix solana/clients
npm run build --prefix solana/clients
npm ci --prefix packages/chain
npm run build --prefix packages/chain
npm ci --prefix packages/solana-tx
npm run build --prefix packages/solana-tx
sh solana/clients/preview-math/build.sh
npm ci --prefix packages/risk-sdk
(cd oracle && bun install --frozen-lockfile)
npm ci --prefix packages/pricefeed
npm run build --prefix packages/pricefeed
npm ci --prefix frontend
npm ci --prefix solana/tests/cp09
npm run typecheck --prefix solana/tests/cp09
npm test --prefix solana/clients
npm run check:generated --prefix solana/clients
npm run check:manifest-schema --prefix solana/clients
for p in oracle-sdk feedspec oracle-cli; do
  (cd "oracle/packages/$p" && bun run typecheck && bun test)
done
npm test --prefix packages/risk-sdk
forge build --root contracts
npm test --prefix packages/chain
```

`packages/chain` tests call `solana/tests/cp09/workflows.test.ts`: one owned Anvil journey and one real private-validator workflow, each deposit → allocate → place → decode order → cancel → release → withdraw, with hand-calculated balances, confirmed events, return values and subscription cleanup. The Anvil path uses existing EVM ABI files and its full INDEX window. The Solana path uses generated instructions/decoders, a signed historical sample covering the existing 60-second INDEX requirement, view return decoding and an actual failing preflight. Rust helpers only deploy/configure/fund the fixture. Trading, signing and verification run through shipped TypeScript clients, SDKs and adapter. Temporary keys travel over stdin; no keys or build binaries are tracked.

The same validator workflow signs observation/panel/reviewed payloads through the SDK, creates and activates a real ALT, refuses an oversized no-ALT packet, and accepts three reviewed signatures with a 256-byte URI. It initializes a linked native vault and extends native ProgramData by the loader's minimum 10,240 bytes to test real padding. Manifest generation and verification run through the shipped CLI. One compact tamper table covers trust-pin rows (pinned ELF hash ≠ deployed, pinned length leaving a non-zero ELF tail, pinned upgrade authority ≠ chain), program ID/hash/authority, PDA, mint decimals, genesis/cluster, verification block/deploy slot, configuration, market binding and replaced/omitted ALTs. `manifest_verifier_rejects_program_hash_mismatch` is included. The CLI reads the resulting on-chain resolution through the SDK and refuses a manifest whose oracle id is not canonical (`MANIFEST_PROGRAM_ID_MISMATCH:oracle`). Workflow counts are exact and derived by hand from the emit sites (comment in `workflows.test.ts`): Solana 8 transactions / 33 decoded / 28 subscribed events; EVM 7 / 22 / 25. `packages/chain/test/events.test.ts` is the event-CPI extraction table (foreign self-CPI ignored; Eros event authority enforced; engine `BookGrown` decoded from IDL bytes); it runs with `node --test` and no validator.

The workflow writes its generated manifest to `artifacts/port/CP09/public-manifest.solana.json` (ignored), so test runs leave the tree clean. The committed `frontend/src/config/public-manifest.solana.json` is a localnet example whose validator no longer exists; CP14 replaces it. The EVM manifest and ABI files stay unchanged. The manifest CLI is also directly usable:

```sh
node solana/scripts/manifest.ts generate --rpc "$CP09_RPC" --trust "$CP09_TRUST" --selection "$CP09_SELECTION" --artifacts solana/target/deploy --out "$CP09_MANIFEST"
node solana/scripts/manifest.ts verify --rpc "$CP09_RPC" --trust "$CP09_TRUST" --manifest "$CP09_MANIFEST"
```

Trust input contains independently recorded cluster/genesis, canonical program addresses, whole-ELF SHA-256/lengths, upgrade authorities and selected ALT addresses. Selection contains actual market IDs (32-byte hex) and ALT addresses. Do not derive trust pins from the candidate manifest. Generation checks the trusted hashes against local artifacts and executable chain bytes; verification checks the chain directly. `generate.mjs --check` regenerates into a temporary directory and compares exact file sets and contents; its test table proves refusal of modified, missing, unexpected generated files and hash drift. `cargo +1.96.0 test --manifest-path solana/Cargo.toml -p eros-engine-tests --test client_layouts` checks the necessary opaque-layout bridge against canonical Rust definitions (it runs inside R7's `cargo test -p eros-engine-tests`). These checks are wired into `solana-port.yml`.

Passing automated workflows does not replace R12.

## CP10 service validation

Use the CP09 pinned tools above, with Node **24.21.0** first on `PATH`. Solana service journals use `node:sqlite`, which pinned Bun 1.3.13 does not implement; the additive Solana launchers and Node workflow tests use Node plus pinned tsx. Existing EVM/Bun launch commands remain selectable. Build `solana/clients`, then `packages/chain`, then `packages/solana-tx`, and only then install `frontend` and `oracle`. Repack the frontend and Bun workspace after changing those compiled packages; a successful source build alone does not refresh a packed dependency. Keep the existing `frontend/.npmrc` during frozen installs.

On macOS, give test commands a canonical temporary-directory path, for example `TMPDIR=/private/tmp`. The existing pricefeed custody tests deliberately reject symlink ancestors; the usual `/var/folders/...` temp path traverses the `/var` symlink. Keep that protection and the tests unchanged. Export the pinned Python environment for the entire reference-test shell, including its loops, so the audit subprocesses see numpy.

Run the complete pricefeed suite on Linux with pinned Node 24.21.0 and Python 3. Eight existing process-supervision cases deliberately refuse other platforms; a macOS run cannot satisfy that row. A disposable test image derived from the service image may add Python without changing production runtime requirements or the tests.

Run each default service test command below; together they form R10. Record the command, cwd, exit and counts separately. The automation row is covered by the same execution as R4, rather than duplicating its test run. Existing tracked policy tests remain unchanged.

| Service / workflow | CWD | Command |
|---|---|---|
| Shared transaction recovery, scanner and composed publisher | repository root | `npm test --prefix packages/solana-tx` |
| Pricefeed, including native policy and new publisher composition | repository root | `npm test --prefix packages/pricefeed`. The 13 `deployment.test.js` cases need the pinned Linux runtime (`supervise.ts` refuses any other host by design), so on macOS they fail with `SERVICE_PINNED_LINUX_RUNTIME_REQUIRED`; run them in `node:24.21.0-bookworm` (Docker, e.g. colima): copy `packages/{pricefeed,chain,solana-tx}`, `solana/clients`, `oracle/packages/oracle-sdk` and `oracle/node_modules` into the container, point `node_modules/node/bin/node` at the container's node, then `npm run build && node --test --test-isolation=none dist/test/deployment.test.js`. |
| Makers, samplers, supervisor and existing Node operational policy | repository root | `node --import ./frontend/node_modules/tsx/dist/loader.mjs --test scripts/e2e/*.test.mjs scripts/e2e/manifest-selection.test.ts scripts/ops/*.test.mjs` |
| Existing Bun-native keeper and sampler policy | repository root | `bun test scripts/e2e/keeper-gas-policy.test.ts` |
| Keeper | `oracle/services/keeper` | `bun run test` |
| Market operators, including real keeper/maker validator workflow | `oracle/services/market-ops` | `bun run test` |
| Panel runner EVM/model/evidence regression | `oracle/services/panel-runner` | `bun run test` |
| Panel Solana finalized-result mismatch and failure checks | `oracle/services/panel-runner` | `npm run test:solana` |
| Real panel restart, committee signatures and CRE simulation | repository root | `bash oracle/services/panel-runner/test/solana-validator.sh` |
| Watchdog | `oracle/services/watchdog` | `bun run test` |
| Snapshotter | `oracle/services/snapshotter` | `bun run test` |
| Committee console | `oracle/services/committee-console` | `bun run test` |
| Local integration | `oracle/services/local-integration` | `bun run test` |
| CRE listener EVM queue regression | `oracle/workflows/listen` | `bun run test` |
| CRE listener Solana durable queue | `oracle/workflows/listen` | `npm run test:solana` |
| CRE resolution workflow | `oracle/workflows/resolution` | `bun run test && bun run typecheck` |
| CRE dryrun workflow | `oracle/workflows/dryrun` | `bun run typecheck` (its EVM-only test was removed, owner 2026-12-04) |
| Automation and generated Solana policy structure, also R4 | repository root | `npm test --prefix frontend && npm run typecheck --prefix frontend` |

The W1 validator workflow composes the publisher callback without duplicating the transport-recovery assertions. It kills a sender after acceptance, preserves exact wire across restart, drops another send until genuine finalized blockhash expiry, checks absence before replacement, and exercises scanner paging/cursor replay. It also checks that estimation probes carry no signatures and that the real validator refuses to broadcast one. Actual non-idempotent deposits expose double application. The publisher callback independently checks finalized observation identity and source sequence. The fault proxy changes transport delivery only; successful receipts come from the real validator. Unit tests using real SQLite or ed25519 with a doubled sender are identified separately in the receipt.

The market-operator workflow uses the same fault proxy and actual local programs. Its default command runs keeper convergence and maker epoch/index/fill stress. During failure repair only, `EROS_CP10_MARKET_OPS_FOCUS=keeper bun test test/solana-workflows.test.ts` omits the maker phase and reports `makerStress:false`; it cannot satisfy the complete workflow row. Run the unfiltered command at final integration.

The resolution validator workflow kills the panel process at prepared, pending, confirmed and finalized journal stages, verifies a single matching accepted result, exercises two real committee signatures, and delivers an actual scanned request through the CRE CLI and official simulation forwarder. Its disposable project explicitly selects the local Solana RPC; it does not require Monad access. Live DON delivery is a separate credential-dependent check.

Generate local Privy policy artifacts from `frontend/` with `npm run privy:policies -- --solana src/config/public-manifest.solana.json ../services/automation/solana.example.json`, substituting the independently verified target manifest and explicit private role budgets for actual provisioning. The owner approved the two narrowly capped Compute Budget instructions in SD-40; the active generator and runtime comparison require the same role cap. Generation makes no API changes. A real Solana Privy app must enforce acceptance of reduce-only protection and rejection of transfers, other programs/markets and non-reduce-only orders. Structural checks and local doubles do not satisfy that live row. Native one-byte Compute Budget IDL enforcement also needs live verification. No public deployment or spending is implied by these commands.

Production CRE DON delivery and provider archival/history coverage remain unverified. The owner supplied a development provider credential; only authenticated devnet health/genesis reads are verified. The actual local CRE CLI/sim-forwarder workflow must be reported separately from queue doubles. Final commands and coverage belong in [CP10-validation.md](CP10-validation.md); no local double can be reported as a live pass.

The `solana-port` workflow separates `evm` (R1/R2/R14/R6b), `reference` (R3), `solana-host` (R5/R6/R6c), `frontend` (R4/R10 and client/SDK checks), the path-gated `idl-diff`, and three SBF jobs: `solana-sbf` produces programs; `solana-sbf-workflows` consumes them for CU/R7/R8; independent `solana-sbf-memo` builds and checks its own engine. The IDL gate remains restricted to changes under `solana/programs/**` or `solana/idl/**`. `solana-host` builds preview WASM once at R6c and uploads `solana-preview-math`; `frontend` and the CP09 validator lane download it. `frontend` therefore needs `solana-host`, and `service-validators` needs both `solana-sbf` and `solana-host`. The validator matrix runs CP09 (plus the seven frontend validator files), transport/publisher, market-ops, native and the indexer independently. In `frontend`, the complete pricefeed suite runs before the client tests, because its build supplies the decoder `openbook.test.ts` compares against. The real panel/CRE validator and the Solana Playwright journeys run locally only (owner, 2026-12-06: removed from CI; the CI validator clock lags past the app's 30 s staleness bound, and CI has no `CRE_API_KEY`). The workflow runs on pushes and pull requests to `port/solana` and `port/solana-cp05-cp07`.

Local CI runs the workflow itself with act 0.2.99 in Colima (amd64 through Rosetta), for example from the repository root: `act push -W .github/workflows/solana-port.yml -j frontend --container-architecture linux/amd64 -P ubuntu-24.04=ghcr.io/catthehacker/ubuntu@sha256:98f0305e287b890fd3cc3cdbb6c85d158c1e185329bcdd04bc4a85bae3785924 --pull=false --container-daemon-socket - --artifact-server-path <dir> --local-repository taiki-e/install-action@v2=<copy>`. `-j` also runs the job's `needs` in the same run, so `solana-preview-math` passes between jobs through act's artifact server. Under Rosetta, `act` reports the VM's ARM64 as `RUNNER_ARCH` and `uname -m`, so `taiki-e/install-action` would install an aarch64 `wasm-bindgen`; `<copy>` is a local, untracked copy of that action with `RUNNER_ARCH=X64` set before its arch check. Not verifiable this way: `bun` under Rosetta fails `@noble/curves`' curve self-check (run those Bun tests natively), the CRE job (no secret), and hosted cache and artifact-service behaviour.

The preparation action's required `workflow` input selects six dependency profiles. Every profile builds clients → chain → solana-tx before installing the Oracle workspace; later installs are limited to the consumers below. The shared native driver requires pricefeed's pinned Node, and the CP09 harness supplies the tsx loader. `packages/chain/test/events.test.ts` runs through the CP09 package command only, removing the duplicate frontend invocation.

| Profile | Additional consumer installs / builds |
|---|---|
| `frontend` | risk-sdk, pricefeed, frontend, cp09; resolution and dryrun workspaces; market-ops `build:solana` |
| `cp09` | risk-sdk, pricefeed, cp09, frontend; downloads preview WASM |
| `transport-publisher` | pricefeed and cp09; builds pricefeed |
| `market-ops` | pricefeed and cp09; market-ops `build:solana` |
| `native` | pricefeed and frontend; builds pricefeed |
| `resolution` | resolution workspace; no extra npm consumer install |

The OpenBook fixture remains pinned and cached. The SBF and memo jobs explicitly restore/save Agave/platform-tools; memo saves the same key/path before running engine workflows, so a later test failure cannot discard an installed-tool cache. SBF artifacts contain checksummed public binaries tied to the source commit; no keys or ledgers transfer. Rust target caches and incremental builds remain disabled. The CRE job is visibly skipped and **unverified** without the repository secret; a local authenticated CRE pass does not verify production DON or live Privy. See [the audit receipt](CP10-validation.md#cp10-audit-consolidation-2026-12-02) for the red hosted baseline and pending post-push timings.

For this audit the owner authorized focused final V validation: reuse valid final-code agent receipts and unchanged baselines, then run uncovered/affected checks, live integration and both production images. This does not remove standing CI checks. Record reused results separately from fresh runs and keep runner durations distinct from measured command wall time. The documented Node/Bun policy split is 162/11 at the prior checkpoint; the audit's 159/14 grouping appears to move the same three manifest-selection tests between runners (inference). Do not double-count them or add tests to force a total. Build the supervisor with `npm run build:solana --prefix oracle/services/market-ops`; its ignored output is `out/solana-main.js`.

## CP12 frontend validation
Run from `frontend/` unless noted.
- `npm test` (inside R4) also runs the Solana frontend tests, against real account layouts from the generated encoders:
  - `solana-oracle-reads.test.mjs`: the resolution snapshot read at one slot, including a trust set that changes mid-read. Bond and liveness are worked out by hand; the claim string is exact.
  - `solana-oracle-actions.test.mjs`: the venue assertion id against eros-venue's own `assertion_id` (the vector is in `solana/clients/layouts.json`, written by `client_layouts.rs`). Also checks the bond and assertion accounts for `proposePermissionless` and `assertProposal`.
  - `solana-delegation.test.mjs` (task 8): the client's delegated request passes the CP10 service's own validator; reconcile-until-final; the routes' "not configured", login, ownership and pending/rejected answers.
- The SDK (`cd solana/clients && npm test`): `listing-text.test.ts` (the Rust Borsh vector plus malformed inputs) and `oracle-views.test.ts` (bond.json C.7, liveness boundaries, all 27 claim.json vectors).
  - `openbook.test.ts` (task 7): the generated OpenBook client (`scripts/generate-openbook.mjs`; the IDL must hash to the pin's `idl_sha256`, `--check` for staleness) through `openbook-ix.ts` against the official OpenBook SDK that pricefeed uses: identical data bytes and account lists for place (buy and sell), take, cancel, settle, open-orders index/account, consume-events and native market creation; PDAs; admin/oracle markets refused. `openbook-book.ts` book levels against pricefeed's SDK decoder on the archived devnet book, including an order expiring at its expiry second.
- Spot on a validator (task 7): `npm run test:validator` runs it with the other six validator files; alone: `EROS_CP12_VALIDATOR=1 npx tsx --test tests/solana-spot.test.mjs` (CP09 fixture + `tests/support/cp12-spot-runner.mts`). A fresh wallet mints pairs, market-buys and -sells, rests/cancels/settles a limit order, redeems, and has a resting ask filled, cranked and settled; every balance and book level is checked against hand arithmetic in the test header.
- Scanner (CP11, `packages/solana-tx`): `scanner_quiet_program_survives_pruning_without_missing_or_repeating_events` (the durable "scanned through" mark).
- Visual diff: the EVM `visual` Playwright project and Solana Journey A write `artifacts/port/CP12/visual/<chain>/layout.json` (+ 1440×900 market and ticket shots); `node scripts/compare-layout.mjs` fails on any x/width difference or any change inside the ticket and writes `report.json`.
- Both builds: `NEXT_PUBLIC_CHAIN=evm npm run build` and `NEXT_PUBLIC_CHAIN=solana npm run build`.
- CI: none; run locally (owner, 2026-12-06: the `playwright` job was removed from `solana-port.yml`).
- Playwright, Solana: `npm run test:e2e:solana` (`scripts/solana-e2e.sh`). It starts its own validator stack, builds the app with the local test signer (`EROS_E2E_SOLANA=1`, distDir `.next-solana-e2e`) and runs `e2e/solana/journeys.spec.mjs`:
  - Journey A, read-only.
  - Journey B: faucet, deposit, rest, cancel, fill and close. After each step, the UI is checked against an SDK chain read.
  - The script refuses a busy app port, and on exit kills its process groups and removes the build directory.
- Delegated trading, live Privy (task 8, opt-in, owner's Privy app): `e2e/solana/delegated-live.spec.mjs`, a manual live check that CI never runs: `playwright.solana.config.mjs` matches only `journeys.spec.mjs` unless `EROS_LIVE_PRIVY=1`, refuses `EROS_LIVE_PRIVY=1` under `CI`, and the spec refuses to load without it. It is unverified until the owner runs it. It needs the `PRIVY_SOLANA_*` values, `SOLANA_AUTOMATION_CONFIG` and the Privy test login in git-ignored `frontend/.env.local`, and the dev app (real Privy, not the test signer):
  1. `scripts/solana-dev-stack.sh`; set the automation config's `rpcUrl` to `tmp/solana-dev/stack.json`'s `rpcUrl`.
  2. `scripts/solana-dev-app.sh`.
  3. `EROS_LIVE_PRIVY=1 EROS_SOLANA_DEV_DIR=../tmp/solana-dev EROS_E2E_BASE_URL=http://localhost:3000 npx playwright test -c playwright.solana.config.mjs e2e/solana/delegated-live.spec.mjs`.
  Journey: log in, faucet, fund 100, grant the trade signer, one-click limit buy 1 claim at 0.490 (server-signed; the transaction's fee payer and only signer is the user's wallet; the order rests at tick 490, 1,000 lots), cancel, revoke (the server reports not granted; the ticket stops offering one-click). If the engine program or market address changes, regenerate and re-create the two Privy policies (STATUS 2026-12-04 task 8 setup).

## Browser check protocol (R12)

The agent uses the **`browser-skill`** skill (the `bsk` CLI driving a Chromium browser) to click through the app like a user. Load the skill first and follow its instructions. Playwright specs (`frontend/e2e`, `npm run test:e2e:browser`) are an additional automated layer, not a substitute for this hands-on pass.

**When.** Only when a change can affect what the browser shows (R12 row above). Re-clicking an unchanged app against unchanged data proves nothing.

**Setup.** Start the frontend (`npm run dev --prefix frontend`) against the target the checkpoint names:
- the EVM testnet deployment before CP12;
- the local Solana stack from CP12;
- devnet from CP14.

Save screenshots and a short log under `artifacts/port/<CP>/browser/` and list them in the turn log.

### Journey A: read-only (whenever R12 applies)

1. Open `/` and `/markets`. The market list renders with prices and no error banners.
2. Open a market (`/m/<engine or market id>`). The chart, order book depth, ticket, reserve panel and resolution panel all render, and the numbers are non-zero where the backend is running.
3. Open `/docs`, `/resolution` and `/portfolio` while logged out. Each page loads, and nothing in the browser console is an error (read it through the skill).

### Journey B: trading with a wallet (from CP12; on the EVM path before that, if a test wallet is available)

1. Log in or connect with the human-provided test wallet. Use the faucet for test USDC, and request SOL airdrop on Solana targets.
2. Deposit collateral. The balance updates in the money panel.
3. Place a limit buy at a passive tick. It shows in open orders. Cancel it, and it disappears.
4. Place an order that crosses a maker's quote. The fill shows in history, and position and margin update. Check that the leverage shown matches the ticket preview.
5. Reduce or close the position, then withdraw. The wallet balance returns, minus fees and P&L.

### Journey C: lifecycle (from CP13)

1. On a market that has halted and resolved, the resolution story shows each stage.
2. Claim the payout. The claim succeeds once, and the claim button then stays disabled.
3. On a native market (from CP08/CP12), split USDC into YES+NO, trade YES on the spot terminal, merge back, and redeem after resolution.

If no wallet or login is available to the agent, do Journey A only. Mark B and C `unverified (no wallet)` and say so in the report. Never mark them passed without having clicked through them.
