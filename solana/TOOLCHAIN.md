# Pinned toolchain (CP00)

Exact versions only. Each was checked on 2026-11-29 against the source listed. Change a pin only in its own commit, with the reason and a full standing-suite run.

## Solana / Rust

| Tool | Pin | Source (checked 2026-11-29) | Notes |
|---|---|---|---|
| Anchor CLI, `anchor-lang`, `anchor-spl` | **1.2.2** | GitHub release `otter-sec/anchor` v1.2.2 (2026-10-28); crates.io `anchor-lang` 1.2.2 | Latest stable. Anchor moved from `solana-foundation` to `otter-sec` stewardship; both repos show the same tags. 2.0 is still a release candidate (`next` = 2.0.0-rc.4) and is not used. |
| Agave / Solana CLI | **4.1.2** | GitHub release `anza-xyz/agave` v4.1.2 (2026-07-10); recommended by the Anchor 1.2.2 release notes | Pinned as a **tested pair** with Anchor 1.2.2. The newest stable Agave is 4.4.2 (2026-11-27), but Anchor 1.2.2 recommends 4.1.2. Re-evaluate only alongside an Anchor upgrade. |
| Solana platform-tools | **v1.57** | Anchor 1.2.2 release notes | Comes with Agave 4.1.2 (`cargo build-sbf`). SBPF architecture **v3**. |
| Host Rust | **1.96.0** | Installed toolchain (rustc 1.96.0, 2026-05-25) | Used for the pure crates, tests and clippy (`rust-toolchain.toml`). On-chain builds use the platform-tools Rust, **1.95.0** (`1.95.0-sbpf-solana-v1.57`), so the workspace `rust-version` (minimum supported Rust) is 1.95.0. Code must compile on both. |
| `cargo-build-sbf` | 4.1.0 | Ships with Agave 4.1.2 | First use downloads platform-tools (~431 MB) into `~/.cache/solana/v1.57`. If that download or unpack is interrupted, the AVM `anchor` wrapper fails with "Failed to link Rust toolchain"; repair with `cargo-build-sbf --install-only --tools-version v1.57 --force-tools-install`. |
| LiteSVM | **0.15.2**, with its Agave crates pinned `=4.1.2` (`tests/math-bench/Cargo.toml`) | crates.io; 0.15.2 is the release built on Agave `^4.1.1` | Chosen in CP02 so CU is measured on the **pinned** runtime. 0.16–0.18 build on Agave 4.2–4.3, and 0.18.2 also needs host rustc 1.97.1. Re-evaluate together with an Agave pin change. |
| `ethnum` | **1.5.3** (`default-features = false`) | crates.io (2026-04-20) | CP02: 256-bit `I256`/`U256` for every kernel value. `no_std`, no dependencies. |
| `ruint` | **1.21.1** (`default-features = false`) | crates.io (2026-10-23) | CP02: 512-bit fallback for full-precision `mul_div`, `mul_div_up` and `mul_mod` only when `x·y` overflows 256 bits. Builds for SBF. |
| `bytemuck` | 1.25.2 *(added in CP03)* | crates.io (2026-07-19) | |
| `proptest` | **1.12.0** (dev only) | crates.io (2026-10-10) | CP02 property tests, fixed seed `0x4552_4f53`. |
| `wasm-bindgen` crate + `wasm-bindgen-cli` | **0.2.130** (both; they must be equal) | crates.io (2026-10-30) | CP02 preview package (`crates/eros-math-wasm`, `clients/preview-math`). Local: `cargo install wasm-bindgen-cli --version =0.2.130 --locked`; CI uses the prebuilt binary. Target `wasm32-unknown-unknown` on the host toolchain. |
| `serde_json` | **1.0.154** (dev only) | crates.io (2026-10-11) | CP02 vector loading in tests. |

## JavaScript / TypeScript

