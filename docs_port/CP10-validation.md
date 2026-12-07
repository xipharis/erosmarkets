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

## CP10 audit fix: agent G, phase 1 (2026-12-02)

Base: `f4d47f5` on `port/solana`. `git fetch && git status` from `/Users/phantomxsd/erosmarkets` returned **0**. Existing edits, including the hosted-run entry in `STATUS.md`, were preserved. This pass stops after phase 1; the phase-2 status, CI, mapping, delta and earlier-audit closeout remains pending. No commit or push.

- **Done:** regenerated `packages/pricefeed/package-lock.json` with npm 10.9.4 `install`. The only lock change is the missing optional peer `node_modules/jayson/node_modules/utf-8-validate` at **5.0.10** (15 lines); the pricefeed manifest and every existing lock entry are unchanged.
- **Done:** removed the unused `test:solana` script from `oracle/services/market-ops/package.json`. No dependency changed, so its workspace lock needs no update.
- **Done:** `TESTING.md` states the build order in one line: clients, chain, solana-tx, then install frontend and oracle. No script was added for this build order.
- **Skipped, CP09 E4 extraction:** within the three assigned files, `hex` and `equalBytes` each have only one definition, in the manifest. SDK `sha256` concatenates multiple parts and returns bytes; manifest `sha256` returns hex for one input. Sharing it would retain the conversion wrapper and add an import, with no net code removal. The two-line PDA wrappers likewise need a shared export plus an import and re-export in `solana-journey.ts`, whose `pda` is consumed by `runner.ts`; extraction alone removes no code. All three helper files are unchanged. E4 closeout remains for phase 2.
- **Manifest requests at the initial stop:** agent F reported none needed for the CI split. Wave-2 requests received afterward are recorded below. `render.yaml` was not edited by G.

All relative working directories below are under `/Users/phantomxsd/erosmarkets`. The local default npm was **11.12.1**; the explicit npm versions ran through `npm exec` without changing project dependencies. No new test was added; the existing install check was shown failing before the lock fix and passing afterward.

| Working directory | Exact command | Exit | Result |
|---|---|---:|---|
| `packages/pricefeed` | `PATH="$PWD/node_modules/node/bin:$PATH" npm ci` | 0 | Before repair, npm 11.12.1 accepted the bad peer; 245 packages installed. This did not reproduce the audit failure. |
| `packages/pricefeed` | `npm ls utf-8-validate` | 1 | Before repair: `ELSPROBLEMS`, ws 7.5.14 incorrectly resolved to utf-8-validate 6.1.0 instead of its declared `^5.0.2` peer. |
| `packages/pricefeed` | `PATH="$PWD/node_modules/node/bin:$PATH" npm install` | 0 | No lock change. |
| `packages/pricefeed` | `PATH="$PWD/node_modules/node/bin:$PATH" npm install --package-lock-only` | 0 | No lock change. |
| `packages/pricefeed` | `PATH="$PWD/node_modules/node/bin:$PATH" npm install --package-lock-only --force` | 0 | Diagnostic attempt only; no lock change. Final installation used no force or peer-check bypass. |
| `packages/pricefeed` | `PATH="$PWD/node_modules/node/bin:$PATH" npm exec --yes --package=npm@11.19.0 -- npm ci` | 0 | Before repair, also accepted the bad peer; 245 packages installed. |
| `packages/pricefeed` | `PATH="$PWD/node_modules/node/bin:$PATH" npm exec --yes --package=npm@11.19.0 -- npm update utf-8-validate --package-lock-only` | 0 | No lock change. |
| `packages/pricefeed` | `PATH="$PWD/node_modules/node/bin:$PATH" npm exec --yes --package=npm@10.9.4 -- npm ci --dry-run` | 1 | Before repair: `Missing: utf-8-validate@5.0.10 from lock file`. |
| `packages/pricefeed` | `PATH="$PWD/node_modules/node/bin:$PATH" npm exec --yes --package=npm@10.9.4 -- npm ci` | **1 → 0** | Exact before/after check. Before: the same missing-lock-entry error. After: 246 packages installed, 251 audited. |
| `packages/pricefeed` | `PATH="$PWD/node_modules/node/bin:$PATH" npm exec --yes --package=npm@10.9.4 -- npm install` | 0 | Regenerated the lock; added the one missing peer package. |
| `packages/pricefeed` | `PATH="$PWD/node_modules/node/bin:$PATH" npm exec --yes --package=npm@10.9.4 -- npm ls utf-8-validate` | 0 | After repair: ws 7.5.14 resolves to 5.0.10; the existing 6.1.0 consumers remain unchanged. |
| Repository root | `export PATH="$PWD/packages/pricefeed/node_modules/node/bin:$PATH"; npm run build --prefix packages/pricefeed && node --test packages/pricefeed/dist/test/native-dex.test.js` | 0 | Build passed; **3 passed / 0 failed / 0 skipped**. |
| Repository root | `git diff --check -- docs_port/CP10-validation.md docs_port/TESTING.md oracle/services/market-ops/package.json packages/pricefeed/package-lock.json` | 0 | No whitespace errors in G's four changed files. |

**Coverage:** real npm installs and a real TypeScript build; existing native-DEX tests replay archived account fixtures, use mocked RPC methods and check local signing/decoding. No live validator, hosted CI, browser or production service was exercised. R12 remains **unverified**. The full standing suite was not rerun for this docs/manifest-only pass. Sonnet is unavailable through this session's agent tools, so checks ran directly. No economic rule, CU limit, bound, trust model or runtime source changed.

**Request for F / lead:** verify the restored default EVM Docker build's local file-dependency inputs. F reported that those stages omit the inputs before dependency installation; G's successful `npm ci` had the complete repository present and does not verify that Docker path. No manifest change was requested to address it.

### Phase-1 manifest follow-up from B, C, E and V

