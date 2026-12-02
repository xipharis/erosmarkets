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
| R1 | EVM engine (untouched) | `cd contracts && forge build --sizes && FOUNDRY_PROFILE=ci FOUNDRY_FUZZ_RUNS=256 FOUNDRY_INVARIANT_RUNS=16 FOUNDRY_INVARIANT_DEPTH=32 forge test` on Foundry 1.8.3. The `ci` profile lifts the harness code-size limit, and the env vars give CI-sized fuzzing (~15 s locally for 930 tests). The **deep** run (plain `FOUNDRY_PROFILE=ci forge test`: 10k fuzz runs, ~6 min locally, much longer on GitHub) is in `.github/workflows/evm-deep.yml`. Until the port merges to `main`, GitHub runs it only when an `evm-deep-*` tag is pushed, which happens only on the owner's say-so, so in practice it is manual: run it by hand at CP06 and CP15 and record the command and exit code in the turn log. | CP00 |
| R2 | EVM oracle (untouched) | `cd oracle && forge build && forge test`. The full build is needed because the UMA sandbox artifacts (`Finder.json` etc.) are only produced by `forge build` and are loaded with `vm.getCode`. | CP00 |
| R3 | Python reference | `python3 -m unittest discover -s reference/tests/a -p 'test_a00[!2].py' && for d in b audit integration; do python3 -m unittest discover -s reference/tests/$d -p 'test_*.py' \|\| exit 1; done`. `test_a002` (the old task-runner tooling, which shells out to forge for every task) runs in `evm-deep.yml`. | CP00 |
| R4 | Frontend unit (EVM path) | `npm test --prefix frontend` and `npm run typecheck --prefix frontend` | CP00 |
| R5 | Rust workspace | `cd solana && cargo-build-sbf --tools-version v1.57 --manifest-path tests/math-bench/Cargo.toml && cargo test --workspace`. The CU benchmark loads the SBF build; it fails loudly if the build is missing. Also scan the SBF build output for "overflows the maximum allowed frame space": `cargo-build-sbf` prints it but exits 0. | CP02 |
| R6 | Reference-vector parity | `python3 solana/scripts/export_math_vectors.py --check && cd solana && cargo test -p eros-math` (reference vectors, directed rounding, domain/bounds, Solidity parity). After `forge build`: `python3 solana/scripts/sample_solidity_kernel.py --check` `python3 solana/scripts/sample_solidity_book.py --check` and `python3 solana/scripts/sample_solidity_engine.py --check` (the Solidity outputs the Rust kernel, book and risk engine are compared against; the engine sessions run only under the generator, which sets `EROS_ENGINE_SAMPLE` and lifts forge's per-test gas and memory caps). | CP02 |
| R6c | Preview package | `sh solana/clients/preview-math/build.sh && npm test --prefix solana/clients/preview-math`: the WASM build of `eros-math` on the same vectors (Python reference, and bit-exact against the Solidity sample). Needs the `wasm32-unknown-unknown` target and `wasm-bindgen-cli` 0.2.130. | CP02 |
| R7 | Program tests + CU snapshot | `cd solana && anchor build -p eros_engine && diff <(python3 -m json.tool target/idl/eros_engine.json) <(python3 -m json.tool idl/eros_engine.json) && cargo test -p eros-engine-tests`. The tests load the SBF build and the committed IDL; `tests/cu.rs` fails on any instruction over the 1.4M limit or more than 5% above `solana/snapshots/engine-cu.json` (`EROS_CU_WRITE=1` rewrites it after a reviewed change). The test `every_instruction_fits_and_matches_the_snapshot` also checks all 55 mapped IDL event variants (SD-18); `every_mapped_event_is_emitted_by_some_workflow` is its helper, not a separate test. CI runs the workflows after its `cargo-build-sbf` step, excluding the snapshot test there so `cu-check.sh` runs it once. It also rebuilds the engine with `--config 'profile.release.package.eros-risk.debug-assertions=true'` and reruns every workflow, including all CU journeys, to check pricing memo invalidation in SBF; with `EROS_MEMO_SBF` set the snapshot test skips only its CU comparison. `EROS_MEMO_SBF` selects that artifact and grants 4× CU for assertion overhead; the normal release suite retains the real CU limit. CI has no Anchor CLI, so the IDL diff is local only. Also `python3 solana/scripts/gen_engine_bindings.py --check` and `python3 -m unittest solana/scripts/test_gen_engine_bindings.py` (the generator refuses an engine error it cannot name). and `bash solana/scripts/cu-check.sh` (CP06: fails above the snapshot + 5%) | CP05 |
| R8 | EVM↔Solana parity harness | `bash solana/scripts/parity.sh` | CP06 |
| R9 | Oracle program tests and CU snapshot | From `solana/`: `anchor build`, `cargo-build-sbf --tools-version v1.57 --manifest-path programs/eros-oracle/Cargo.toml --sbf-out-dir target/deploy-testnet --features testnet`, and `bash scripts/cre/build-forwarder.sh`. Then `cargo test -p eros-oracle-tests`, `cargo test -p eros-oracle-tests --features testnet --test faucet_journey`, `node scripts/oracle_sig_vectors.ts --check`, and `bash scripts/cu-check.sh`. The CU script checks engine, oracle/venue and (from CP08) native snapshots, requires every instruction to be measured and enforces at least 10% headroom below 1.4M CU. Rewrite only the reviewed snapshot using the scoped collector, e.g. `EROS_CU_WRITE=1 python3 scripts/oracle_cu.py --native`; never refresh a frozen baseline as a side effect. Scan all SBF logs for stack-frame overflow. | CP07 |
| R9b | Native markets and DEX | From `solana/`: `bash scripts/fetch_dex.sh`, fresh `anchor build`, `diff <(python3 -m json.tool target/idl/eros_native.json) <(python3 -m json.tool idl/eros_native.json)`, and `cargo test -p eros-native-tests`. From the repository root: `npm run build --prefix packages/pricefeed && node --test packages/pricefeed/dist/test/native-dex.test.js` (the root cwd is required to reproduce CI). The fixture is the SHA-256-pinned official OpenBook source build approved in SD-12: `fetch_dex.sh` verifies source/dependency/IDL/artifact pins for the native build host (`darwin-arm64` or `linux-x86_64`) and uses legacy platform-tools v1.37 directly for OpenBook while preserving the managed Eros v1.57 toolchain. The two host distributions produce distinct reproducible ELFs; fixture readers require one of the recorded exact hash/size pairs. The old devnet dump lacks FillOrKill; a mock does not satisfy this row. Back in `solana/`, `python3 scripts/native_vectors.py --check` validates Python-reference payouts. `python3 scripts/oracle_cu.py --native` checks every native instruction and each new oracle spot CPI path against `snapshots/native-cu.json` at +5%, with ≥10% headroom under 1.4M CU. The same lifecycle must also pass `bash scripts/native-validator.sh`; first install the pinned packages with `npm ci --prefix packages/pricefeed` and `npm ci --prefix frontend` from the repository root, and provide `solana-test-validator` plus `agave-ledger-tool` 4.1.2. The driver uses private ledgers and verified rooted snapshots to advance actual Clock without changing program deadlines. The driver runs the shipped publisher, spot quotes, complete-set arbitrage, crank and keeper against real programs and checks actual `dexTrades` RPC history. It compares the submitted 280-byte packet to Rust on unchanged finalized DEX accounts. The LiteSVM INVALID lifecycle covers the full 24-hour index window at 0.53; the private validator retains the missing-data 0.5 fallback (owner-approved audit scope). The 12-case solvency property includes a real OpenBook place/fill/consume/settle operation, plus fractional-atom bilateral SPL transfers, burns and donations. Shared Rust/TS book vectors, including a nonzero-price packet and out-of-domain depth boundary, live once in `tests/fixtures/openbook-devnet-book.json`. | CP08 |
| R10 | Services unit/integration | the per-service commands listed in CP10 | CP10 |
| R11 | Local end-to-end | `python3 solana/scripts/local_stack.py --scenario all` | CP13 |
| R12 | **Browser check** | the protocol below, **only when a change can affect what the browser shows**: anything under `frontend/`, the SDKs or ABIs/IDLs it imports, the deployment manifest, or the contracts/programs/services/indexer it reads from a running deployment. Checkpoints that only add new code under `solana/` (CP02–CP04, for example) skip it; record the skip and the reason. | CP12 (and any earlier change that touches the frontend's inputs) |
| R14 | Mapping and spec-delta guards | after `forge build` in `contracts/` and `oracle/`: `python3 solana/scripts/check_mapping.py && python3 -m unittest solana/scripts/test_check_mapping.py solana/scripts/test_check_deltas.py && python3 solana/scripts/check_deltas.py` (`--strict` from CP15) | CP01 |

If a row's tool is missing, that row is `unverified`, not passed.

## CP09 reproducible package and live workflows

Use the existing pinned Node **24.21.0**, Bun **1.3.13**, Foundry **1.8.3**, Rust **1.96.0**, Anchor **1.2.2** and Agave **4.1.2**. Build the SBF programs and the approved OpenBook fixture with the R7/R9b commands first. Serialize Cargo/Anchor commands sharing `solana/target`; the TypeScript harness explicitly selects Rust 1.96.0. No public RPC, wallet or deployment is used by these workflows.

From the repository root, prepare local compiled dependencies before npm packs the frontend's file dependencies:

```sh
npm ci --prefix solana/clients
npm run build --prefix solana/clients
npm ci --prefix packages/chain
npm run build --prefix packages/chain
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

The same validator workflow signs observation/panel/reviewed payloads through the SDK, creates and activates a real ALT, refuses an oversized no-ALT packet, and accepts three reviewed signatures with a 256-byte URI. It initializes a linked native vault and extends native ProgramData by the loader's minimum 10,240 bytes to test real padding. Manifest generation and verification run through the shipped CLI and frontend verifier. One compact tamper table covers program ID/hash/authority, PDA, mint decimals, genesis/cluster, verification block/deploy slot, configuration, market binding and replaced/omitted ALTs. `manifest_verifier_rejects_program_hash_mismatch` is included. The CLI reads the resulting on-chain resolution through the SDK.

The workflow writes `frontend/src/config/public-manifest.solana.json` from that actual **localnet** deployment. Its validator is intentionally removed on cleanup; regenerate for a new local deployment. The EVM manifest and ABI files stay unchanged. The manifest CLI is also directly usable:

```sh
node solana/scripts/manifest.ts generate --rpc "$CP09_RPC" --trust "$CP09_TRUST" --selection "$CP09_SELECTION" --artifacts solana/target/deploy --out "$CP09_MANIFEST"
node solana/scripts/manifest.ts verify --rpc "$CP09_RPC" --trust "$CP09_TRUST" --manifest "$CP09_MANIFEST"
```

Trust input contains independently recorded cluster/genesis, canonical program addresses, whole-ELF SHA-256/lengths, upgrade authorities and selected ALT addresses. Selection contains actual market IDs (32-byte hex) and ALT addresses. Do not derive trust pins from the candidate manifest. Generation checks the trusted hashes against local artifacts and executable chain bytes; verification checks the chain directly. `generate.mjs --check` regenerates into a temporary directory and compares exact file sets and contents; its test table proves refusal of modified, missing, unexpected generated files and hash drift. `cargo +1.96.0 test --manifest-path solana/Cargo.toml -p eros-engine-tests --test client_layouts` checks the necessary opaque-layout bridge against canonical Rust definitions. These checks are wired into `solana-port.yml`.

Passing automated workflows does not replace R12.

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
