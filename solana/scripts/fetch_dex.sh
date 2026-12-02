#!/usr/bin/env bash
# Build the pinned official OpenBook source locally; no public deployment or spending.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd -P)"
read -r dex_sha dex_bytes source_repo source_commit source_ref tools_version host_toolchain < <(python3 - "$root/tests/fixtures/openbook-pin.json" <<'PY'
import json, platform, sys
p = json.load(open(sys.argv[1]))
host = sys.platform + '-' + platform.machine()
artifact = p['executables'].get(host)
if artifact is None:
    raise SystemExit(f'Unpinned OpenBook build host: {host}')
print(artifact['sha256'], artifact['bytes'], *(p[k] for k in ('source_repository', 'source_commit', 'source_ref', 'platform_tools', 'host_toolchain')))
PY
)
fixture="$root/tests/fixtures/openbook_v2.so"
if python3 - "$fixture" "$dex_sha" "$dex_bytes" <<'PY'
import hashlib, pathlib, sys
p = pathlib.Path(sys.argv[1])
sys.exit(0 if p.exists() and p.stat().st_size == int(sys.argv[3]) and hashlib.sha256(p.read_bytes()).hexdigest() == sys.argv[2] else 1)
PY
then
  echo "OpenBook source-build SHA-256 verified: $dex_sha"
  exit 0
fi
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
git init -q "$work/source"
git -C "$work/source" fetch -q --depth 1 "$source_repo" "$source_commit"
git -C "$work/source" checkout -q --detach FETCH_HEAD
(
  cd "$work/source"
  export CARGO_TARGET_DIR="$work/target" CARGO_REGISTRIES_CRATES_IO_PROTOCOL=sparse
  export RUSTUP_TOOLCHAIN="$host_toolchain" GITHUB_SHA="$source_commit" GITHUB_REF_NAME="$source_ref"
  export RUSTFLAGS="--remap-path-prefix=$(pwd -P)=/openbook-v2 --remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=/cargo"
  cargo-build-sbf --install-only --tools-version "$tools_version"
  tools_bin="$HOME/.cache/solana/$tools_version/platform-tools/rust/bin"
  export PATH="$tools_bin:$PATH" RUSTC="$tools_bin/rustc"
  # Use the pinned compiler directly, preserving the workspace's managed Eros toolchain.
  cargo-build-sbf --no-rustup-override --tools-version "$tools_version" --manifest-path programs/openbook-v2/Cargo.toml \
    --sbf-out-dir "$work/deploy" --features enable-gpl -- --locked 2>&1 | tee "$work/build.log"
)
python3 - "$work" "$root/tests/fixtures/openbook-pin.json" "$dex_sha" "$dex_bytes" <<'PY'
import hashlib, json, pathlib, sys
work, pin = pathlib.Path(sys.argv[1]), json.load(open(sys.argv[2]))
for file, expected in [('source/Cargo.lock', pin['cargo_lock_sha256']),
                       ('source/idl/openbook_v2.json', pin['idl_sha256']),
                       ('deploy/openbook_v2.so', sys.argv[3])]:
    data = (work / file).read_bytes()
    if file.endswith('.json'):  # Same canonical JSON as the SDK IDL check.
        data = (json.dumps(json.loads(data), indent=2, ensure_ascii=False) + '\n').encode()
    actual = hashlib.sha256(data).hexdigest()
    assert actual == expected, f'OpenBook {file} hash mismatch: {actual}; expected {expected}'
log = (work / 'build.log').read_text()
assert not any(s in log for s in ('overflows the maximum allowed frame space', 'overwrites values in the frame', 'Stack offset of')), 'OpenBook SBF frame overflow'
assert (work / 'deploy/openbook_v2.so').stat().st_size == int(sys.argv[4])
print(f"OpenBook source, locked dependencies, IDL and executable verified: {sys.argv[3]}")
PY
mv "$work/deploy/openbook_v2.so" "$fixture"
