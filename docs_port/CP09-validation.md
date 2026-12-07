# CP09 validation receipt (2026-12-01)

This receipt records the implementation handoff before the subsequent owner-requested commit documented in `STATUS.md`.

Base: `f77c47b` on `port/solana`, preserving `174c797` and `7c7c7d6`. The first command was `git fetch && git status` (exit 0): clean, ahead of origin by one commit. No reset, merge, commit, push or public deployment was performed.

Work split: lead owned `@eros/chain`, integration harnesses, shared locks/CI and documentation; A generated clients/layout bridge/error identities, then became the dedicated validation runner; B implemented additive SDK/CLI support and the live reviewed-signature helper; C implemented manifest schema/generator/verifier and tamper assertions. All four runtime records use `gpt-6-astra` / `max`, with inherited `service_tier = "fast"` configuration. Served service tier is not exposed in turn metadata. No model/effort substitution or nested delegation occurred.

Workflow assertions preceded implementation. Cross-review resolved Kit preflight error identity, confirmation metadata lag, cancellation of subscription reads, EVM receipt cleanup and retaining the full event ABI after viem simulation. C's independent ALT pins also reject self-consistent replacement/omission. B reviewed final package/CI boundaries and verified installed frontend package imports, including the existing FeedSpec hash vector. C also caught the child-process stdout-drain race; waiting for `close` fixed it, and the affected real Solana workflow was rerun. B caught a root-directory Cargo invocation missing the explicit `+1.96.0` pin; CI now uses it. All final cross-review findings are resolved. No review finding required a program bound, economic or trust-policy change.

The first integration attempts exposed fixture/packaging issues: a real EVM resolution-authority contract was required; real listing staging needed the existing 900-second horizon allowance; release required a full valid INDEX window; packed file dependencies needed compiled dist entry points and compatible Kit peers; the loader requires at least 10,240 extension bytes, the System program account and one following slot for visibility. The nested Node test runner needed its own text reporter rather than an inherited binary test IPC context. These were fixed without changing economic assertions, canonical IDLs, programs or accepted limits.

Runtime: gpt-6-astra / max, inherited configured fast. Service tier is not emitted in turn metadata. Tool environment prepends repository pricefeed Node24.21.0, isolated `/private/tmp/eros-audit-reference/bin` Python3.15.2+numpy2.5.2, Agave4.1.2 and AVM. Task-only RUSTUP_TOOLCHAIN=1.96.0 and CARGO_PROFILE_DEV_DEBUG=0. Foundry1.8.3, Anchor1.2.2, platform-tools v1.57. No global compiler/system Python/system power settings changed. Cargo/Anchor builds/tests serialized. No EROS_CU_WRITE or snapshot rewrite.