- **B:** added `build:solana` to the market-ops manifest: `bun build src/solana-main.ts --target=node --outfile=out/solana-main.js`. It bundles the keeper and workspace TypeScript for B's supervisor entry. Both the initial `dist/` output and the final ignored `out/` output passed build and syntax checks below. B updated the supervisor reference, removed the generated old dist file and confirmed the exported runner imports under Node 24.21.0; full service execution remains in B/V's validation. Existing EVM launch commands are unchanged; no tsx dependency was added. F reports wiring this build only into the Solana Docker target and the frontend/market-ops preparation profiles.
- **C / V:** added `typecheck: tsc --noEmit` to panel-runner, watchdog, committee-console and workflows/listen manifests. C confirmed compatibility with all four existing tsconfigs and owns source type errors; C/V will run final typechecks after C's edits finish. The missing-script errors below are not claimed as passing source checks.
- **B / E:** refreshed stale installed local dependencies after A's build. Both Oracle and frontend installed copies of `@eros/solana-tx` byte-match all **16** current built files. The Oracle and frontend lockfiles and frontend manifest are unchanged. No dependency declaration was added for automation.

| Working directory | Exact command | Exit | Result |
|---|---|---:|---|
| Repository root | `npm run build:solana --prefix oracle/services/market-ops` | **1 → 1 → 0** | Before manifest edit: missing script. After edit: stale Bun-installed solana-tx lacked `dist/helpers.js`. After frozen reinstall: **677 modules**, **1.50 MB** bundle emitted. |
| `oracle` | `bun install --force --frozen-lockfile` | 0 | **242 packages installed**; restored A's complete built files without a lock change. |
| Repository root | `packages/pricefeed/node_modules/node/bin/node --check oracle/services/market-ops/dist/solana-main.js` | 0 | Bundled JavaScript parses under pinned Node 24.21.0; no service execution claimed. |
| Repository root, B's final-path check | `npm run build:solana --prefix oracle/services/market-ops` | 0 | B reports **677 modules / 1.50 MB**, emitted to `out/solana-main.js`. |
| Repository root, B's final-path check | `node --check oracle/services/market-ops/out/solana-main.js` (pinned Node 24.21.0) | 0 | B reports syntax success on the ignored output; later B edits still require the final validation build. |
| Repository root | `PATH="$PWD/packages/pricefeed/node_modules/node/bin:$PATH" npm ci --prefix frontend` | 0 | **986 packages installed / 987 audited**; refreshed A's built files with existing `.npmrc`, manifest and lock intact. |
| Each of `oracle/services/panel-runner`, `oracle/services/watchdog`, `oracle/services/committee-console`, `oracle/workflows/listen` | `bun run typecheck` | **1 each, before fix** | Each refused the missing script. Scripts now exist; final source checks are delegated to C/V and remain pending. |

G's tracked changes now comprise eight allowed files: this receipt, `TESTING.md`, the pricefeed lock, and the five service/workflow manifests above. No test source was added or changed. This follow-up checks package installation, bundling and syntax; real service workflows and the final suite remain with B/C/E/V. Phase 2 remains deferred.

**Artifact handling resolved with the orchestrator:** the initial `dist/solana-main.js` was untracked and not ignored (`git check-ignore` returned **1**). G changed the manifest output to `out/solana-main.js`; `git check-ignore -v --no-index oracle/services/market-ops/out/solana-main.js` returned **0**, matching the existing `oracle/.gitignore` rule. B reports completing the runtime-path update and removing only the generated old dist file. No new ignore rule or out-of-scope source edit by G.

## CP10 audit consolidation (2026-12-02)

The audit fixes are based on **`f4d47f5`**, on `port/solana`, and remain **uncommitted and unpushed**. CP10's implementation commit is **`6ba7f19`**. Local implementation and focused validation pass; CP10 remains **unverified** for a full hosted green run and the external checks listed below. The earlier phase-1 sections are historical receipts; this section records the final disposition after the owner-authorized orchestrator started phase 2.

The owner chose focused V validation: reuse A–F's valid final-source receipts and unchanged baseline checks, then run uncovered or affected checks, real integration, image builds and EVM preservation review. There was no blanket rerun. Exact fresh V commands, working directories, exit codes and measured wall times are preserved in [CP10-audit-commands.md](CP10-audit-commands.md). Counts below overlap where a focused subset is part of a full suite; they must not be added into a unique grand total. Test-runner durations are explicitly distinguished from V's measured command wall times.

### Audit dispositions

