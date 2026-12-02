# CP10 validation receipt

CP10 implementation and all locally available exit checks are complete. CP10 remains **unverified** for production CRE/DON delivery, devnet provider history, real Privy enforcement and R12 browser access. Work is based on `port/solana` at `046f0c50cab7c270577c5317411e7226c94a5d33`. Hosted CP10 verification is pending publication of the CI follow-up described below. Preflight `git fetch && git status` returned 0 with a clean tree equal to `origin/port/solana`. The initial local closeout made no commit or push. No public deployment or public funding was performed. The reuse map, ownership and frozen interfaces are in [CP10-plan.md](CP10-plan.md).

## External checks and owner decisions

- **Pre-existing CP09 R12 gap:** Journey A reached all required routes, but Monad testnet (10143) history returned HTTP 503, the server lacked `MONAD_RPC_URL`, and reserve reads failed. A bounded public-provider retry did not load history. The owner explicitly permits CP10 to proceed despite that unrelated prerequisite gap. CP10 does not repair Monad.
- **Current R12 browser access: unverified.** `bsk browsers` returned 0 with no connected browsers. `bsk doctor` returned 0 but reported `FAIL extension connected` and zero browsers. Chrome was already running; opening it in the background returned 0, and the subsequent browser list remained empty. `bsk --scope eros-cp10 close` returned 1 because no session existed. The owner instructed “record browser access as unverified and keep going.” No current route, screenshot or live Monad pass is claimed. The shared browser and daemon were not stopped.
- **CRE production: unverified.** The production account, workflow-owner key and live DON delivery are unavailable. The local CLI/official simulation-forwarder result is separate evidence.
- **Provider: unverified.** A provider key with devnet access and adequate historical retention is missing. No public funding or deployment was attempted.
- **Privy enforcement: unverified.** A real Solana app, provisioned policies/role signers and delegated grants are missing. Local JSON/SQLite/transport-double checks do not establish remote acceptance or rejection, including native one-byte Compute Budget IDL enforcement.
- **SD-40 approved:** both trade and protection policies allow only `SetComputeUnitLimit` up to 1,400,000 CU and `SetComputeUnitPrice` up to the corresponding role's explicit priority-fee budget. No broad Compute Budget allowance or additional spending allowance was added. There is no remaining CP10 request for a program, fee, limit, economic or trust-model change.

## Workstreams and coverage

| Workstream | Files and resulting behavior | Evidence boundary |
|---|---|---|
| W1 foundations | `packages/solana-tx/{src,test}`; orchestrator additions to `packages/chain/src/solana.ts` and `solana-state.ts`. Role/genesis-bound SQLite journals, immutable signed wire, expiry/history reconciliation, finalized receipts, SOL runway and finalized event scanner. One shared RPC fault proxy. | Actual local-validator sender death, expiry/rebuild, non-idempotent deposits, paging/resume/redelivery; budget arithmetic from hand values. KMS remains the existing Kit signer interface, without a live KMS claim. |
| W2 publisher | `packages/pricefeed/src/solana-{publication,pipeline,service}.ts`, `src/native/dex-publisher.ts`, new publisher workflow/test. Existing Polymarket collection and CP07 ed25519 domain are reused; native and Polymarket kinds share one durable publication path. | SQLite and signing unit case uses a delivery double. W1 composes two actual finalized observations and contiguous sequence recovery. No live Polymarket collection claim. |
| W3 market ops | `oracle/services/{keeper,market-ops}/src/solana*`, native `dex-keeper.ts`, native CLI, `scripts/ops/solana-supervisor*`, `solana/tests/oracle-tests/tests/cp10_market_ops.rs`. Existing keeper/maker/sampler policies remain the decision source. | Real local-validator keeper convergence and epoch/index/fill maker stress with the W1 fault proxy; existing policy suites unchanged. |
| W4 resolution | Solana adapters/launchers under `oracle/services/{panel-runner,watchdog,committee-console,local-integration}`, shared snapshotter use, `oracle/workflows/{listen,resolution}` and new panel/CRE fixtures. Finalized matching panel events; durable CRE request queue; venue disputes, heartbeat reads and committee signatures. | Four actual SIGKILL stages, one accepted panel result, two real committee signatures, one CRE CLI/official forwarder delivery and duplicate no-op. Panel model/evidence are fixture inputs. CRE reads a public test API, not a production business feed or DON. Distinct mismatch/queue unit cases use RPC doubles. |
| W5 automation | `frontend/src/server/{solana-automation,policy,privy}.ts`, `frontend/scripts/privy-policies.ts`, `frontend/privy-policies/eros-solana-{trade,protect}.json`, `frontend/tests/solana-automation.test.mjs`, `services/automation/{worker,solana}.ts`. Separate app/roles, signing-only Privy, exact policy checks, reduce-only protection, signature reconciliation. | Three new checks use real SQLite/W1 construction and independently derived market accounts, with Privy/RPC doubles. Real Privy enforcement remains unverified. |
| O integration | Shared adapter, compiler-derived client layouts/error decoder/exports, manifests/locks, Dockerfile, append-only Render worker, separate Solana supervisor config, native-validator handoffs and port documentation. | No program/IDL/CU baseline changes. Pinned Linux image keeps EVM selectable and adds Agave 4.1.2. |

## Integration corrections

The final implementation includes these corrections; unsuccessful attempts remain in the command ledger below.

