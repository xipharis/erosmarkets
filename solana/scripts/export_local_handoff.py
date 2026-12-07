"""CP13: export the Solana local stack as a handoff archive (port of scripts/integration/export-local-handoff.py).

  python3 solana/scripts/export_local_handoff.py

Writes tmp/solana-local-handoff.zip: the uncommitted tracked changes as a patch, new and changed source files on the
Solana port's allowlist, docs_port/LOCAL_RUNBOOK.md, and the last local run's public results (cp13-result.json and
cp13-audit.json; never keys, journals or ledgers). The path rules (canonical relative paths, no links, no dotenv,
credential, keystore or runtime-journal names) are the EVM exporter's own functions, imported unchanged.
"""
import hashlib
import importlib.util
import json
from pathlib import Path
import subprocess
import zipfile

ROOT = Path(__file__).resolve().parents[2]
_SPEC = importlib.util.spec_from_file_location("evm_handoff", ROOT / "scripts/integration/export-local-handoff.py")
EVM = importlib.util.module_from_spec(_SPEC)
_SPEC.loader.exec_module(EVM)
# The Solana port's source: its tree, the shared packages' Solana paths, the services and the port's records.
EVM.ALLOWED = ("solana/", "packages/solana-tx/", "packages/chain/", "oracle/services/", "oracle/workflows/",
               "frontend/tests/support/", "frontend/scripts/", "docs_port/", ".github/workflows/")
EVM.EXACT = {"CLAUDE.md"}
RESULTS = ("tmp/solana-dev/cp13-result.json", "tmp/solana-dev/cp13-audit.json")


def main():
    def git(*arguments):
        return subprocess.check_output(["git", *arguments], cwd=ROOT)

    tracked = git("diff", "--name-only", "HEAD").decode().splitlines()
    unexpected = [path for path in tracked if not EVM.allowed(path)]
    if unexpected:
        raise SystemExit(f"Review out-of-scope tracked changes before export: {unexpected}")
    additions = [path for path in git("ls-files", "--others", "--exclude-standard").decode().splitlines() if EVM.allowed(path)]
    files = sorted({*additions, *(p for p in tracked if EVM.source_path(p, allow_missing=True).exists()), "docs_port/LOCAL_RUNBOOK.md"})
    sources = {path: EVM.source_path(path).read_bytes() for path in files}
    results = {Path(p).name: EVM.source_path(p).read_bytes() for p in RESULTS if EVM.source_path(p, allow_missing=True).exists()}
    base = git("rev-parse", "HEAD").decode().strip()
    patch = git("diff", "--binary", "HEAD", "--", *tracked) if tracked else b""
    archive = EVM.source_path("tmp/solana-local-handoff.zip", allow_missing=True)
    archive.parent.mkdir(parents=True, exist_ok=True)
    instructions = f"""# Apply the Solana local stack handoff

Base commit: {base}

1. Check out this exact base commit on your own working branch and initialize its submodules.
2. `git apply --check tracked.patch`, then `git apply tracked.patch`.
3. Copy additions/ to the repository root, preserving paths (new and changed source files, byte-exact).
4. Follow docs_port/LOCAL_RUNBOOK.md to install the pinned tools and run `python3 solana/scripts/local_stack.py`.
results/ holds the exporting machine's last run (public results only). Your run creates its own keys, chain and
addresses; never point a manifest from this archive at another machine's validator. The path rules are not a
secret-content audit: review the patch before sharing. This is not a deployment authorization.
"""
    with zipfile.ZipFile(archive, "w", zipfile.ZIP_DEFLATED) as bundle:
        bundle.writestr("tracked.patch", patch)
        bundle.writestr("APPLY.md", instructions)
        bundle.writestr("source-manifest.json", json.dumps({"baseCommit": base, "patchSha256": hashlib.sha256(patch).hexdigest(),
                        "sha256": {path: hashlib.sha256(data).hexdigest() for path, data in sources.items()}}, indent=2) + "\n")
        for path, data in sources.items():
            bundle.writestr("additions/" + path, data)
        for name, data in results.items():
            bundle.writestr("results/" + name, data)
    print(json.dumps({"archive": str(archive), "baseCommit": base, "sourceFiles": len(sources), "results": sorted(results),
                      "secretContentAuditPerformed": False}))


if __name__ == "__main__":
    main()