| Item | Disposition | Final behavior and evidence |
|---|---|---|
| A1 — failed operations | Done | `list({outcome: 'failed'})` exposes finalized execution failure without a successful receipt. Consumers durably deduplicate the failure before clearing their pending work. A's 10/10 and B/C/D/E consumer journeys cover recovery. |
| A2 — journal scans/totals | Done | Indexed `pending()` and outcome queries; control totals update atomically with operations. Full integrity audit runs on open and external connection writes. Daily caps reload on open; only genesis, role and payer stay immutable. A's local and real restart checks pass. |
| A3 — request hash ordering | Done | Code-unit ordering replaces locale-dependent ALT ordering; the independent expected hash is unchanged. True comparator red preceded the fix; final A suite 10/10. |
| A4 — scanner memory/errors | Done | Discovery spools to temporary SQLite with one RPC page plus SQLite cache in memory; anchor discovery completes before effects, and the cursor commits after durable processing. Missing cursor/transaction rows already passed before the change; no artificial red is claimed. No new discovery/work cap. |
| A5 — measured validator results | Done | Removed hardcoded result literals and redundant outer assertions. Actual workflow reports 3 attempts, 2 deposits, 2 publisher accepts and 1 duplicate delivery; real inner Cargo journey 1/1. |
| A6 — shared helpers | Done with explicit skips | Shared budget/private-path/lock/Kit PDA/hex/finalized-clock helpers exported and used. `u32` skipped because checked and wrapping semantics differ; `keyBytes` has no duplicate in the named registry. Native web3 PDA/confirmed-clock and publisher embedded lock remain for semantic/migration reasons. A 10/10 plus consumer checks pass. |
| B0 — maker validator failure | Done locally; hosted cause remains an inference | Deterministic expired-epoch red showed fresh INDEX/source data but accounting state 1/pending work 2. The fixture now drives the shipped keeper on not-ready and checks rollover in the original first `T−45000` warp. No deadline/attempt bound changed. Final market-ops 57/57; hosted hour crossing is corroborated, not proven. |
| B1 — terminal failure cleanup | Done | Durable `lastFailure`, retained journal history, pending clear and once-only reporting prevent submission of the same failed ID. New row red then green; included in 57/57. |
| B2 — supervisor isolation/runtime | Done | A failed group blocks that group; writer fencing stops all groups. Supervisor runs the built `out/solana-main.js` bundle. New child-process row red then green; final 17/17, syntax/import and production-image exports pass. |
| B3 — independent jobs | Done | Remaining healthy jobs finish before the first error is rethrown; writer fencing stops immediately. New row red then green; included in 57/57. |
| B4 — growing-store scans | Done | Quote operation IDs are indexed with one-time legacy migration; sampler promotion uses a durable watermark. Final maker/keeper workflow and package suite pass. |
| B5 — helper copies | Done with explicit skips | Shared helpers imported; legacy PID markers retained alongside SQLite to fence mixed-version launchers. `u32`, `keyBytes` and outside-repository checks remain local where the frozen API/semantics do not match. |
| C1 — watchdog terminal failure | Done | Durable failure handling releases the failed pending action and makes the dispute visible again. Restart/final-failure rows pass; watchdog package 51/51. |
| C2 — intake deduplication | Done | Durable intake/handled-operation state prevents repeated submission across restarts. Panel/listener journeys and their package suites pass. |
| C3 — listener isolation | Done | One trigger failure does not hide independent work. Listener red 0/2 became 2/2; package 7/7. |
| C4 — EVM adapter seam | Done | Pure panel policy/payload/key extraction preserves EVM sequencing, gas, signing, SubmissionStore and Bun polling. Solana has a separate runner. Watchdog's TxId types and nullable terminal result are described below. V reviewed the EVM diff; six C typechecks pass. |
| C5 — persistent stores/history | Done under owner's preserve-history choice | Fsynced JSONL store plus indexed SQLite history with existing 10,000-row page and lookahead. Reads preserve independent consumers and disk history. Legacy ordering/migration red 6/7 became combined panel/listener 9/9. No disk-retention cap was introduced. |
| C6 — helper/signature cleanup | Done with explicit skip | Shared helpers and Kit ed25519 verification replace matching copies; existing on-chain binding remains. Original wrapping `u32` stays local because A exports no equivalent. C total 294 tests, counted once. |
| D0 — native validator diagnostics/races | Done locally; new hosted acceptance pending | Ledger-tool stderr/status are captured. Stopped-ledger `ROOT` fixes the demonstrated numeric-root/newer-archive race; lifetime port lock fixes the demonstrated restart-gap collision. Final real native 1/1, four ledgers/eight snapshots; original hosted failure cause remains unproven. |
| D1 — native keeper failure/expiry | Done | Existing table expanded by five cases for startup/pending terminal failure, expiry without rebuild, and per-pass result handling. Red 2/8 became green native-dex/publisher 9/9; fresh Linux pricefeed 546/546. |
| D2 — publisher/service helpers | Done with explicit skips | Shared budget/private-path/Kit PDA helpers replace matching copies. Publisher's embedded lock stays because safe migration adds code; synchronous web3 PDA, confirmed clock and raw hex have different semantics. No speculative shared `u32` was added. |
| E1 — daily wallet caps | Done | Server role caps use A's daily journal, reload after reopen and cannot be overridden by a wallet. Reopen regression was red against the installed pre-A dependency; G refreshed it. Final focused 4/4 and frontend 161/161. |
| E2 — cleanup/first error | Done | Shared helpers, one locked worker loop and durable failure handling preserve the first safe error. New first-error regression red 0/1 then green; no live Privy claim. |
| E3 — internal exports | Done | Unused internal exports removed; frontend typecheck/build and four byte-identical generated policies pass. |
| F1 — hosted market/native/CRE acceptance | Open; publication authorized | B/D final local workflows and CI invocation review pass. The owner authorized commit/push on 2026-12-02; the orchestrator coordinates publication and hosted validation. A full green hosted run and `CRE_API_KEY` for the GitHub CRE lane remain outstanding. Local CRE success is separate from hosted/production DON coverage. |
| F2 — CI preparation/preview | Done locally | Six selective profiles preserve required pinned Node/tsx dependencies. R6c builds preview WASM once; frontend/CP09 consume the artifact. Structural checks 12/12; post-push timings pending. |
| F3 — duplicate checks | Done | Removed duplicate frontend chain-event runs while retaining CP09's package test coverage; same 12/12 profile checks pass. |
| F4 — memo cache | Done locally | Explicit matching restore/save key and path; cache saved before engine workflow tests. Structural checks pass; no new hosted timing claim. |
| F5 — Docker/live worker preservation | Done locally; Render wiring deferred by owner | Minimal early COPY/build prerequisites approved for default EVM image; runtime bases, existing install RUN bodies, viem and entrypoint preserved. Separate Solana target builds/loads. V image runtime 4/4 Solana and 5/5 EVM. Solana Render selection is deferred to CP14; no deployment. |
| G — pricefeed lock | Done | npm 10.9.4 reproduced missing `utf-8-validate@5.0.10`, exit 1; `npm install` adds only that missing optional-peer entry; `npm ci` exits 0. Exact receipts above. |
| G — manifests/dependency refresh | Done | Unused market-ops `test:solana` removed; requested `build:solana` and four typecheck scripts added. Frozen Oracle/frontend reinstalls refresh A's built files with no other lock changes. Final B/C and image checks pass. |
| G — build order/docs | Done; final guard receipt below | One-line order and existing CP09 shell example now both build clients → chain → solana-tx before installing frontend/oracle. STATUS, deltas, CI layout and generated mapping are reconciled with this record. |
| G / CP09 E4 — helper folding | Skipped/closed under explicit exception | No net code removal in the three assigned helpers; return conventions and necessary wrapper/import/re-export lines defeat extraction. They remain untouched; detailed rationale is in G phase 1 above. |