- Simulation now uses `buildSimulationTx` with null signature slots and `sigVerify:false`. CU estimation and shared read/market/dispute previews never expose executable unjournaled probes to RPC. Only final submission is signed and journaled. The existing recovery journey checks real validator signature rejection of a captured probe; no parallel recovery suite was added.
- The native adapter retains one Kit signer object per configured role and reuses it for fee payer and instruction metadata; recreating an equivalent signer object had violated Kit's identity check during quotes. Role/public-key checks remain unchanged. The native `keeper` command requires both its durable state directory and explicit fee budget. The validator and supervised CP10 launcher already provide them; no unjournaled keeper fallback remains.
- The shared validator driver waits for finalized setup before handing control to services. After a verified rooted-snapshot restart, it clears the already-consumed signature barrier only after matching genesis and the exact observed account-state hash. Subsequent writes establish a fresh barrier. No timeout, on-chain deadline or assertion was relaxed.
- The native INDEX fixture schedules its seven samples from the first real publisher observation, retaining the full 60-second window and 10-second cadence. Previously a two-second service handoff delay left only 59 seconds before the final risk read. No assertion or protocol bound changed.
- The maker stress fixture retains its current source price after an index move. Policy inputs, reserved lots, pending signed operations and supervisor lock release were reviewed against the existing EVM behavior. Typed Kit HTTP errors retain the existing supervisor's transport classification.
- Panel fixture setup reuses CP07's existing reduce-only precondition. The CRE launcher compiles the shipped entrypoint in a private Solana-only project. Canonical generated-client subpath exports avoid Node-only barrel initialization in WASM. The pinned simulator supports singular finalized account reads but not the batch method; three canonical reads retain every registry, request, owner, discriminator and hash check (SD-41). No HTTP-RPC fallback or fixture bypass was added.
- The duplicate positive panel unit case was removed because the real workflow already covers the four restart stages. The mismatch/failure table remains. Dryrun typechecking starts at its actual entrypoint; imported code is checked transitively, and the standalone FeedSpec CLI is checked in its own package. Strictness and existing test bodies are unchanged.
- Node 24.21.0 executes Solana SQLite services; pinned Bun 1.3.13 remains selectable for EVM. Node types are pinned to 24.19.1 to avoid an incompatible wildcard resolution. Resolution TypeScript now matches the shared 5.9.3 compiler; CRE/viem/zod pins are unchanged. Frozen installs retain the existing frontend `.npmrc`.
- Pricefeed custody checks retain their symlink refusal. A canonical macOS temp directory resolves custody-path failures; eight process-supervision tests deliberately require Linux. The full suite requires Linux with pinned Node 24.21.0 and Python 3. Both the production amd64 image and a native Linux/arm64 test environment are checked; emulated-process failures remain recorded below.
- Docker pins the official Agave release/checksum and actual amd64 base-image manifests. `cast` remains only for the selectable EVM path until CP15. The original image command, EVM supervisor/config and live Render worker remain unchanged; a second worker selects the Solana supervisor.

## Commands and results

The final command results and earlier unsuccessful attempts are recorded below. Unavailable live checks are explicitly unverified; local doubles do not close them. All commands run at repository root unless a cwd is shown. Node commands use the pinned `packages/pricefeed/node_modules/node/bin` first on `PATH`; Rust uses 1.96.0 with `CARGO_PROFILE_DEV_DEBUG=0`; Agave is 4.1.2 and Anchor 1.2.2. No `EROS_CU_WRITE` is set. The reference shell exports `/private/tmp/eros-audit-reference/bin` for every subprocess. Private-key values are never included in this receipt.

Runtime: Node `v24.21.0` was first on `PATH`; Bun `1.3.13`; `TMPDIR=/private/tmp`. Commands ran from the stated working directory. Supplemental logs and recorded exit files are under `artifacts/port/CP10/validation/`; the tables below preserve the reviewable results.

### Typechecks

| Working directory | Exact command | Exit |
|---|---|---:|
| `packages/solana-tx` | `node node_modules/typescript/bin/tsc --noEmit --target ES2022 --module NodeNext --moduleResolution NodeNext --strict --skipLibCheck --types node test/*.ts` | 0 |
| `packages/chain` | `npm run typecheck` | 0 |
| `packages/solana-tx` | `npm run typecheck` | 0 |
| `packages/pricefeed` | `npm run typecheck` | 0 |
| `oracle/packages/oracle-sdk` | `bun run typecheck` | 0 |
| `oracle/packages/feedspec` | `bun run typecheck` | 0 |
| `oracle/packages/oracle-cli` | `bun run typecheck` | 0 |
| `oracle/services/keeper` | `bun run typecheck` | 0 |
| `oracle/services/market-ops` | `bunx tsc --noEmit` | 0 |
| `oracle/services/panel-runner` | `bunx tsc --noEmit` | 0 |
| `oracle/services/watchdog` | `bunx tsc --noEmit` | 0 |
| `oracle/services/snapshotter` | `bunx tsc --noEmit` | 0 |
| `oracle/services/committee-console` | `bunx tsc --noEmit` | 0 |
| `oracle/services/local-integration` | `bun run typecheck` | 0 |
| `oracle/workflows/listen` | `bunx tsc --noEmit` | 0 |
| `oracle/workflows/resolution` | `bun run typecheck` | 0 |
| `oracle/workflows/dryrun` | `bun run typecheck` | 0 |

Log names use `final-<row-name>.log`, such as `final-solana-tx-test-source-typecheck.log` and `final-pricefeed-typecheck.log`.

