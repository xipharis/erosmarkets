#!/usr/bin/env bash
# Replay the CP08 lifecycle's real instructions on an isolated Agave validator.
set -euo pipefail
cd "$(dirname "$0")/.."
python3 - <<'PY'
import hashlib, json
from pathlib import Path
pin = json.loads(Path('tests/fixtures/openbook-pin.json').read_text())
binary = Path('tests/fixtures/openbook_v2.so')
digest = hashlib.sha256(binary.read_bytes()).hexdigest()
assert any(p['sha256'] == digest and p['bytes'] == binary.stat().st_size for p in pin['executables'].values()), 'fetch_dex.sh: pinned DEX required'
sources = [p for root in ('programs', 'crates') for p in Path(root).rglob('*.rs')]
for name in ('eros_native', 'eros_engine', 'eros_oracle', 'eros_venue'):
    artifact = Path('target/deploy') / (name + '.so')
    assert artifact.exists(), f'anchor build: missing {artifact}'
    assert artifact.stat().st_mtime >= max(p.stat().st_mtime for p in sources), f'anchor build: stale {artifact}'
PY
EROS_NATIVE_VALIDATOR=1 cargo test --locked -p eros-native-tests --test native_lifecycle \
  native_lifecycle_yes_and_invalid -- --exact --nocapture