| Check | CWD | Exact command | Exit | Duration |
|---|---|---|---:|---:|
| CU | `/Users/phantomxsd/erosmarkets/solana` | `bash scripts/cu-check.sh` | 0 | 116.382 s |
| R1 | `/Users/phantomxsd/erosmarkets/contracts` | `forge build --sizes && FOUNDRY_PROFILE=ci FOUNDRY_FUZZ_RUNS=256 FOUNDRY_INVARIANT_RUNS=16 FOUNDRY_INVARIANT_DEPTH=32 forge test` | 0 | 23.355 s |
| R14 | `/Users/phantomxsd/erosmarkets` | `python3 solana/scripts/check_mapping.py && python3 -m unittest solana/scripts/test_check_mapping.py solana/scripts/test_check_deltas.py && python3 solana/scripts/check_deltas.py` | 0 | 40.431 s |
| R2 | `/Users/phantomxsd/erosmarkets/oracle` | `forge build && forge test` | 0 | 24.509 s |
| R3 | `/Users/phantomxsd/erosmarkets` | `python3 -m unittest discover -s reference/tests/a -p 'test_a00[!2].py' && for d in b audit integration; do python3 -m unittest discover -s reference/tests/$d -p 'test_*.py' || exit 1; done` | 0 | 20.603 s |
| R5 | `/Users/phantomxsd/erosmarkets/solana` | `cargo +1.96.0 test --workspace --no-fail-fast` | 0 | 275.857 s |
| R6 | `/Users/phantomxsd/erosmarkets` | `python3 solana/scripts/export_math_vectors.py --check && cargo +1.96.0 test --manifest-path solana/Cargo.toml -p eros-math && python3 solana/scripts/sample_solidity_kernel.py --check && python3 solana/scripts/sample_solidity_book.py --check && python3 solana/scripts/sample_solidity_engine.py --check` | 0 | 16.377 s |
| R6c | `/Users/phantomxsd/erosmarkets` | `sh solana/clients/preview-math/build.sh && npm test --prefix solana/clients/preview-math` | 0 | 0.275 s |
| R7-bindings | `/Users/phantomxsd/erosmarkets` | `python3 solana/scripts/gen_engine_bindings.py --check && python3 -m unittest solana/scripts/test_gen_engine_bindings.py` | 0 | 0.096 s |
| R7-memo | `/Users/phantomxsd/erosmarkets/solana` | `EROS_MEMO_SBF="$PWD/target/deploy-memo/eros_engine.so" cargo +1.96.0 test -p eros-engine-tests` | 0 | 110.556 s |
| R8 | `/Users/phantomxsd/erosmarkets` | `bash solana/scripts/parity.sh` | 0 | 11.817 s |
| R9-signatures | `/Users/phantomxsd/erosmarkets/solana` | `cargo +1.96.0 test -p eros-oracle-tests --features testnet --test faucet_journey && node scripts/oracle_sig_vectors.ts --check` | 0 | 6.596 s |
| R9b-fixture | `/Users/phantomxsd/erosmarkets/solana` | `bash scripts/fetch_dex.sh` | 0 | 0.044 s |
| R9b-pricefeed | `/Users/phantomxsd/erosmarkets` | `npm run build --prefix packages/pricefeed && node --test packages/pricefeed/dist/test/native-dex.test.js` | 0 | 3.95 s |
| R9b-vectors | `/Users/phantomxsd/erosmarkets/solana` | `python3 scripts/native_vectors.py --check` | 0 | 0.025 s |
| anchor | `/Users/phantomxsd/erosmarkets/solana` | `/Users/phantomxsd/.avm/bin/anchor-1.2.2 build` | 0 | 52.122 s |
| chain-build | `/Users/phantomxsd/erosmarkets/packages/chain` | `npm run build && npm run typecheck` | 0 | 2.133 s |
| chain-solana-final | `/Users/phantomxsd/erosmarkets/solana/tests/cp09` | `node --import tsx --test --test-name-pattern=solana_adapter workflows.test.ts` | 0 | 131.764 s |
| chain-workflows | `/Users/phantomxsd/erosmarkets` | `npm test --prefix packages/chain` | 0 | 129.001 s |
| client-build-tests | `/Users/phantomxsd/erosmarkets` | `npm run build --prefix solana/clients && npm run typecheck --prefix solana/clients && node --test solana/clients/test/codegen.test.ts solana/clients/test/errors.test.ts && npm run check:generated --prefix solana/clients` | 0 | 28.177 s |
| clients-final | `/Users/phantomxsd/erosmarkets/solana/clients` | `npm run build && npm run typecheck && npm test && npm run check:generated && npm run check:manifest-schema` | 0 | 27.211 s |
| clippy | `/Users/phantomxsd/erosmarkets/solana` | `cargo +1.96.0 clippy --workspace --all-targets -- -D warnings` | 0 | 2.44 s |
| cp09-typecheck | `/Users/phantomxsd/erosmarkets/solana/tests/cp09` | `npm run typecheck` | 0 | 1.862 s |
| feedspec | `/Users/phantomxsd/erosmarkets/oracle/packages/feedspec` | `bun run typecheck && bun test` | 0 | 0.844 s |
| fmt | `/Users/phantomxsd/erosmarkets/solana` | `cargo +1.96.0 fmt --all --check` | 1 | 0.645 s |
| fmt | `/Users/phantomxsd/erosmarkets/solana` | `cargo +1.96.0 fmt --all --check` | 0 | 0.711 s |
| frontend | `/Users/phantomxsd/erosmarkets` | `npm test --prefix frontend && npm run typecheck --prefix frontend && npm run build --prefix frontend` | 0 | 27.199 s |
| idl-diffs | `/Users/phantomxsd/erosmarkets/solana` | `for n in eros_engine eros_oracle eros_oracle_testnet eros_venue eros_native; do diff <(python3 -m json.tool target/idl/$n.json) <(python3 -m json.tool idl/$n.json) || exit 1; done` | 0 | 0.517 s |
| idl-testnet | `/Users/phantomxsd/erosmarkets/solana` | `/Users/phantomxsd/.avm/bin/anchor-1.2.2 idl build -p eros_oracle -o target/idl/eros_oracle_testnet.json -- --features testnet` | 0 | 2.877 s |
| native-validator | `/Users/phantomxsd/erosmarkets/solana` | `CARGO_PROFILE_DEV_DEBUG=0 bash scripts/native-validator.sh` | 0 | 841.02 s |
| oracle-cli | `/Users/phantomxsd/erosmarkets/oracle/packages/oracle-cli` | `bun run typecheck && bun test` | 0 | 2.379 s |
| oracle-sdk | `/Users/phantomxsd/erosmarkets/oracle/packages/oracle-sdk` | `bun run typecheck && bun test` | 0 | 5.156 s |
| risk-sdk | `/Users/phantomxsd/erosmarkets/packages/risk-sdk` | `npm test` | 0 | 1.796 s |
| sbf-crates | `/Users/phantomxsd/erosmarkets/solana` | `for c in eros-math eros-book eros-risk; do cargo-build-sbf --tools-version v1.57 --manifest-path crates/$c/Cargo.toml || exit 1; done` | 0 | 1.868 s |
| sbf-forwarder | `/Users/phantomxsd/erosmarkets/solana` | `bash scripts/cre/build-forwarder.sh` | 0 | 2.353 s |
| sbf-math | `/Users/phantomxsd/erosmarkets/solana` | `cargo-build-sbf --tools-version v1.57 --manifest-path tests/math-bench/Cargo.toml` | 0 | 0.281 s |
| sbf-memo | `/Users/phantomxsd/erosmarkets/solana` | `cargo-build-sbf --tools-version v1.57 --manifest-path programs/eros-engine/Cargo.toml --sbf-out-dir target/deploy-memo -- --config 'profile.release.package.eros-risk.debug-assertions=true'` | 0 | 5.788 s |
| sbf-testnet | `/Users/phantomxsd/erosmarkets/solana` | `cargo-build-sbf --tools-version v1.57 --manifest-path programs/eros-oracle/Cargo.toml --sbf-out-dir target/deploy-testnet --features testnet` | 0 | 12.344 s |