### Service and package tests

| Working directory | Exact command | Exit | Result |
|---|---|---:|---|
| repository root | `npm test --prefix solana/clients` | 0 | 3 client/layout/error checks passed. |
| repository root | `npm run check:generated --prefix solana/clients` | 0 | Generated clients and IDL hashes current. |
| repository root | `npm run check:manifest-schema --prefix solana/clients` | 0 | Manifest schema current. |
| `oracle/packages/oracle-sdk` | `bun run test` | 0 | 73 passed, 0 failed, 11 files |
| `oracle/packages/feedspec` | `bun run test` | 0 | 163 passed, 0 failed, 8 files |
| `oracle/packages/oracle-cli` | `bun run test` | 0 | 39 passed, 0 failed, 4 files |
| `packages/risk-sdk` | `npm test` | 0 | Typechecks, accounting checks, read-model (6 passed), Solana typecheck and Solana test (1 passed) passed |
| `oracle/services/keeper` | `bun run test` | 0 | 102 passed, 0 failed, 10 files |
| `oracle/services/panel-runner` | `bun run test` | 0 | 125 passed, 0 failed, 8 files |
| `oracle/services/panel-runner` | `npm run test:solana` | 0 | 1 passed, 0 failed |
| `oracle/services/watchdog` | `bun run test` | 0 | 51 passed, 0 failed, 6 files |
| `oracle/services/snapshotter` | `bun run test` | 0 | 46 passed, 0 failed, 3 files |
| `oracle/services/committee-console` | `bun run test` | 0 | 33 passed, 0 failed, 4 files |
| `oracle/services/local-integration` | `bun run test` | 0 | 54 passed, 0 failed, 9 files |
| `oracle/workflows/listen` | `bun run test` | 0 | 7 passed, 0 failed, 2 files |
| `oracle/workflows/listen` | `npm run test:solana` | 0 | 1 passed, 0 failed |
| `oracle/workflows/resolution` | `bun run test && bun run typecheck` | 0 | 15 tests passed; typecheck passed |
| `oracle/workflows/dryrun` | `bun run test && bun run typecheck` | 0 | 10 tests passed; typecheck passed |
| repository root | `node --import ./frontend/node_modules/tsx/dist/loader.mjs --test scripts/e2e/*.test.mjs scripts/e2e/manifest-selection.test.ts scripts/ops/*.test.mjs` | 0 | 162 passed, 0 failed |
| repository root | `bun test scripts/e2e/keeper-gas-policy.test.ts scripts/e2e/sampler-request-policy.test.ts` | 0 | 11 passed, 0 failed |
| `frontend` | `npm test` | 0 | 160 passed, 0 failed |
| `frontend` | `npm run typecheck` | 0 | Passed |
| `frontend` | `npm run build` | 0 | Production build passed |

One accidental W1 invocation in the unit-test lane was interrupted with exit 130 to preserve serialized validator ownership; its owned children were stopped. It supplies no pass evidence. The authoritative final W1 command ran in the validator lane and passed, as recorded below. Market-ops and pricefeed full-suite results are recorded separately.

### Standing checks without Cargo

These standing checks ran after the shared unsigned-adapter change. The subsequent native signer-reuse correction affects only the native adapter; its focused workflow and final pricefeed suite are recorded separately. R1/R2 used Foundry 1.8.3; R3 and Python guards used `/private/tmp/eros-audit-reference/bin` first on `PATH` (R3 exported it for the full shell); R9 signature vectors used pinned Node 24.21.0 first on `PATH`. All exited 0.

| Row | Working directory | Exact command | Exit | Result |
|---|---|---|---:|---|
| R1 | `contracts` | `FOUNDRY_PROFILE=ci FOUNDRY_FUZZ_RUNS=256 FOUNDRY_INVARIANT_RUNS=16 FOUNDRY_INVARIANT_DEPTH=32 forge build --sizes && FOUNDRY_PROFILE=ci FOUNDRY_FUZZ_RUNS=256 FOUNDRY_INVARIANT_RUNS=16 FOUNDRY_INVARIANT_DEPTH=32 forge test` | 0 | Build succeeded (`No files changed, compilation skipped`); 161 suites, 931 passed, 0 failed, 17 skipped (948 total). `final-postfreeze-r1-build.log` captures the build phase and `final-postfreeze-r1.log` captures tests. |
| R2 | `oracle` | `forge build && forge test` | 0 | Build succeeded (`No files changed, compilation skipped`); 41 suites, 355 passed, 0 failed, 0 skipped. `final-postfreeze-r2-build.log` captures the build phase and `final-postfreeze-r2.log` captures tests. |
| R3 | repository root | `export PATH=/private/tmp/eros-audit-reference/bin:$PATH` for entire shell; `python3 -m unittest discover -s reference/tests/a -p 'test_a00[!2].py' && for d in b audit integration; do python3 -m unittest discover -s reference/tests/$d -p 'test_*.py' \|\| exit 1; done` | 0 | a: 27; b: 171; audit: 8; integration: 7; 213 total. `final-postfreeze-r3.log`. |
| R6 | repository root | `python3 solana/scripts/export_math_vectors.py --check` | 0 | `vectors current`; `final-postfreeze-r6-math-vectors.log`. |
| R6 | repository root | `python3 solana/scripts/sample_solidity_kernel.py --check` | 0 | `Solidity sample unchanged`; `final-postfreeze-r6-kernel.log`. |
| R6 | repository root | `python3 solana/scripts/sample_solidity_book.py --check` | 0 | `Solidity book sample unchanged`; `final-postfreeze-r6-book.log`. |
| R6 | repository root | `python3 solana/scripts/sample_solidity_engine.py --check` | 0 | `Solidity engine sample unchanged`; `final-postfreeze-r6-engine.log`. |
| R7 | repository root | `python3 solana/scripts/gen_engine_bindings.py --check` | 0 | `engine bindings up to date`; `final-postfreeze-r7-bindings.log`. |
| R7 | repository root | `python3 -m unittest solana/scripts/test_gen_engine_bindings.py` | 0 | 4 passed; `final-postfreeze-r7-bindings-tests.log`. |
| R9 | repository root | `node solana/scripts/oracle_sig_vectors.ts --check` | 0 | `oracle signature vectors current`; `final-postfreeze-r9-sig-vectors.log`. |
| R9 | repository root | `python3 solana/scripts/native_vectors.py --check` | 0 | Passed; `final-postfreeze-r9-native-vectors.log`. |
| R14 | repository root | `python3 solana/scripts/check_mapping.py` | 0 | 1,145 EVM items across 38 contracts current; `final-postfreeze-r14-mapping.log`. |
| R14 | repository root | `python3 -m unittest solana/scripts/test_check_mapping.py solana/scripts/test_check_deltas.py` | 0 | 9 passed; `final-postfreeze-r14-mapping-tests.log`. |
| R14 | repository root | `python3 solana/scripts/check_deltas.py` | 0 | 48 deltas, 115 named tests, 113 exist, 2 pending (SD-18/CP11 and SD-31/CP14), SD-04 awaiting owner approval; `final-postfreeze-r14-deltas.log`. |

