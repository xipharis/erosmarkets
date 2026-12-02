#!/usr/bin/env bash
# Build the official CRE CLI simulation forwarder from pinned upstream source.
set -euo pipefail
cd "$(dirname "$0")/../.."
out="$PWD/target/deploy"
src="$PWD/target/cre-mock-forwarder"
base=https://raw.githubusercontent.com/smartcontractkit/chainlink-solana/a4c4e8a1be29faf2045bfdbb649587cd62fb6dea/contracts/programs/mock-forwarder
mkdir -p "$src/src" "$out"
for file in Cargo.toml src/lib.rs src/internal.rs; do
  curl -fsSL "$base/$file" -o "$src/$file"
done
# Standalone manifest inherits the upstream workspace lint table.
echo '[workspace]' >> "$src/Cargo.toml"
echo '[workspace.lints]' >> "$src/Cargo.toml"
sed -n 's/^declare_id!("\([^"]*\)");/\1/p' "$src/src/lib.rs" > "$out/mock_forwarder.pubkey"
cp scripts/cre/mock-forwarder.lock "$src/Cargo.lock"
cargo-build-sbf --tools-version v1.57 --arch v3 --manifest-path "$src/Cargo.toml" --sbf-out-dir "$out" -- --locked