Counts and outcomes (final source):
- R1 **931 passed /17 skipped** across161 Foundry suites; R2 **355 passed** across41 suites; R3 **213 passed** (27+171+8+7 Python tests).
- R5 workspace **209 passed /2 intentionally ignored**, all doctests clean. Ignored tests are the pre-existing CRE export helper and the explicit CP09 validator entrypoint; the latter ran successfully through the actual Node/validator workflow below.
- Final fmt and clippy warnings-denied pass exit0. Initial fmt failure concerned only lead-owned new cp09.rs formatting; lead fixed it without changing assertions. The original failed receipt remains fmt-initial; final receipts are0.711s and2.440s.
- R6 **28 math tests**, reference-vector export and all3 Solidity samples current. R6c **6/6** WASM vectors. R7 canonical binding checks **4/4**, Memo/Dot debug-assertion SBF engine suite **33 passed**. R8 **12/12** (10 identical,2 documented divergences). R9 faucet **1/1** and CP07 canonical signature-vector check pass.
- All5 normalized Anchor IDL diffs pass (engine/oracle/oracle_testnet/venue/native). Six SBF command logs (Anchor,math,crates,testnet,forwarder,memo) scanned: **zero frame-overflow diagnostics**.
- CU standing checks pass existing snapshot+5% tolerance and at least10% margin: engine **1,242,890CU /11.22% headroom**; oracle/venue **51paths,max114,640CU /91.81%**; native **19paths,max128,630CU /90.81%**. No CU snapshots or bounds changed.
- OpenBook approved source fixture verified unchanged: macOS SHA256 `375236b7d06af6d449b8c99e9cc59bad2155862d78c9a50ccd32effcb6e894b4`. Native Fraction vectors current; root pricefeed build and exact native test command **3/3**.
- Final frontend EVM regression **157/157** plus TypeScript and full Next production build exit0 (27.199s). Existing EVM ABI/public manifest preserved.
- Final clients build/typecheck/codegen/schema checks all0. Node reports3/3: **2 asserted workflow tables** (codegen drift and program-scoped errors) plus the manifest-helper module import; real manifest assertions execute only in the live workflow. Codegen table proves deterministic regeneration and refusal for modified,missing,unexpected sources and IDL hash drift. Error table includes actual Kit preflight construction,nested CPI,missing/forged logs,colliding codes and unknown runtime failures.
- Chain build/typecheck and CP09 harness typecheck0. Oracle SDK **73/73 /573 expectations**, feedspec **163/163 /587 expectations**, oracle CLI **39/39 /237 expectations**; all TypeScript checks0 and new CLI commands exercised via their entrypoints. Risk SDK legacy accounting script, **6/6 EVM read-model**, **1/1 Solana full-width accounting/CP02 preview** pass; both typechecks0.
- R14 dedicated receipt0:1,145 mapped items/38contracts,9guardtests,44deltas,106namedchecks,104present,2future. Lead repeated the same exact root command after tracked docs and reported0 with the same counts; future checks are SD18/CP11 and SD31/CP14, unchanged SD04 production policy is not a new CP09 decision.

