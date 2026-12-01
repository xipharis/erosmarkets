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
| LiteSVM | 0.18.2 *(tentative)* | GitHub release `LiteSVM/litesvm` v0.18.2 (2026-11-04) | Compatibility with Agave 4.1.2 / Anchor 1.2.2 crates is checked in CP05 before it is added to the workspace. |
| `bytemuck` | 1.25.2 *(added in CP03)* | crates.io (2026-07-19) | |
| `proptest` | 1.12.0 *(added in CP02)* | crates.io (2026-10-10) | |
| 256-bit integer crate | *chosen in CP02* | | `ruint` or `ethnum`; see CP02 task 1. |

## JavaScript / TypeScript

| Tool | Pin | Source | Notes |
|---|---|---|---|
| `@solana/kit` | 8.6.0 *(added in CP09)* | GitHub release `anza-xyz/kit` v8.6.0 (2026-10-28); npm `latest` | |
| `@anchor-lang/core` | 1.2.2 *(added in CP09)* | npm `latest` | The TS client for Anchor 1.x (renamed from `@coral-xyz/anchor`). |
| Codama | `codama` 1.11.0, `@codama/renderers-js` 2.9.1 *(added in CP09)* | npm `latest` dist-tags | 2.0 is a release candidate and is not used. |
| Node | unchanged: frontend `engines >=22`, Docker `node:24.21.0` | existing repo pins | Local machine: v25.9.0. |
| Bun | 1.3.13 | existing Dockerfile pin; matches local | |

## Existing EVM tools (unchanged; needed for R1, R2 and the CP06 parity harness)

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
