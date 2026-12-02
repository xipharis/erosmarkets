#!/usr/bin/env bash
# Read-only devnet fixture fetch. The program id is copied from the pinned upstream IDL/layout.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
read -r dex_id dex_sha < <(python3 - "$root/tests/fixtures/openbook-pin.json" <<'PY'
import json, sys
p = json.load(open(sys.argv[1]))
print(p['program_id'], p['sha256'])
PY
)
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
# Agave requires a configured signer even for program dump. This ephemeral key spends nothing.
solana-keygen new --no-bip39-passphrase --silent --outfile "$tmp/readonly.json" >/dev/null
solana program dump -u devnet "$dex_id" "$tmp/openbook_v2.so" --keypair "$tmp/readonly.json"
python3 - "$tmp/openbook_v2.so" "$dex_sha" <<'PY'
import hashlib, pathlib, sys
actual = hashlib.sha256(pathlib.Path(sys.argv[1]).read_bytes()).hexdigest()
if actual != sys.argv[2]:
    raise SystemExit(f'DEX binary hash mismatch: {actual}; expected {sys.argv[2]}')
print(f'OpenBook v2 SHA-256 verified: {actual}')
PY
mv "$tmp/openbook_v2.so" "$root/tests/fixtures/openbook_v2.so"