### Shared builds and packaging

| CWD | Command | Exit | Result |
|---|---|---:|---|
| repository root | `npm run build --prefix packages/chain` | 0 | Final signed builder and unsigned simulation adapter compile. |
| repository root | `npm run build --prefix packages/solana-tx` | 0 | Final durable transport compiles against the shared adapter. |
| repository root | `npm run build --prefix packages/pricefeed` | 0 | Final publisher/native keeper transport and required-journal CLI compile. |
| repository root | `npm ci --prefix frontend --ignore-scripts --no-audit --no-fund` | 0 | Frozen dependency refresh includes final compiled shared packages before R4. |
| repository root | `docker build --platform linux/amd64 -t eros-cp10-services .` | 0 | Image before the native signer-reuse correction `sha256:6e4421bf870e153c676fbe267ca4ba4e96402c1c22bb6377d5dea4c279e37c6e`, Linux/amd64; `docker-services-frozen.log`. |
| repository root | `docker build --platform linux/amd64 -f artifacts/port/CP10/validation/Dockerfile.tests -t eros-cp10-service-tests:frozen .` | 0 | Test-only Python image `sha256:536e01ebf0175a3783b379e3c135f574669bd064157991e05be6843ddb1f0887`; no production dependency change. |
| repository root | `docker run --rm --platform linux/amd64 --entrypoint sh eros-cp10-service-tests:frozen -c 'node --version && solana --version && cast --version && python3 --version'` | 0 | Node 24.21.0; Solana CLI 4.1.2; cast 1.8.3; test-only Python 3.11.2. |
| repository root | Python SHA-256 comparison via `docker run --rm --platform linux/amd64 --entrypoint node eros-cp10-services --input-type=module -e <hash reader>` | 0 | Nine critical runtime/compiled-policy files match the frozen host tree; exact file list below; log `docker-frozen-source-check.log`. |

The earlier nine-file check was superseded by the final checks below, which include the native keeper signer correction and all existing pricefeed/operational source and tests. Both images match 218 working-tree files. The production image retains the existing EVM default command; the appended Render worker explicitly selects Solana. No container was publicly deployed.

| CWD | Exact command | Exit | Final result |
|---|---|---:|---|
| repository root | `docker build --platform linux/amd64 -t eros-cp10-services .` | 0 | Final runtime image `sha256:583676bb5deca44bd8f19128247d14482fcb6b4986cd12546e5844d7234ed17c`; `docker-services-signer-reuse.log`. |
| repository root | `docker build --platform linux/arm64 -f artifacts/port/CP10/validation/Dockerfile.tests-arm64 -t eros-cp10-pricefeed-tests:arm64 .` | 0 | Native Linux test image `sha256:6446699d9603471350e6673b7f91cbcb37c11f696e26ba347c6984bf90370c4c`; same frozen manifests/runtime versions, Python added for tests. Actual Node/Bun architecture is arm64. |
| repository root | `python3 artifacts/port/CP10/validation/check-image-sources.py eros-cp10-services linux/amd64` | 0 | 218 source, test, policy and compiled-runtime files match. |
| repository root | `python3 artifacts/port/CP10/validation/check-image-sources.py eros-cp10-pricefeed-tests:arm64 linux/arm64` | 0 | The same 218 files match. |
| repository root | `docker run --rm --platform linux/amd64 --entrypoint sh eros-cp10-services -c 'node --version && solana --version && cast --version'` | 0 | Node 24.21.0, Agave 4.1.2 and cast 1.8.3. |
| `frontend` | `npm run privy:policies -- --solana src/config/public-manifest.solana.json ../services/automation/solana.example.json` | 0 | Regenerated both local policy files after restoring the CP09-generated manifest to exact baseline bytes; no API write. |


### Final shared recovery and resolution workflows