### CP09 carryover closeout

These IDs belong to the earlier CP09 audit, not the similarly named CP10 agent findings above.

| Finding | Closed/open | Evidence and remaining limit |
|---|---|---|
| D0 — hosted disk exhaustion | **Closed** | Run 46750445602 at `f4d47f5` completed SBF and CP09 without the earlier no-space failure. This closes that disk regression, not the unrelated CP10 market-ops/native failures or overall hosted acceptance. The preexisting STATUS hosted-run entry is preserved. |
| D2 — early cache saving, including Agave | **Closed, implementation/static evidence** | The CP09 SBF path saves Agave/platform-tools before subsequent workflows; F verified its full tool path/version and native error propagation. F4 additionally gives memo explicit restore/save before workflow tests. Local 12/12 checks pass; post-fix hosted cache/timing measurements remain pending under D7. |
| D4 — moved/duplicate TypeScript preparation/checks | **Closed, implementation/static evidence** | F's selective preparation, one preview build and removal of duplicate frontend chain-event checks retain the required CP09 tests. Twelve profile checks, YAML/shell checks and local integrations pass. Hosted timing benefit is unverified. |
| D7 — hosted run/timing/disk record | **Open; hosted evidence pending** | One red baseline run is recorded below. Commit/push is now owner-authorized, with publication coordinated by the orchestrator. Capture full hosted green acceptance, per-job times and `df -h` records for the required consecutive runs; never substitute estimates. |
| E4 — sha256/hex/equalBytes/PDA copies | **Skipped/closed** | Owner's net-removal exception applies. `hex`/`equalBytes` each have one definition in the assigned set; sha256 return/input conventions differ; PDA extraction requires a journey re-export. No helper edits. |

### Reused final agent commands

All relative working directories below are under `/Users/phantomxsd/erosmarkets`. These are A–F executions, not new V or G runs. Fork suites remain excluded exactly as their existing scripts specify. Unless a runner duration is shown, elapsed time was not captured.

| Agent / cwd | Exact command | Exit / count | Coverage or timing provenance |
|---|---|---|---|
| A / root | `PATH="$PWD/packages/pricefeed/node_modules/.bin:$PATH" TMPDIR=/private/tmp npm test --prefix packages/solana-tx` | 0; 10/10 | 9 local cases plus 1 real recovery/scanner/publisher journey. Node runner 184.697681666 s; real journey 184.26131 s; inner Cargo 1/1 in 183.85 s. Nested counts overlap. |
| A / root | `npm run build --prefix packages/solana-tx` | 0 | Build. |
| A / root | `npm run typecheck --prefix packages/solana-tx` | 0 | Typecheck; V independently checked in 0.815 s wall time. |
| B / `oracle/services/market-ops` | `bun run test` | 0; 57/57, 273 assertions | Bun runner 818.10 s. Seven real phases finalize 22+5+1+2+2+0+6 = 38 transactions; outcome 3, claims enabled. Rollover epoch 1→2, quotes 490/510, no stale quotes. |
| B / `oracle/services/market-ops` and `oracle/services/keeper`, separately | `bun run typecheck` | 0 each | Both package typechecks. |
| B / root | `node --test scripts/ops/market-supervisor.test.mjs` | 0; 17/17 | Node runner 10.732455 s; actual child processes, service test doubles. |
| B / root | `npm run build:solana --prefix oracle/services/market-ops` | 0 | Final **674 modules / 1.50 MB** to ignored `out/solana-main.js`. Earlier 677-module receipts above predate the final B build. |
| B / root | `packages/pricefeed/node_modules/node/bin/node --check oracle/services/market-ops/out/solana-main.js` | 0 | Syntax checked after final build. |
| B / root | `packages/pricefeed/node_modules/node/bin/node --input-type=module -e 'import("./oracle/services/market-ops/out/solana-main.js").then(m=>{if(typeof m.runSolanaServices!=="function") throw Error("missing service export");console.log("compiled service import ok")})'` | 0 | Export imported after final build. |
| B / root | `rustup run 1.96.0 rustfmt --check --edition 2021 --config skip_children=true solana/tests/oracle-tests/tests/cp10_market_ops.rs` | 0 | Final test source, after rollover moved to the original warp. |
| C / each of the six cwd rows below | `bun run typecheck` | 0 each | Six typechecks; panel/local-integration repeated after migration fix. |
| C / `oracle/services/panel-runner` | `bun run test` | 0; 125/125 | Latest Bun runner 0.549 s. |
| C / `oracle/services/watchdog` | `bun run test` | 0; 51/51 | Local/mocked service cases. |
| C / `oracle/services/committee-console` | `bun run test` | 0; 33/33 | Local/mocked service cases. |
| C / `oracle/services/local-integration` | `bun run test` | 0; 54/54 | Latest Bun runner 0.341 s. |
| C / `oracle/workflows/listen` | `bun run test` | 0; 7/7 | Local/mocked service cases. |
| C / `oracle/workflows/resolution` | `bun run test` | 0; 15/15 | Local/mocked service cases. |
| C / `oracle/services/panel-runner` and `oracle/workflows/listen`, separately | `npm run test:solana` | 0 each; 7/7 and 2/2 | Adds 9 to the six package suites' 285: **294** unique tests in C's receipt. |
| C / root | `node --import ./oracle/node_modules/tsx/dist/loader.mjs --test oracle/services/panel-runner/test/solana.workflow.ts oracle/workflows/listen/solana.workflow.ts` | 0; 9/9 | Final migration rerun of the same 9, not additional coverage; Node runner 0.934184084 s. |
| D / `packages/pricefeed` | `npm run build && node_modules/.bin/node --test --test-isolation=none --test-reporter=tap dist/test/native-dex.test.js dist/test/solana-publisher.test.js` | 0; 9/9 | Build plus keeper/publisher units using RPC/service doubles. |
| D / root | `bash solana/scripts/native-validator.sh > /tmp/eros-cp10-d-native-final-lock.log 2>&1` | 0; 1/1 | Rust runner 867.51 s. Real Agave/OpenBook/SBF, four isolated ledgers, eight ROOT snapshots and all genesis/account-hash guards. |
| D / root | `packages/pricefeed/node_modules/.bin/node solana/scripts/native_validator.ts < /dev/null` | 0 | Closed-stdin driver smoke. |
| E / `frontend` | `node --import tsx --test tests/solana-automation.test.mjs` | 0; 4/4 | Real SQLite/SDK/transaction construction, explicit RPC/Privy doubles. |
| E / `frontend` | `npm test` | 0; 161/161 | Node runner 3.831807208 s; includes the focused four. |
| E / `frontend` | `npm run typecheck` | 0 | No wall duration captured. |
| E / `frontend` | `npm run build` | 0; 38/38 pages | No total wall duration captured. |
| F / root | `ruby /tmp/cp10-agent-f-checks.rb` | 0; 12/12 | Structural preparation/CI checks. |
| F / root | `python3 /tmp/cp10-f-docker-preservation.py` | 0; 4/4 | Approved final EVM prerequisite and Solana bundle placement checks. |
| F / root | `bash /tmp/cp10-f-extra.sh` | 0 | 3 YAML parses, 58 `bash -n` bodies and scoped diff check. |
| F / root | `python3 /tmp/cp10-f-evm-prerequisites.py` | 0 | Isolated actual Docker COPY/RUN-order reproduction: 3 builds, 5 installs, 3 original RUN blocks; install counts 96/65/56/245/242. macOS Node 24.21.0/npm 11.19.0/Bun 1.3.13. |
| F / root | `python3 /tmp/cp10-f-npm1119-smoke.py` | 0 | Clean darwin/arm64 install, 245 packages. Both package Node binaries executable/version 24.21.0; SQLite/web3/bigint-buffer imports 3/3. Advisory allowScripts warnings required no policy change. V later checks Linux images. |