Actual adapter/manifest/signing workflows:
- Full `npm test --prefix packages/chain` root exit0,129.001s: outer **2/2** (Solana124.688s,Anvil3.691s); nested **18/18**, including14 compact tamper subcases, canonical hash obligation, SDK live signatures, frontend real-manifest verifier and CLI adapter read. Original artifact9Fqv5P is retained.
- Cross-review then changed only the TypeScript child-process completion event from `exit` to `close`, so stdout is fully drained. The focused final Solana command in the table passed exit0,131.764s, **1/1 outer plus18/18 nested**. No EVM/protocol/Rust sources changed, so unrelated suites were not repeated. Final artifact `artifacts/port/CP08/runner/eros-cp08-validator-RyaUTL`, copied public TAP/results in validation/cp09-live-final.log/json.
- Final Solana hand arithmetic: initial/final tokens2,000,000 atoms; deposit/allocation1,000,000; passive bid2lots@tick500; absent after cancel; free1,000,000 after release and0 after withdrawal.8 confirmations,33 decoded event-CPI events,28 subscription events,0 after unsubscribe; real generated account/order/return-data decoders exercised. Actual Kit preflight failure retains engine identity.
- Final transaction CU `[10170,22723,34333,52790,30274,37675,14886,36014]`; maximum **52,790 /96.23% headroom**. SDK observation,panel,reviewed signatures accepted on chain; panel23,360CU, reviewed66,747CU (**95.23% minimum signature headroom**). Reviewed bundle1520bytes without ALT(refused),1089bytes with real ALT(accepted). ProgramData allocation includes real loader extension padding and full artifact-hash verification.
- Final persisted **localnet** manifest identity: `{"cluster":"localnet","genesisHash":"GqAmQq5vLxGgu7reXgf7xWbF4MpigCe7Q7kZSDBoTmCv","deploySlot":"46","verifiedAt":{"slot":"211","blockhash":"5d8PRB3oEa7RfUXPUcNS1ibWgayzMEfcQrY1XPHxdj34"}}`. No public/devnet deployment claimed.

Native real-validator standing suite:
- `CARGO_PROFILE_DEV_DEBUG=0 bash scripts/native-validator.sh`, cwdsolana, exit0,841.020s; Rust **1/1** in833.37s, four real lifecycles (**YES/INVALID × combined/spot-only**).
- ArtifactsBq2Axl/lAuTWq/xFpul6/Oee2RL all end withclose.293send+20service receipts. Per-world maxima119,678/128,630/119,630/122,630CU; overall **128,630 /90.81% headroom**. Service maxarb85,895;keeper81,053;spotquotes45,461;publish10,170. Native logs report264 account-constraint exercises over15instruction families; host negative probes are not conflated with313 RPC receipts.

Real versus mocked: R1/R2 execute EVM contracts in Foundry; reference suites use independent Python/Fraction; Rust/CU suites execute actual Eros and pinned OpenBook SBFs in LiteSVM. Pricefeed native test uses real-DEX byte vectors and explicitly mocked event-history RPC transport. Adapter trade/signing/manifest and native-validator workflows use actual owned Agave validators; the equivalent EVM adapter journey uses actual Anvil. No mocked RPC result substitutes for the live workflow assertions.

R12 final result: **partially exercised; live-data/no-console-error criteria not passed**. Initial browser-connection failures were resolved by the owner. Actual Chrome158/extension0.6 sessionlkbt inspected all6 required route types;7 primary+1 bounded-retry screenshots were saved and viewed; per-page console was read. Fresh10 history503 console entries, unavailable live mark/chart, explicit reserve-read failure and unresolved history prevent a full pass. ServerMONAD_RPC_URL was absent; workspace had no alternate configured server endpoint. One lead-authorized task-only publicRPC attempt from11:25:12–11:26:12UTC with isolated caches still did not complete history. No429 assumed; functioning EVM log/history and reserve reads remain the concrete external dependency. B/C unverified(no wallet). Exact executed browser/selector/console/screenshot commands and outcomes are recorded below. Owned browser session closedexit0 and frontendport33109 is unbound; shared daemon/browser remain untouched.