| CWD | Command | Exit | Result and boundary |
|---|---|---:|---|
| repository root | `npm test --prefix packages/solana-tx` | 0 | 1/1 in 211.6 s; `w1-solana-tx-final2.log`. Actual validator SIGKILL/send recovery, exact wire until expiry, historical absence before rebuild, two non-idempotent deposits applied once, unsigned probe rejected with zero CU/null fee, scanner paging/resume/idempotent redelivery, preserved fee reservations and two contiguous publisher observations. Local keys/SQLite/ed25519 and actual chain execution; fault proxy alters transport only. No live Polymarket or KMS claim. |
| repository root | `bash oracle/services/panel-runner/test/solana-validator.sh` | 0 | Final4 after unsigned-adapter change; exporter 1/1, four restart stages, one accepted panel result, two committee signatures, one CRE invocation/report and duplicate no-op. Actual Agave, official CRE CLI and simulation forwarder. Panel model/evidence are fixture inputs; CRE uses a public test API. Production DON delivery remains unverified. |

### Rust, SBF, parity and capacity

All commands in this table use the pinned toolchain above. Four ignored Rust entrypoints are explicit real-validator fixtures, exercised separately below; they are not claimed as unit passes.

| Row | CWD | Exact command | Exit | Result |
|---|---|---|---:|---|
| R5 | `solana` | `cargo test --workspace` | 0 | 209 passed, 4 ignored across 98 test binaries; doctests clean. |
| R5 | `solana` | `cargo fmt --all --check` | 0 | Formatting clean. |
| R5 | `solana` | `cargo clippy --workspace --all-targets -- -D warnings` | 0 | Clean with warnings denied. |
| R5 | `solana` | `cargo-build-sbf --tools-version v1.57 --manifest-path tests/math-bench/Cargo.toml` | 0 | Fresh release math-bench SBF built. |
| R6 | `solana` | `cargo test -p eros-math` | 0 | 28 passed: 1 unit, 4 rounding, 5 bounds, 5 fast-path, 11 reference and 2 Solidity parity. |
| R6c | `solana` | `sh clients/preview-math/build.sh && npm test --prefix clients/preview-math` | 0 | WASM build and 6 preview tests passed. |
| R7 | `solana` | `anchor build -p eros_engine && diff <(python3 -m json.tool target/idl/eros_engine.json) <(python3 -m json.tool idl/eros_engine.json)` | 0 | Fresh engine build and normalized canonical IDL match. |
| R7 | `solana` | `cargo test -p eros-engine-tests` | 0 | 33 passed. |
| R7 | `solana` | `bash scripts/cu-check.sh` | 0 | After fresh program artifacts, with `EROS_MEMO_SBF` and `EROS_CU_WRITE` unset. Frozen snapshots pass; oracle 51 instructions/max transaction 114,640 CU; native 19/max 128,630 CU; at least 10% headroom. |
| R7 | `solana` | `cargo-build-sbf --tools-version v1.57 --manifest-path programs/eros-engine/Cargo.toml --sbf-out-dir target/deploy-memo -- --config 'profile.release.package.eros-risk.debug-assertions=true'` | 0 | Memo-assertion SBF built. |
| R7 | `solana` | `EROS_MEMO_SBF="$PWD/target/deploy-memo/eros_engine.so" cargo test -p eros-engine-tests` | 0 | 33 passed against the assertion build. |
| R8 | `solana` | `bash scripts/parity.sh` | 0 | 12/12 scenarios matched or diverged exactly as documented; 2 known divergences. |
| R9 | `solana` | `cargo test -p eros-oracle-tests` | 0 | 28 passed, 4 explicit real-validator fixtures ignored in this unit command. |
| R9 | `solana` | `cargo test -p eros-oracle-tests --features testnet --test faucet_journey` | 0 | 1 local testnet-faucet workflow passed. |
| R9 | `solana` | `bash scripts/cre/build-forwarder.sh` | 0 | Official simulation forwarder built with pinned PATH. |
| R9b | `solana` | `bash scripts/fetch_dex.sh` | 0 | Official pinned OpenBook source/build SHA-256 verified. |
| R9b | `solana` | `cargo test -p eros-native-tests` | 0 | 4 integration tests passed. |
| R9b | repository root | `npm run build --prefix packages/pricefeed && node --test packages/pricefeed/dist/test/native-dex.test.js` | 0 | Build and 3 native DEX tests passed. |

### Final Linux and adapter checks

| CWD | Exact command | Exit | Result |
|---|---|---:|---|
| repository root | `docker run --rm --platform linux/arm64 --workdir /app/packages/pricefeed --entrypoint node eros-cp10-pricefeed-tests:arm64 --test --test-isolation=none --test-reporter=tap --test-name-pattern='^(nonce recovery bounds a large history audit and drains failures without changing journals\|SIGKILL at UNKNOWN preserves identities and resumes two ordered deliveries)$' dist/test/monad-publication.test.js dist/test/recovery.test.js` | 0 | The two previously failing unchanged cases passed in 2.690 s. |
| repository root | `docker run --rm --platform linux/arm64 --entrypoint npm eros-cp10-pricefeed-tests:arm64 test --prefix packages/pricefeed` | 0 | Final full pricefeed suite: 541 passed, 0 failed, 0 skipped/cancelled; 93.184 s. Actual Linux processes/locks/SQLite; source and chain doubles remain separately identified. No source, timeout or assertion changed for the native-architecture retry. |
| `solana/tests/cp09` | `node --import tsx --test --test-name-pattern=solana_adapter workflows.test.ts` | 0 | Real Solana adapter journey 1/1, 167.47 s; trade, account reads, signatures, events, ALT and manifest verification. Generated manifest restored to baseline afterward. |
| `solana/tests/cp09` | `npm run test:evm` with the temporary diagnostic Anvil wrapper first on `PATH` | 0 | Real Anvil adapter journey 1/1, 9.421 s. Wrapper forwarded identical arguments and captured only public receipts/blocks at cleanup. No EVM source, fixture, gas or time change. Original failed attempt remains below. |
| repository root | `colima stop` | 0 | Docker VM returned to its original stopped state after image verification and Linux tests. Shared Chrome was left alone. |