G's exact install, missing-script, refresh, build and syntax receipts are in the phase-1 tables above. All agents report scoped `git diff --check` exit 0. F's one-off scripts/logs were outside the repository; the final production image commands are retained in the appendix. No new G test source was added for these reversible manifest/docs changes.

### Before-fix failures and final passes

The following are agent-reported executions. Tests were written or expanded before their fixes. Scanner error cases that already passed, integration setup failures and intentionally interrupted runs are identified separately; none is presented as a new regression red.

**A:** cwd root, exact targeted command:

```sh
PATH="$PWD/packages/pricefeed/node_modules/.bin:$PATH" TMPDIR=/private/tmp node --import ./packages/solana-tx/node_modules/tsx/dist/loader.mjs --test --test-name-pattern='<pattern>' packages/solana-tx/test/workflows.test.ts
```

| Pattern/case | Before | After |
|---|---|---|
| `shared_helpers` | exit 1, 0/1 | exit 0, 1/1 |
| `journal_\|scanner_refuses` | exit 1, 2 pass/4 fail: daily count/fee rollover, config reopen, missing pending API | Final combined exit 0, 9/9 |
| `journal_checks_fee` | exit 1 before pre-sign fee check; expanded post-sign pricing-RPC-loss row also exit 1 before reservation fix | Included in final combined 9/9 and full 10/10 |
| `journal_request_hash` | First fixture JSON-field-order error corrected without changing independent expected hash; then genuine locale-comparison exit 1 | Included in final combined 9/9 and full 10/10 |
| `journal_\|scanner_refuses\|shared_helpers` | Combined final command | exit 0, 9/9; scanner missing-cursor/transaction checks were already green on baseline |

**B:** cwd `oracle/services/market-ops` unless noted:

| Exact command | Before | Final pass |
|---|---|---|
| `bun test test/solana-workflows.test.ts --test-name-pattern finalized_failure` | exit 1, `SOLANA_OPERATION_FAILED` | exit 0, 1/1 |
| `bun test test/solana-workflows.test.ts --test-name-pattern a_job_error` | exit 1, missing new runner export | Combined `bun test test/solana-workflows.test.ts --test-name-pattern 'finalized_failure\|a_job_error'`: exit 0, 2/2; both in full 57/57 |
| Root `node --test --test-name-pattern 'Solana blocks' scripts/ops/market-supervisor.test.mjs` | exit 1, old CLI import | exit 0, 1/1; full 17/17 |
| `bun test test/solana-workflows.test.ts --test-name-pattern keeper_drives` | exit 1, 0/1, runner 130.93 s; expiry alone blocked readiness | Final `bun run test`: exit 0, 57/57; real keeper repairs epoch during original lifecycle warp |

The full supervisor command initially returned **1, 15/17** because its startup precondition raced; fixing that precondition produced **0, 17/17**, without changing waits or assertions. Stale installed A helpers blocked an early B run (exit 1); G's frozen dependency refresh resolved it. The ordinary real baseline was **0, 1/1**, runner 805.09 s. A preliminary forced-warp variant was deliberately stopped. A later extra-warp variant returned **1, 56/57**, runner 598.78 s: both maker phases passed, then the unchanged shared Clock-convergence guard timed out. Its cause remains unproven. The final fixture reuses the original five-warp trajectory, preserving rollover assertions and every guard; its final-source full run is the 57/57 receipt above. B's dispatcher smoke returned 0 after the out-path migration but before the final 674-module rebuild; final syntax/import checks and V's image runtime are the later evidence.