| Tool | Pin | Source | Notes |
|---|---|---|---|
| `@solana/kit` | 8.6.0 *(added in CP09)* | GitHub release `anza-xyz/kit` v8.6.0 (2026-10-28); npm `latest` | |
| `@anchor-lang/core` | 1.2.2 *(added in CP09)* | npm `latest` | The TS client for Anchor 1.x (renamed from `@coral-xyz/anchor`). |
| Privy Solana SDK | **`@privy-io/react-auth` 3.47.0**, imported from its `@privy-io/react-auth/solana` subpath *(used from CP12)* | npm registry, checked 2026-11-30: there is no separate `@privy-io/solana` package (404); `@privy-io/react-auth` 3.47.0 (published 2026-10-02) exports `./solana` and lists `@solana/kit >=3.0.3`, `@solana-program/system >=0.8.0`, `@solana-program/token >=0.6.0` and `@solana-program/memo >=0.8.0` as peers. npm `latest` is 3.52.1 (2026-11-24). | One package serves both chains, so the pin is the frontend's existing exact pin (`frontend/package.json`) and the EVM path is unchanged. Moving to 3.52.1 is its own commit with an R4 and R12 run. |
| Codama | `codama` 1.11.0, `@codama/renderers-js` 2.9.1 *(added in CP09)* | npm `latest` dist-tags | 2.0 is a release candidate and is not used. |
| Node | unchanged: frontend `engines >=22`, Docker `node:24.21.0` | existing repo pins | Local machine: v25.9.0. |
| Bun | 1.3.13 | existing Dockerfile pin; matches local | |
| CP11 indexer (`solana/indexer`) | Node 24.21.0 (`node:sqlite`, as `packages/solana-tx`), `graphql` 16.11.0 (the `oracle/indexer` pin), `pg` 8.23.1 and `@types/pg` 8.23.1 *(added in CP11)*, `tsx` 4.23.15 / `typescript` 5.9.3 / `@types/node` 24.19.1 (existing pins) | npm `latest` for `pg` (published 2026-09-30) | SQLite locally, Postgres when hosted; serves the unchanged schema's Hasura query surface. |

## Existing EVM tools (unchanged; needed for R1, R2 and the CP06 parity harness)

CP09 uses Kit **8.6.0**, Codama **1.11.0**, JS renderer **2.9.1**, and the compatible Anchor-IDL converter `@codama/nodes-from-anchor` **1.5.6**. `@anchor-lang/core` is unnecessary and is not installed. Direct codegen formatting is pinned to Prettier **3.10.1**. Official Kit-compatible clients are `@solana-program/compute-budget` **0.20.0**, `token` **0.18.0**, `loader-v3` **0.8.0**, and `address-lookup-table` **0.16.0**. TypeScript **5.9.3**, Node types **24.19.1**, Zod **4.6.5** and existing tsx **4.23.15** are pinned in package manifests/locks. No Rust, Anchor, Agave or OpenBook pin changed. The frontend explicitly pins Kit **8.6.0** to satisfy official program-client peers under its existing `legacy-peer-deps` configuration; Privy remains **3.47.0**. Build local client/chain packages before npm packs them for frontend installation (`files: ["dist"]`).

| Tool | Repo pin | Local machine on 2026-11-29 | Effect |
|---|---|---|---|
| Foundry | **1.8.3** (README, Dockerfile) | 1.8.3 (upgraded from 1.5.1 on 2026-11-29) | On 1.5.1, `forge build --sizes` applied the 24 KiB EIP-170 limit and 8 `BookGasTest` tests failed on an unknown cheatcode. On 1.8.3, run the engine tests with `FOUNDRY_PROFILE=ci` (see `docs_port/TESTING.md` R1). |
| Python | 3 (standard library only for the reference) | 3.15.2 | `reference/tests/audit` also needs `numpy` for `verify_spec_vectors.py`. |

## Installing (a human runs these; the agent's sandbox may block installers)

```sh
# Agave 4.1.2 (does not edit your shell profile; add the bin dir to PATH yourself)
# Passing any argument replaces the script's default "v4.1.2" argument, so name the release explicitly.
sh -c "$(curl -sSfL https://release.anza.xyz/v4.1.2/install)" -- --no-modify-path v4.1.2   # or download the script, read it, then run it
export PATH="$HOME/.local/share/solana/install/active_release/bin:$PATH"

# Anchor 1.2.2 via AVM
cargo install --git https://github.com/otter-sec/anchor --tag v1.2.2 avm --locked
avm install 1.2.2 && avm use 1.2.2

# Foundry to the repo's pin
foundryup -i 1.8.3
```