### Generated interfaces and build diagnostics

| CWD | Exact command | Exit | Result |
|---|---|---:|---|
| `solana` | `anchor build` | 0 | Fresh full/default SBF build; R9/R9b Anchor logs. |
| `solana` | `cargo-build-sbf --tools-version v1.57 --manifest-path programs/eros-oracle/Cargo.toml --sbf-out-dir target/deploy-testnet --features testnet` | 0 | Successful exit established by the original shell proceeding through `&&` to the forwarder command; the combined sequence's later 127 remains recorded below. |
| repository root | `for name in eros_engine eros_oracle eros_oracle_testnet eros_venue eros_native; do diff <(python3 -m json.tool "solana/target/idl/$name.json") <(python3 -m json.tool "solana/idl/$name.json") \|\| exit 1; done` | 0 | All five normalized generated IDLs match canonical files. |
| repository root | `python3 artifacts/port/CP10/validation/check-sbf-logs.py` | 0 | Six nonempty build logs: math-bench, memo engine, oracle testnet, official forwarder and both full Anchor builds contain no frame-overflow diagnostics. |

### Final native and market-operator workflows

| CWD | Exact command | Exit | Result |
|---|---|---:|---|
| `solana` | `caffeinate -is bash scripts/native-validator.sh` | 0 | Final3: `native_lifecycle_yes_and_invalid` passed in 872.96 s. Actual Agave/OpenBook and shipped native services; four YES/INVALID × combined/spot-only lifecycle cases. The separate host-side negative account-constraint probes cover all 15 native instructions and are not claimed as real RPC receipts. No program, policy, cadence, window or assertion change. |
| `solana` | `cargo test -p eros-native-tests` | 0 | Affected package rerun after the timing-fixture correction: 4 passed. |
| `solana` | `cargo fmt --all -- --check` | 0 | Final fixture formatting clean. |
| `oracle/services/market-ops` | `caffeinate -is bun run test` | 0 | Final frozen run: 55 passed, 0 failed, 273 assertions across 4 files; 751.76 s. Real keeper reaches INVALID/claims through injected RPC failures; maker epoch/index/fill stress leaves zero stale orders. Maker phase: 22 finalized transactions and 386 injected faults. Logs: `market-ops-frozen-final3.log[.exit]`. |

### Earlier unsuccessful or interrupted checks

These results were not counted as passes. Fixes retained the original policy tests and assertions; subsequent successful commands are reported above or in the remaining final ledger.