Preservation/cleanup: root `git diff --name-only -- contracts oracle/src solana/programs solana/crates frontend/src/abi frontend/src/config/public-manifest.json solana/idl solana/tests/fixtures/openbook-pin.json` exit0 with no paths. No protocol economics/bounds,canonical IDL,EVM ABI/publicmanifest,approved OpenBook pin,global tools/systemPython/power settings changed. No commit,push or public deployment. All validator/workflow subprocesses were task-owned and closed by their harness. Cargo lane is free after the final focused run. Final repository checks are recorded below.

## R12 actual Chrome check: partial, live-data criteria not passed

CWD `/Users/phantomxsd/erosmarkets`; pinned Node24.21.0 via `PATH="$PWD/packages/pricefeed/node_modules/node/bin:$PATH"`. Followed `/Users/phantomxsd/.claude/skills/browser-skill/SKILL.md`; no user tabs borrowed, wallet access or financial writes. Initial connection failures are retained in browser/diagnostic.md. After the owner connected the extension, `bsk --scope eros-cp09 browsers` exit0 identified Chrome158.0.0.0 / extension0.6.0, instance23d67df3. The active owned session was lkbt, tab1310373131.

Owned frontend: `npm run dev --prefix frontend -- --hostname 127.0.0.1 --port 33109` reached Ready. `bsk --scope eros-cp09 open http://127.0.0.1:33109/ --browser 23d67df3 --timeout-ms 20000 --max-tokens 6000` exit0. Navigated via observed UI links (Markets, the Warriors perp, Docs, Resolution, Portfolio); selected Liquidity in the market details selector. All successful click/select/sync/read/console/screenshot commands exited0. An uppercase text guard was refused before clicking; passive DOM read confirmed the CSS-uppercase link actually contains `Markets`, and the corrected observed guard passed. Full-page screenshots were refused on changing observations; viewport screenshots and complete VOM reads were used, with no bypass.

| Route | Actual browser observation |
|---|---|
| `/` | Landing content and navigation render; no console error (development notice and one CSS-preload warning). |
| `/markets` | Two questions, zero trading now; both paused/halted and past scheduled close. OI2142.011 and530.735 claims displayed. Warriors book quote0.536/0.556; both live marks unavailable. Stored-history503 console errors. |
| `/m/0x0ff5EAE643CB7E303f1726A92C03686674D445C0` | Chart shell, order ticket, book, reserve and resolution panels render. Book shows150.000 claims per side at0.536/0.556, spread0.020; ticket at-most0.556. Chart says `No observations yet`; mark/index unavailable; resolution remains `Reading the resolution history…`; reserve screenshot shows `Reserve read failed. Retry`. Header intermittently `RPC LAGGING`. |
| `/docs` | Overview/navigation/article render. No new page-specific error; CSS-preload warning. |
| `/resolution` | Oracle market accordion list renders logged out. No new page-specific error; CSS-preload warning. |
| `/portfolio` | Logged-out explanatory state and disabled login render. No new page-specific error; CSS-preload warning. |

Fresh console evidence:10 HTTP503 error entries across `api/price-history` for the two listed engines and `api/resolution-events` for the selected Warriors perp; no observed429 is claimed. The old server configuration has no `MONAD_RPC_URL`: `/Users/phantomxsd/erosmarkets/packages/pricefeed/node_modules/node/bin/node --env-file=frontend/.env.local -e 'console.log(JSON.stringify({MONAD_RPC_URL_configured:Boolean(process.env.MONAD_RPC_URL)}))'` exit0 prints false only. `frontend/src/server/log-scan.ts` explicitly requires that variable for stored-history reads. No secret values were printed.

The lead checked available workspace configuration and authorized one bounded attempt with the already configured public provider. Restart command:

```sh
PATH="$PWD/packages/pricefeed/node_modules/node/bin:$PATH" MONAD_RPC_URL=https://testnet-rpc.monad.xyz PRICE_HISTORY_DIR="$PWD/artifacts/port/CP09/browser/retry-price-history" RESOLUTION_EVENTS_DIR="$PWD/artifacts/port/CP09/browser/retry-resolution-events" npm run dev --prefix frontend -- --hostname 127.0.0.1 --port 33109
```

This task-only process ran from11:25:12 to11:26:12UTC; no env file/code changes. Navigated the existing owned session back to the market after syncing the changed document. At the bound, the chart still had no observations and resolution was still loading; both isolated cache directories remained empty. No completed history backfill or live-data pass is claimed. The retry console contained development/preload messages; HTTP200 from the RPC proxy is not treated as proof of successful RPC payloads. The owned server was intentionally stopped with Ctrl-C (process exit1), port33109 verified unbound, and `bsk --scope eros-cp09 close --session lkbt` exited0. Shared daemon/Chrome app remain untouched.

