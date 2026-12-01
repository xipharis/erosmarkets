# CP00: Ground rules and toolchain

## Goal
Set up a safe place for the port to happen: a branch, a Solana workspace next to the untouched EVM code, a pinned toolchain, a new `CLAUDE.md`, and a baseline run of the standing suite. This proves the EVM product works before anything changes.

## Prerequisites
None. This is the first checkpoint.

## Inputs
- `docs_port/README.md`, `docs_port/TESTING.md`
- `README.md` (current prerequisites: Foundry 1.8.3, Python 3, Node 22)
- `contracts/foundry.toml`, `oracle/foundry.toml`, `.gitmodules`, `Dockerfile`, `render.yaml`
- `docs/spec/risk_spec.md` §1–5 and §10 (required reading)

## Tasks
1. Create branch `port/solana` from `main` and push it.
2. Look up the current stable versions of: Rust (with the matching `cargo-build-sbf`), the Agave/Solana CLI, Anchor, LiteSVM (or Mollusk), Codama, `@solana/kit`, Privy's Solana SDK, Node and Bun. Pin **exact** versions in `solana/rust-toolchain.toml`, `solana/Anchor.toml`, `solana/Cargo.toml` (`[workspace.dependencies]` with `=x.y.z`) and `solana/TOOLCHAIN.md`. Write down the source and date of each version you pinned.
3. Create the workspace skeleton (compiles, with no logic yet):
   ```
   solana/
     Cargo.toml  Anchor.toml  rust-toolchain.toml  TOOLCHAIN.md
     crates/eros-math/     # pure no_std math kernel (CP02)
     crates/eros-book/     # pure CLOB (CP03)
     crates/eros-risk/     # pure risk/clearing state machine (CP04)
     programs/eros-engine/ # Anchor: market engine (CP05)
     programs/eros-oracle/ # Anchor: registry, resolution, bonds, router (CP07)
     programs/eros-venue/  # Anchor: optimistic assertion venue (CP07)
     programs/eros-native/ # Anchor: outcome vault + DEX bridge (CP08)
     tests/                # program-level test crates (CP06+)
     clients/              # generated TS clients (CP09)
     scripts/              # parity.sh, local_stack.py, deploy scripts
   ```
4. Write a new root `CLAUDE.md` for the port. It should cover: the decisions in `docs_port/README.md`, the global rules, the turn protocol, the "never touch the EVM path before CP15" rule, the math/units rules from `docs/spec/risk_spec.md`, and the honesty rules. Commit it as its own commit.
5. Add CI (`.github/workflows/solana-port.yml`). It runs R1–R4 now and is set up so later rows can be added: build the Solana workspace, run `cargo test`, `cargo clippy -D warnings` and `cargo fmt --check`.
6. Run the standing suite R1–R4 and R12 Journey A against the current EVM testnet frontend, and record the **baseline** results. Any failure that already exists before the port goes into `STATUS.md` as pre-existing. Don't fix it silently.

## Deliverables
`port/solana` branch · `solana/` skeleton · `solana/TOOLCHAIN.md` · new `CLAUDE.md` · CI workflow · baseline turn-log entry with browser screenshots in `artifacts/port/CP00/browser/`.

## Workflow tests
- **Toolchain reproducibility:** build the empty workspace twice from a clean clone (`git clone --recurse-submodules`, then `anchor build`). The program `.so` hashes must match, which proves later verifiable builds are possible.
- **Baseline product check:** browser Journey A on the live EVM frontend, with screenshots saved.

## Exit criteria
- `cd solana && anchor build && cargo test --workspace` → 0 (empty crates)
- R1–R4 → recorded exit codes (0, or documented pre-existing failures)
- R12 Journey A → screenshots saved; console has no errors
- CI is green on `port/solana`

## Don't-break rules
No file outside `solana/`, `docs_port/`, `.github/workflows/solana-port.yml`, `artifacts/port/` and the new `CLAUDE.md` changes.

## Human inputs needed
Confirm the pinned versions if a tool has no clear stable release. List the remaining open inputs from `STATUS.md`.

## Risks / notes
Anchor and Agave versions must be compatible with each other. Pin them as a tested pair, not two independent "latests".