**C:** cwd root, panel command `node --import ./oracle/node_modules/tsx/dist/loader.mjs --test oracle/services/panel-runner/test/solana.workflow.ts` returned **1, 1/5** before watchdog/final-failure/pruning/store fixes. Listener command `node --import ./oracle/node_modules/tsx/dist/loader.mjs --test oracle/workflows/listen/solana.workflow.ts` returned **1, 0/2** before isolation. Expanded panel terminal-failure/lagging-reader cases returned **1, 6/7** before their fixes. The owner rejected single-reader destructive GET retention and chose preserved history; the multi-reader test enforces that approved behavior. Extending its existing migration journey with same-slot `a:0`/`B:0` returned **1, 6/7** because SQLite binary ordering skipped an unread legacy row. Persisting the original locale-order ordinal fixes the migration without changing public cursors or deleting history. Final combined panel/listener command above is **0, 9/9**; affected panel/local-integration package suites and both typechecks were rerun successfully after this last fix.

**D:** cwd `packages/pricefeed`, `npm run build && node_modules/.bin/node --test --test-isolation=none --test-reporter=tap dist/test/native-dex.test.js` returned **1, 2/8** (five new rows plus parent failure). Adding publisher coverage after the fix gives the exact green command above: **0, 9/9**. Diagnostic snapshot probe (root, pinned Node `--input-type=module` quoted heredoc; `/tmp/eros-cp10-d-snapshot-regression.log`) captured root 1, waited for full archive 100, and invoked `agave-ledger-tool --ledger <owned-ledger> create-snapshot 1 <owned-ledger>` → **1**, then the same argv with `ROOT` → **0**; outer assertion wrapper → **0**. This demonstrates a specific race, not the unrecorded hosted cause. Both original quoted-heredoc commands are retained in [the command appendix](CP10-audit-commands.md#reused-d-diagnostic-probes). The separate lifetime-lock probe (same Node heredoc form; `/tmp/eros-cp10-d-port-lock.log`) asserts a second owner is rejected both while RPC 16999 is live and while TCP is closed during the actual restart; wrapper → **0**. No extra validator was started for that probe.

D's diagnostic native baseline returned **101, 0/1**, Rust runner 676.95 s: D's own concurrent driver acquired port 16999 in the shutdown gap, and the unchanged genesis guard caught it. A partial ROOT run was intentionally SIGTERM-stopped (**101**) before validating the final lifetime-lock revision. A separate linux/amd64 QEMU validator aborted **134 before health**; it is not a live Linux validator pass. All are distinct from final **0, 1/1**, four-ledger/eight-snapshot native validation.

**E:** cwd `frontend`, `node --import tsx --test --test-name-pattern=solana_automation_reopens_requests_and_reconciles_original_signature tests/solana-automation.test.mjs` returned **1, 0/1**, against installed pre-A journal code (A's final source was already correct). G refreshed the installed copy and verified all 16 built files. `node --import tsx --test --test-name-pattern=solana_automation_stops_failed_requests_and_preserves_first_error tests/solana-automation.test.mjs` returned **1, 0/1** because generic text overwrote the first safe error. Both now pass in focused **0, 4/4** and full **0, 161/161**.

**F:** initial profile checks returned **1, 0/12** (corrected pre-fix invocation from `/tmp`); after implementation **0, 12/12**. Extending them with B bundle wiring returned **1, 10/12**, then **0, 12/12**. Initial Docker baseline assertions failed, then passed **3/3**; the added fourth bundle-placement assertion failed before wiring, then **4/4**. Approved prerequisite checks also failed before and passed after the COPY/build fix. Actual staged EVM Oracle input reproduction `python3 /tmp/cp10-f-evm-inputs.py` from root returned **1**, with Bun installing 236 packages and failing three missing local-package inputs; package-manager dry runs misleadingly returned 0. The approved final prerequisite and fresh npm smoke commands above return 0. No install-safety policy was weakened. Actionlint was skipped as the owner directed; YAML/shell checks are not claimed as actionlint.

### Fresh V validation and reused baselines

| Fresh V check | Exit / count | Measured command wall time | Coverage |
|---|---|---:|---|
| Native Linux arm64 pricefeed build/test | 0; 546/546 | 73.728 s | Real Linux package build/tests; not a live Linux validator. |
| Same image, native-dex from repository cwd | 0; 8/8 | 0.654 s | Checks fixture path independence. Overlaps the full suite. |
| Keeper package | 0; 102/102, 401 assertions | 1.229 s | Previously uncovered package suite. |
| Panel/committee/CRE private-validator integration | 0; fixture 1/1 | 112.673 s | 4 restart stages, 1 accepted panel result, 2 committee signatures, 1 real local CRE CLI invocation, CRE outcome 1. Production DON remains unverified. |
| Policy generation | 0; 4/4 byte-identical JSON files | 3.374 s | Both EVM/Solana trade/protection policies; output generated outside checkout. |
| Affected `cp10_market_ops` clippy target | 0 | 18.296 s | Final Rust test source; no program changes. |
| Solana production image build | 0 | 817.222 s | Actual linux/amd64 image, locally emulated on arm64 host. |
| Solana image runtime | 0; 4/4 | 4.551 s | Built bundle/supervisor exports, pinned Node binaries, ignored env files absent. |
| Default EVM production image build | 0 | 513.517 s | Isolated official BuildKit; actual linux/amd64 image. |
| EVM image runtime | 0; 5/5 | 12.030 s | Linux/x64, Node 24.21.0, Bun 1.3.13, cast 1.8.3, SQLite/SDK/entrypoint/supervisor imports, env files absent. |
| Image/source preservation | 0; 69/69 per image | See exact appendix | Native test and both production images match every changed/new pre-G file. |
| Pre-G checkout preservation | 0; 3,313 hashes | 0.494 s | All original hashes and status unchanged by V; G's later docs are outside that snapshot. |

V setup failures remain in the appendix: temporary policy cwd lost TS aliases (**1**, 0.237 s), then explicit `TSX_TSCONFIG_PATH` passed; image hash stdin lacked Docker `-i` (**1**, 0.523 s), corrected reader passed (**0**, 0.856 s). Legacy default-EVM build hit architecture mismatch (**1**, 8.935 s); explicit pulls passed but plain-tag platform assertion failed (**1**, 0.084 s), so a second legacy build was not started. Isolated checksum-verified official Buildx resolved the environment and built the unchanged final Dockerfile. No application source workaround was made. Initial stopped-Docker probes and corrected discovery/tool-call mistakes are setup issues, not product test passes.

Unchanged `f4d47f5` baseline receipts were carried under the focused scope: Rust **209 passed/4 ignored**, R1 **931/17 skipped**, R2 **355**, R3 **213**, parity **12/12**, oracle SDK **72**, FeedSpec **163**, CLI **39**, risk SDK **6+1**, snapshotter **46**, dryrun **10**, and unaffected chain/e2e checks. The latest applicable CP09 SDK receipt is 72; the older CP10 receipt of 73 is historical, not a fresh result. The standing Node **162** / Bun **11** split includes three manifest-selection cases once, in Node; the audit's **159/14** appears to regroup those three (inference; historical exact command unavailable). No duplicate count-only Bun run was performed under the owner-approved focused scope. B's affected supervisor subset has its newer 17/17 result.

Programs, IDLs, crates, Cargo.lock, CU snapshots, `contracts/`, `oracle/src` and the Python reference are unchanged. The existing path-scoped IDL gate therefore skips its diff. No CU snapshot writes or bound changes occurred. A/B/D live receipts use real private Agave/SBF/OpenBook components; C/E units use explicit RPC/model/Privy doubles with real persistence/signing. No mock result is promoted to a live pass. Final R14/delta/mapping guards pass after the documentation freeze; the exact fresh receipts are below.

### EVM preservation and deployment scope

V reviewed `git diff 046f0c5 -- contracts oracle/src oracle/services/panel-runner/src/runner.ts oracle/services/watchdog/src Dockerfile`. `contracts/` and `oracle/src` are unchanged. C exports only pure panel evaluation/payload/watch-key functions from the existing runner; EVM ordering, policy, gas timing, signing, SubmissionStore and `Bun.sleep` behavior are retained, while `SolanaPanelRunner` owns Solana transport/polling. Watchdog adds generic transaction-ID types and a null terminal-failure branch: the EVM adapter retains its non-null hash result, so this branch is unreachable on its path. These shared files changed; they are not described as byte-identical.

F's default EVM Docker target retains its original runtime bases/version declarations, existing installation RUN bodies, viem-only frontend dependency and entrypoint. The owner approved only the minimal missing local-package COPY/build prerequisites. Solana has an explicit separate target and compiled supervisor bundle; both images passed local builds/runtime checks. The live EVM Render worker's behavior is preserved. The Solana worker remains **local-only until CP14**; selecting/deploying its Render target is owner-deferred, not completed by a passing image build.

### Hosted CI timings and owner actions

These are F's measured per-job times from [run 46750445602](https://github.com/xipharis/erosmarkets/actions/runs/46750445602), at `f4d47f5`. They are the **red pre-fix hosted baseline**, not local run durations or estimates of this uncommitted tree.

| Hosted job | Baseline seconds / result | Post-fix hosted seconds |
|---|---|---|
| EVM | 174 / passed | Pending authorized publication/run |
| Reference | 34 / passed | Pending authorized publication/run |
| Rust host | 357 / passed | Pending authorized publication/run |
| IDL gate | 7 / passed, diff skipped | Pending authorized publication/run |
| Frontend | 662 / passed | Pending authorized publication/run |
| SBF build | 762 / passed | Pending authorized publication/run |
| Memo workflow | 757 / passed | Pending authorized publication/run |
| CU/parity workflows | 838 / passed | Pending authorized publication/run |
| CP09 validator | 982 / passed | Pending authorized publication/run |
| Transport publisher | 727 / passed | Pending authorized publication/run |
| Market-ops validator | 771 / failed | Pending authorized publication/run |
| Native validator | 884 / failed | Pending authorized publication/run |
| Panel/CRE | Skipped; no `CRE_API_KEY` | Pending CRE secret and authorized publication/run |

**Owner approval (2026-12-02):** the owner explicitly approved complete **SD-38, SD-39 and SD-41** and authorized commit/push. All three deltas are now **approved**; SD-40 and SD-42 remain approved. The orchestrator coordinates publication. Full hosted green CI, D7 consecutive-run timings/disk records and the GitHub CRE credential remain outstanding. Render wiring stays deferred to CP14. R12 browser access, live Privy enforcement, production DON, provider archival/history and deployed Eros devnet program verification remain **unverified**. Approval does not turn those unexecuted checks into passes.

**Ignored local configuration, separate from tracked audit edits:** the owner's development provider credential was saved only as server-side `SOLANA_NATIVE_RPC` in ignored `.env` and `frontend/.env.local`, both mode 0600, preserving existing entries. Read-only devnet health/genesis probes exited 0. No credential or URL appears in this receipt. Most writers still use JSON `rpcUrl` configuration and local-only write guards; these were not changed or activated. No public spending occurred. Image checks confirmed both ignored env files are absent. Owned validators were closed; V removed its temporary Buildx builder/container/volume/tool root and restored Colima to its initially stopped state. No pending code request remains for another implementation agent. V's pre-approval documentation guards passed as recorded below; publication and the external evidence above remain outstanding.

### Final changed-file inventory

**73 tracked/untracked, non-ignored paths** in the combined audit tree: A 11, B 11, C 22, D 5, E 7, F 4, G 13. Each path is listed under its editing owner below. G edited only its assigned docs/manifests/lock; `render.yaml` belongs to F in this change. The three E4 helper files remain untouched. The two ignored local env files are recorded separately above. V and the orchestrator made no repository edits.

`STATUS.md` already contained the hosted-run entry when G started. That entry was preserved; G owns the later phase-2 corrections and new turn log. MAPPING is generated from its overview source. The 69-file image source check predates G's four newly changed/added documentation paths and is not a 73-file post-doc image claim.

**Agent A (11):**

- `packages/solana-tx/README.md`
- `packages/solana-tx/src/budget.ts`
- `packages/solana-tx/src/helpers.ts`
- `packages/solana-tx/src/index.ts`
- `packages/solana-tx/src/journal.ts`
- `packages/solana-tx/src/scanner.ts`
- `packages/solana-tx/src/service.ts`
- `packages/solana-tx/src/signer.ts`
- `packages/solana-tx/src/types.ts`
- `packages/solana-tx/test/validator-runner.ts`
- `packages/solana-tx/test/workflows.test.ts`

**Agent B (11):**

- `oracle/services/keeper/src/solana.ts`
- `oracle/services/market-ops/src/solana-chain.ts`
- `oracle/services/market-ops/src/solana-main.ts`
- `oracle/services/market-ops/src/solana-maker.ts`
- `oracle/services/market-ops/src/solana-store.ts`
- `oracle/services/market-ops/src/solana.ts`
- `oracle/services/market-ops/test/solana-validator-runner.ts`
- `oracle/services/market-ops/test/solana-workflows.test.ts`
- `scripts/ops/market-supervisor.test.mjs`
- `scripts/ops/solana-supervisor.mjs`
- `solana/tests/oracle-tests/tests/cp10_market_ops.rs`

**Agent C (22):**

- `oracle/services/committee-console/src/sign/solana.ts`
- `oracle/services/local-integration/src/solana-lock.ts`
- `oracle/services/local-integration/src/solana-main.ts`
- `oracle/services/local-integration/src/solana-read-model.ts`
- `oracle/services/local-integration/src/solana-registry.ts`
- `oracle/services/local-integration/src/solana-runtime.ts`
- `oracle/services/local-integration/src/solana-store.ts`
- `oracle/services/panel-runner/src/runner.ts`
- `oracle/services/panel-runner/src/solana-chain.ts`
- `oracle/services/panel-runner/src/solana-main.ts`
- `oracle/services/panel-runner/src/solana-runner.ts`
- `oracle/services/panel-runner/src/solana-submissions.ts`
- `oracle/services/panel-runner/test/solana.workflow.ts`
- `oracle/services/watchdog/src/dispute.ts`
- `oracle/services/watchdog/src/solana-chain.ts`
- `oracle/services/watchdog/src/solana-main.ts`
- `oracle/services/watchdog/src/types.ts`
- `oracle/services/watchdog/src/watchdog.ts`
- `oracle/workflows/listen/solana-main.ts`
- `oracle/workflows/listen/solana.ts`
- `oracle/workflows/listen/solana.workflow.ts`
- `oracle/workflows/resolution/solana.ts`

**Agent D (5):**

- `packages/pricefeed/src/native/dex-keeper.ts`
- `packages/pricefeed/src/solana-pipeline.ts`
- `packages/pricefeed/src/solana-service.ts`
- `packages/pricefeed/test/native-dex.test.ts`
- `solana/scripts/native_validator.ts`

**Agent E (7):**

- `frontend/src/server/policy.ts`
- `frontend/src/server/privy.ts`
- `frontend/src/server/solana-automation.ts`
- `frontend/tests/solana-automation.test.mjs`
- `services/automation/README.md`
- `services/automation/solana.ts`
- `services/automation/worker.ts`

**Agent F (4):**

- `.github/actions/prepare-solana-services/action.yml`
- `.github/workflows/solana-port.yml`
- `Dockerfile`
- `render.yaml`

**Agent G (13):**

- `docs_port/CP10-audit-commands.md`
- `docs_port/CP10-validation.md`
- `docs_port/MAPPING.md`
- `docs_port/SPEC_DELTAS.md`
- `docs_port/STATUS.md`
- `docs_port/TESTING.md`
- `docs_port/mapping/overview.md`
- `oracle/services/committee-console/package.json`
- `oracle/services/market-ops/package.json`
- `oracle/services/panel-runner/package.json`
- `oracle/services/watchdog/package.json`
- `oracle/workflows/listen/package.json`
- `packages/pricefeed/package-lock.json`

### Post-documentation checks

V ran these fresh checks after G froze the seven documentation paths. Cwd for every command: `/Users/phantomxsd/erosmarkets`. Durations are measured full command wall time, not test-runner durations.

| Command | Exit | Count/result | Wall seconds |
|---|---:|---|---:|
| `python3 solana/scripts/check_mapping.py` | 0 | 1,145 items / 38 contracts; generated mapping current | 2.191 |
| `python3 -m unittest solana/scripts/test_check_mapping.py solana/scripts/test_check_deltas.py` | 0 | 9/9 guard tests | 17.201 |
| `python3 solana/scripts/check_deltas.py` | 0 | 49 deltas, 116 named references, 114 present, 2 future checks (CP11/CP14); existing SD-04 approval reminder preserved | 0.263 |
| `git diff --check` plus V's final hash/status comparison | 0 | 3,314 hashes unchanged during guards; identical status, 73 intended paths; exactly G's seven docs differ from V-start, no runtime change | 0.255 |

G's `python3 solana/scripts/gen_mapping.py` and `git diff --check` each exited 0 before freeze. The inventory check found 73/73 owned paths with no duplicates/unowned entries (G 13); the private-value/ignored-file check exited 0, with no credentials in changed content and both ignored env files still mode 0600. No new G test was introduced. V's measured logs are `final-*.log.json` in `/private/tmp/eros-cp10-v-QkFI1g/`; these are local receipts, not hosted CI. Only this receipt and the corresponding STATUS result were appended afterward; these receipt-only additions leave mapping, delta declarations and test inputs unchanged. No runtime suite or image rerun is needed for those receipt-only edits.

### Owner approval and publication follow-up (2026-12-02)

After the completed local audit and guard receipts above, the owner explicitly approved complete SD-38/SD-39/SD-41 and authorized commit/push. SPEC_DELTAS and current approval blockers now reflect that decision; historical test results and failed attempts are unchanged. The orchestrator owns publication, with V running only the short affected documentation guards after this freeze. G edited only SPEC_DELTAS.md, STATUS.md and this receipt, and ran no tests or git publication commands for this approval-only update. CP10 remains unverified pending hosted green CI and the existing external coverage gaps.