R12 JourneyA result: **partially exercised; live-data/no-console-error criteria not passed**. Current dependency is a functioning log-capable EVM RPC/history source and successful reserve reads, not a disconnected browser. Journeys B/C: **unverified(no wallet)**; no login/trade attempted.

Supplemental artifacts (the outcomes and commands are recorded here):7 primary screenshots `home.png`, `markets-viewport.png`, `market-terminal.png`, `market-reserve.png`, `docs.png`, `resolution.png`, `portfolio.png`;1 bounded-retry screenshot `market-public-rpc.png`. All8 were opened with view_image. VOM text files for every page/panel, six per-page console JSON files, `network.json` (bounded/truncated buffer, not full-history proof), retry console/final VOM, dev-server logs and successful close receipt are under `artifacts/port/CP09/browser/`.

Exact successful browser command ledger (CWD `/Users/phantomxsd/erosmarkets`; every command below exit0). Pipe captures used `set -o pipefail`; the browser CLI invocations below are the executed commands before the `| tee <artifact>` capture. Session IDs, refs and observations are the actual observed values for this run, not reusable assumptions for a future browser session.

```sh
bsk --scope eros-cp09 browsers
bsk --scope eros-cp09 open http://127.0.0.1:33109/ --browser 23d67df3 --timeout-ms 20000 --max-tokens 6000
bsk --scope eros-cp09 read --session lkbt --ref @e3 --fields-json '[{"key":"text","read":"text"},{"key":"href","read":"attribute","attribute":"href"}]' --json
bsk --scope eros-cp09 click @e3 --session lkbt --expect '[{"target":"@e3","field":"text","equals":"Markets"}]'
bsk --scope eros-cp09 read --session lkbt --ref @e79 --json
bsk --scope eros-cp09 read --session lkbt --ref @e65 --fields-json '[{"key":"text","read":"text"},{"key":"href","read":"attribute","attribute":"href"}]' --json
bsk --scope eros-cp09 click @e79 --session lkbt --expect '[{"target":"@e79","field":"text","equals":"Got it"}]'
bsk --scope eros-cp09 click @e65 --session lkbt --expect '[{"target":"@e65","field":"text","equals":"Open perp marketTrading paused · Halted, awaiting outcome"}]'
bsk --scope eros-cp09 select @e116 --value Liquidity --session lkbt --expect '[{"target":"@e116","field":"value","equals":"Resolution"}]'
bsk --scope eros-cp09 scroll-to @e116 --session lkbt --expect '[{"target":"@e116","field":"value","equals":"Liquidity"}]'
bsk --scope eros-cp09 click @e85 --session lkbt --expect '[{"target":"@e85","field":"text","equals":"Docs"}]'
bsk --scope eros-cp09 click @e128 --session lkbt --expect '[{"target":"@e128","field":"text","equals":"Resolution"}]'
bsk --scope eros-cp09 click @e183 --session lkbt --expect '[{"target":"@e183","field":"text","equals":"Portfolio"}]'
```

Exact page observation commands and artifact capture, exit0:

```sh
bsk --scope eros-cp09 sync --session lkbt --max-tokens 3000 | tee artifacts/port/CP09/browser/home-sync.txt
bsk --scope eros-cp09 sync --session lkbt --max-tokens 7000 | tee artifacts/port/CP09/browser/markets.txt
bsk --scope eros-cp09 sync --session lkbt --max-tokens 6000 | tee artifacts/port/CP09/browser/markets-settled.txt
bsk --scope eros-cp09 sync --session lkbt --json --max-tokens 4000 | tee artifacts/port/CP09/browser/markets-sync.json
bsk --scope eros-cp09 sync --session lkbt --max-tokens 8000 | tee artifacts/port/CP09/browser/market.txt
bsk --scope eros-cp09 sync --session lkbt --max-tokens 7000 | tee artifacts/port/CP09/browser/market-settled.txt
bsk --scope eros-cp09 sync --session lkbt --max-tokens 6000 | tee artifacts/port/CP09/browser/market-liquidity.txt
bsk --scope eros-cp09 sync --session lkbt --max-tokens 6000 | tee artifacts/port/CP09/browser/market-liquidity-settled.txt
bsk --scope eros-cp09 sync --session lkbt --max-tokens 6000 | tee artifacts/port/CP09/browser/docs.txt
bsk --scope eros-cp09 sync --session lkbt --max-tokens 6000 | tee artifacts/port/CP09/browser/resolution.txt
bsk --scope eros-cp09 sync --session lkbt --max-tokens 5000 | tee artifacts/port/CP09/browser/portfolio.txt
```