| Command / cwd | Earlier exit | Cause and disposition |
|---|---:|---|
| `npm run build --prefix packages/chain` | 2 | The original inline `satisfies` check rejected additive adapter methods; checking the returned adapter restores the existing interface and build. Final unsigned adapter build: 0. |
| `npm test --prefix packages/solana-tx` (initial fixture) | 1 | Fixture handed off confirmed SPL setup before the test's finalized read. Added a finalized handoff barrier; the recovery/publisher workflow then passed 1/1 (256.410 s). The separate accidental validation-lane invocation above exited 130 and establishes no result. |
| `npm test --prefix packages/solana-tx` (final unsigned-probe check) | 1 | The validator rejected the unsigned probe under the preflight envelope, while the new assertion expected a direct RPC error. The correction requires the exact preflight code plus nested signature failure, zero CU and null fee, matching [Agave 4.1.2](https://github.com/anza-xyz/agave/blob/v4.1.2/rpc/src/rpc.rs#L6552-L6587) and [Kit 8.6](https://github.com/anza-xyz/kit/blob/v8.6.0/packages/errors/src/json-rpc-error.ts#L108-L114). All null-signature, recovery and 200,000-atom assertions remain. Test-source typecheck: 0; full real retry: 0, 1/1 in 211.6 s (`w1-solana-tx-final2.log`). |
| `bun run test` in `oracle/services/market-ops` | 1, 1 | First full retry exposed the fixture's old source price after the index move; the next exposed a consumed pre-warp signature barrier. Corrected fixture state handling without changing policy, deadlines or assertions. Full retry: 0, 55/55 (812.142 s for the real workflow). |
| `bash oracle/services/panel-runner/test/solana-validator.sh` | 101, then 1 on successive focused retries | Existing early-panel setup precondition, local CRE project/path selection, Node-only WASM initialization, then unsupported batch reads. Each failure was returned to W4. The fully real final3 run has an explicit exit 0 and success receipt. The preceding final2 run emitted success but its shell exit was unrecorded; it is not used as exit-code evidence. |
| `bunx cre-compile solana/main.ts <temporary wasm output>` in `oracle/workflows/resolution` | 1, then 0 | Exported the actual workflow entrypoint for Javy; no alternate implementation. The existing FeedSpec `Object.keys()` nondeterminism warning remains a warning. |
| `bash solana/scripts/native-validator.sh` | 101 | The durable native quote adapter recreated its Kit signer, so fee payer and instruction signer were distinct objects for the same public key. Reusing the existing per-role signer fixes the owned I/O bridge; role checks, policy and assertions stay intact. Pricefeed typecheck and rebuild returned 0. The next real retry passed signer handling but exited 101 at the later index-availability assertion after 682.96 s: its schedule began before the first real sample, leaving a 59-second window. Anchoring the unchanged schedule to that sample corrects the fixture; the final real retry passed 1/1 in 872.96 s and is recorded above. |
| Anchor/testnet SBF/forwarder chained build in `solana` | 127 | Anchor and testnet SBF completed, but a shell-scoped PATH left `cargo-build-sbf` unavailable inside the forwarder script. The isolated pinned-PATH forwarder retry returned 0; the failed combined command is not reported as a pass. |
| `cargo test --workspace` in `solana` | 101, then 0 | Restored two imports omitted while extracting shared CP07 fixture helpers. Existing test bodies unchanged; retry 209 passed, four intentional ignored fixture entrypoints. |
| `cargo +1.96.0 test -p eros-math` and pinned-shim retry in `solana` | 101, 101 | Ambient Homebrew Cargo rejected rustup syntax, then ambient rustc 1.94.1 overrode the selected toolchain. Explicit pinned Cargo/rustc/rustdoc resolves the invocation; all 28 tests pass. |
| `npm test --prefix packages/pricefeed` on macOS | 1 | 458 passed, 83 failed from the existing custody refusal of the `/var` symlink in the temp path. Canonical-temp failed-case retry: 1, 75 passed/eight Linux-only cases failed. Linux targeted retry: 0, 8/8; initial complete Linux run: 0, 541/541, no skips. |
| Frozen-image full pricefeed Docker command | 1 | 541 tests: 539 passed, two failed, zero skipped. One CLI child returned null status; the orphaned-worker fixture reported `SIGSEGV`. The exact two unchanged cases passed in a focused Docker retry (0, 2/2, 32.516 s). No timeout, source or dependency changed. A full repeat also exited 1 (539/541), this time on the unchanged 600-ms nonce-recovery window and a recovery child with null exit status. The process-level cause is unproven; the final native Linux/arm64 comparison passed all 541 cases with the original assertions and deadlines. Full output: `linux-pricefeed-frozen-docker.log`; exit sidecar: `linux-pricefeed-frozen.log.exit`. |
| `npm run test:evm` in `solana/tests/cp09` | 1, then 0 | Initial cancel transaction reverted. The unchanged diagnostic retry passed with the identical transaction hash and placement/cancellation in the same timestamp. Anvil current-block gas estimation versus next-second accounting work is a supported inference; the original failed receipt/trace is unavailable, so out-of-gas is not claimed as proven. Diagnostic artifacts retain the successful public receipt (381,415 gas limit/used). A preceding setup-only attempt exited 127 from a wrong environment-script path; no test ran in that attempt. |
| `bun run test` in `oracle/packages/oracle-cli` | 1, then 0 | One existing 5-second test deadline expired under concurrent load (38 passed). Serial retry passed all 39; no deadline changed. |
| R3 reference command with `PATH=...` scoped only to its first process | 1, then 0 | Nested audit process could not import numpy. Exporting the pinned environment for the complete shell produced 213 passes. |
| Node/tsx operational-policy command including all `scripts/e2e/*.test.ts` | 1 | 162 passed and two loader failures because two unchanged files require `bun:test`. Correct split: Node 162/162 and Bun 11/11, both exit 0. |
| `bun run typecheck` in `oracle/workflows/dryrun` | 2, then 0 | Wildcard included an unrelated standalone Bun CLI in CRE's restricted globals. Actual entrypoint and imports remain strictly checked; FeedSpec independently passed typecheck and 163 tests. |
| R14 mapping/delta guard command | 1, then 0 | Generated mapping was stale after its overview update. Updated the canonical overview and ran the existing generator; final mapping/delta guards pass. |
| Full `docker build --platform linux/amd64 -t eros-cp10-services .` | 1, then 0 | Frozen frontend install lacked its existing `.npmrc`; copying that unchanged file fixes dependency resolution. Earlier CLI smoke attempts returned 125/255 for architecture mismatch; pinned amd64 base digests resolve it. CLI 4.1.2 and cast 1.8.3 checks pass in the built image. |
| `docker build --platform linux/arm64 -f artifacts/port/CP10/validation/Dockerfile.tests-arm64 -t eros-cp10-pricefeed-tests:arm64 .` (test environment) | 100, then 2 | First attempt failed package signature validation while the Docker VM disk was 100% full; only task-owned image caches were reclaimed and signature checks were retained. The next reached TypeScript but lacked the Oracle workspace dependencies. The test-only recipe now uses the same frozen Oracle install as production; no package lock or source changed. |
| `docker info`, `colima status`, `colima start` | 1, 1, 0 | Colima was initially stopped. It was started for task-owned image builds/tests and will be returned to that original state after validation. |

Raw command logs and exit sidecars remain under `artifacts/port/CP10/validation/`. The earlier workstream handoffs and setup history are retained in `orchestrator-integration-history.md`; no missing exit is inferred as zero.

## Preservation and spec deltas

The final preservation script `python3 artifacts/port/CP10/validation/check-preservation.py` returned 0: **239** frozen files are byte-identical to HEAD, including every program/crate source, canonical IDL, CU snapshot, `cu-check.sh`, existing tracked policy test and live EVM supervisor entrypoint. The live Render definition remains an exact prefix of the append-only file. HEAD remains `046f0c50cab7c270577c5317411e7226c94a5d33`; the index is empty, `git diff --check` passes, and all 72 new files pass whitespace/private-key-marker checks.

New deltas: **SD-38** durable signature/expiry recovery and native fee accounting; **SD-39** finalized signature paging/idempotent consumers; **SD-40** exact Privy signing policies and the owner-approved Compute Budget exception; **SD-41** resolution transport and finalized read consistency. Existing **SD-32** now records native publisher evidence retention. R14 retains two explicitly future tests (SD-18/CP11 and SD-31/CP14) and the existing SD-04 production-upgrade decision; those are not new CP10 approval requests.

All task-owned validator/test processes have exited, the temporary Anvil diagnostic wrapper was removed, and Colima was restored to its initial stopped state. No commit or push. External credentials and browser access remain prerequisites for the outstanding live checks; local doubles do not close them.


## GitHub Actions follow-up

The latest hosted run at the CP09 baseline, [46696688674](https://github.com/xipharis/erosmarkets/actions/runs/46696688674), finished with four successful jobs (EVM, Python reference, frontend and Rust host) and one failed Solana SBF job. Its [check annotations](https://github.com/xipharis/erosmarkets/actions/runs/46696688674/job/142818529952) report `System.IO.IOException: No space left on device` in the runner diagnostics while the CP09 package-build step was running. Earlier SBF, CU, parity, memo and client-generation steps passed. This is evidence of the baseline runner failure, not a hosted CP10 pass.

The CI follow-up disables incremental Rust outputs and uses a new registry-only cache namespace, then moves service installs and validator workflows onto fresh runners. The SBF job transfers only public program binaries, the official forwarder public address and pinned OpenBook executable; consumers require the same checked-out commit and matching SHA-256 sums. No keypairs, ledgers, dependency trees or host build targets are uploaded. Shared dependency preparation builds clients → chain → solana-tx before installing consumers, including the Oracle workspace and separate CRE workflows. The frontend/service job retains Foundry and submodules for the existing SDK/keeper tests.

R10 now runs every listed default service command, the full Linux pricefeed suite and the unchanged operational policies. Four independent validator jobs run CP09 adapters, transport/publisher recovery, keeper/maker workflows and native services. Panel/CRE simulation has its own job using checksum-pinned CRE CLI 1.36.0. The repository has no Actions secrets or variables: without `CRE_API_KEY`, that job is explicitly skipped and reported **unverified** in the job summary. Local authenticated CRE simulation passed earlier; production DON delivery remains separately unverified. No local credential is copied into CI.

`evm-deep.yml` remains unchanged. GitHub currently registers only `solana-port`; the deep workflow is absent from the default branch and has no hosted runs. Its existing owner-authorized tag/manual policy is unchanged. No tag or main-branch change was made.

| Command | Exit | Evidence |
|---|---:|---|
| `git fetch origin` | 0 | Remote `port/solana` still points to the CP09 baseline. |
| `gh run view 46696688674 --repo xipharis/erosmarkets --json jobs` | 0 | Four jobs passed; SBF failed. |
| `gh api repos/xipharis/erosmarkets/check-runs/142818529952/annotations` | 0 | Explicit runner disk-exhaustion exception. |
| `gh api repos/xipharis/erosmarkets/actions/jobs/142818529952/logs` | 1 | HTTP 404; raw job log unavailable. Annotation evidence above remains available. |
| `gh workflow list --all --repo xipharis/erosmarkets` | 0 | Only `solana-port` is registered. |
| `gh run list --repo xipharis/erosmarkets --workflow evm-deep.yml` | 1 | Workflow not found on the default branch; not a test failure. |
| `gh secret list --repo xipharis/erosmarkets --json name --jq '.[].name'` | 0 | No repository Actions secret names returned; no values requested. |
| `gh variable list --repo xipharis/erosmarkets --json name --jq '.[].name'` | 0 | No repository Actions variable names returned. |

Local CI validation after the final workflow edits:

| Command / check | Exit | Result |
|---|---:|---|
| `artifacts/port/CP10/github/tools/actionlint -shellcheck= .github/workflows/evm-deep.yml .github/workflows/solana-port.yml` | 0 | Both workflows pass actionlint 1.7.12; official release archive SHA-256 verified. |
| Ruby Psych YAML parsing and `bash -n` for every workflow/composite `run:` snippet | 0 | Syntax checked without executing installers or tests. |
| `git diff --check` | 0 | No whitespace errors. |
| `python3 artifacts/port/CP10/validation/check-preservation.py` | 0 | 239 baseline files byte-identical; live Render definition unchanged; 73 new files pass whitespace/key-marker checks. |

The initial attempt to pass the composite action as a workflow to actionlint returned 1 (wrong document type); it was subsequently parsed as a composite and its shell checked separately. The PyYAML availability probe returned 1, so Ruby Psych was used. Neither was a runtime test failure. Raw static receipts are in `artifacts/port/CP10/github/ci-validation.md`. No runtime source changed after the full local exit suite.

Hosted results for the CP10 changes remain unverified until the owner-authorized commit is published and its jobs finish. The earlier explicit no-push instruction remains in force; a local commit alone does not start GitHub Actions.