Exact console and network commands, exit0. Console cursors preserve all newly observed entries; the network result itself was marked truncated and is supplemental only.

```sh
bsk --scope eros-cp09 console --session lkbt --limit 100 --json | tee artifacts/port/CP09/browser/home-console.json
bsk --scope eros-cp09 console --session lkbt --since 3 --limit 100 --json | tee artifacts/port/CP09/browser/markets-console.json
bsk --scope eros-cp09 console --session lkbt --since 9 --limit 100 --json | tee artifacts/port/CP09/browser/market-console.json
bsk --scope eros-cp09 console --session lkbt --since 11 --limit 100 --json | tee artifacts/port/CP09/browser/docs-console.json
bsk --scope eros-cp09 console --session lkbt --since 21 --limit 100 --json | tee artifacts/port/CP09/browser/resolution-console.json
bsk --scope eros-cp09 console --session lkbt --since 22 --limit 100 --json | tee artifacts/port/CP09/browser/portfolio-console.json
bsk --scope eros-cp09 network --session lkbt --limit 200 --json | tee artifacts/port/CP09/browser/network.json
```

Exact screenshot commands, exit0; all paths were then opened with `view_image`:

```sh
bsk --scope eros-cp09 screenshot --session lkbt --out /Users/phantomxsd/erosmarkets/artifacts/port/CP09/browser/home.png --json
bsk --scope eros-cp09 screenshot --session lkbt --out /Users/phantomxsd/erosmarkets/artifacts/port/CP09/browser/markets-viewport.png --json
bsk --scope eros-cp09 screenshot --session lkbt --out /Users/phantomxsd/erosmarkets/artifacts/port/CP09/browser/market-terminal.png --json
bsk --scope eros-cp09 screenshot --session lkbt --out /Users/phantomxsd/erosmarkets/artifacts/port/CP09/browser/market-reserve.png --json
bsk --scope eros-cp09 screenshot --session lkbt --out /Users/phantomxsd/erosmarkets/artifacts/port/CP09/browser/docs.png --json
bsk --scope eros-cp09 screenshot --session lkbt --out /Users/phantomxsd/erosmarkets/artifacts/port/CP09/browser/resolution.png --json
bsk --scope eros-cp09 screenshot --session lkbt --out /Users/phantomxsd/erosmarkets/artifacts/port/CP09/browser/portfolio.png --json
```

Exact bounded-retry browser commands after the server restart, exit0. A stale-document refusal and missing-observation refusal preceded the successful sync and explicit observed navigation below; neither performed navigation or was treated as success.

```sh
bsk --scope eros-cp09 sync --session lkbt --max-tokens 1500
bsk --scope eros-cp09 sync --session lkbt --max-tokens 1200 --json > artifacts/port/CP09/browser/retry-sync.json
bsk --scope eros-cp09 navigate http://127.0.0.1:33109/m/0x0ff5EAE643CB7E303f1726A92C03686674D445C0 --session lkbt --context ab242fb3-9306-4e41-b1c6-c3ef7aeccc2f --observation cdaf053a-4713-40d8-b36e-f2d2c62ef2d2 | tee artifacts/port/CP09/browser/market-retry-navigation.txt
bsk --scope eros-cp09 sync --session lkbt --max-tokens 6000 | tee artifacts/port/CP09/browser/market-public-rpc.txt
bsk --scope eros-cp09 screenshot --session lkbt --out /Users/phantomxsd/erosmarkets/artifacts/port/CP09/browser/market-public-rpc.png --json
bsk --scope eros-cp09 console --session lkbt --since 23 --limit 100 --json | tee artifacts/port/CP09/browser/public-rpc-console.json
bsk --scope eros-cp09 sync --session lkbt --max-tokens 4500 | tee artifacts/port/CP09/browser/market-public-rpc-final.txt
bsk --scope eros-cp09 close --session lkbt | tee artifacts/port/CP09/browser/close-connected.txt
```

## Final integration review

The supplied follow-up RPC endpoints were Solana endpoints; they cannot serve Monad testnet (chain ID 10143) history or reserve calls. They were not used, saved in repository files or included in this receipt. R12 remains **unverified**, with the fresh failures above recorded separately from the historical CP08 HTTP 429 limitation. No further CP09 owner decision on economics, bounds or trust policy is outstanding; the pre-existing SD-04 production upgrade-policy decision remains assigned to CP14/CP15.

The lead ran the root R14 command again after the mapping/delta documentation edits: `python3 solana/scripts/check_mapping.py && python3 -m unittest solana/scripts/test_check_mapping.py solana/scripts/test_check_deltas.py && python3 solana/scripts/check_deltas.py` → **0**, 1,145 mapped items / 38 contracts / 9 guard tests / 44 deltas / 106 named checks / 104 present / 2 future (SD-18 CP11 and SD-31 CP14). The CI YAML parsed with the pinned Prettier package; no hosted CI run is claimed because no push was authorized.

All five CP09 implementation tasks are done: four generated clients and hashes, both chain adapters, additive SDK/CLI support, the real local manifest generator/verifier, and program-scoped error mapping. CP09's final status is **unverified solely for R12 Journey A**. Browser wallet/lifecycle journeys remain unverified (no wallet); frontend/service migration, indexer implementation, deferred spot placement/cancellation and public deployment remain in their assigned later checkpoints.

Final source review preserves the existing EVM ABI files, EVM public manifest, canonical Anchor IDLs, all on-chain program/crate sources and the approved OpenBook pin. Generated sources and hashes are present as intended uncommitted files; no build binaries or test keypairs are included. Task-owned validators, browser session and frontend server are stopped; shared browser/daemon and unrelated infrastructure are unchanged. No commit, push or public deployment was performed.

Final root checks after the documentation update: `git diff --check` → **0**; `git diff --name-only -- contracts oracle/src solana/programs solana/crates frontend/src/abi oracle/abi frontend/src/config/public-manifest.json solana/idl solana/tests/fixtures/openbook-pin.json` → **0**, no paths; the root R14 command above → **0** again, including **9/9** guard tests and the same two future checks. `git log -3 --oneline` still lists `f77c47b`, `174c797`, `7c7c7d6` in order. Final working tree: **30 modified tracked paths and 433 new paths, including 382 generated TypeScript files**, all for CP09; branch `port/solana` remains ahead of origin by **one existing commit**. The intended-file scan found no build binaries, keypair files, dependency/cache directories or supplied credential-bearing RPC endpoints.

## Deep-audit fix pass (2026-12-02, Claude lead + agents A–F)

The counts below supersede the earlier receipt where they differ. All runs were local (Apple Silicon), in the uncommitted working tree on top of `6ba7f19`.
- **Clients:** `npm test --prefix solana/clients` passes **2/2**. The manifest helper is now `test/manifest-roundtrip.ts`, so it is no longer counted as a test. The `idl hash` codegen row was removed because it overlapped `modified`.
- **Live CP09 runner:**
  - `npm test --prefix packages/chain` → 0 (159 s), outer **2/2** (Solana 154.6 s, Anvil 3.5 s), nested **23/23**.
  - The tamper table adds trust-pin rows (pinned ELF hash ≠ deployed, pinned length with a non-zero ELF tail, pinned upgrade authority ≠ chain), `security authority`, `verification after current slot` and `manifest_operational_snapshot_is_not_compared` (SD-42).
  - The CLI refuses a non-canonical oracle id with `MANIFEST_PROGRAM_ID_MISMATCH:oracle`.
  - The frontend real-manifest verifier test and the direct re-verify were removed as overlap (B5).
  - The generated manifest goes to `artifacts/port/CP09/` (ignored).
- **Exact workflow counts (hand-derived, asserted):** Solana 8 tx / 33 decoded / 28 subscribed; EVM 7 / 22 / 25. The empty-vault withdraw refusal is exactly engine `Arith` 6068 (from the IDL). After the reviewed NO halt, `readSolanaSettlement` is `HALTED_AWAITING_OUTCOME`. A view read through a `createNoopSigner` adapter equals the trader's.
- **`packages/chain/test/events.test.ts`:** **1/1** (4-row event-CPI extraction table).
- **Other suites:** frontend **160/160** (transaction-errors now a 7-test name table), oracle-sdk **72** (the indexer client test was deleted per the owner's E3 decision; the bond re-export check was removed), oracle-cli **39** (CP07 loop reduced to one panel and the observation vector), feedspec **163**, risk-sdk 6 + 1.
- **Intermittent, open:** the EVM Anvil journey failed twice in a row early in F's run. `allocate` reverted `BadState()` (0x8523b62a). It then passed on the final full rerun. The cause is not established. A plausible cause, unproven: the journey's +310 s `evm_setNextBlockTimestamp` jump lands past the market's `epoch.end`, and `_live()` then reverts `BadState`. This would be wall-clock dependent.
