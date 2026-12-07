"""Phase 1 audit: run the spec's 26 arithmetic checks (docs/spec/verify_spec_vectors.py)."""
import json
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]


class SpecScript(unittest.TestCase):
    def test_verify_spec_vectors_26_checks(self):
        # The script rewrites spec_vector_results.json next to itself, so run a copy.
        with tempfile.TemporaryDirectory() as tmp:
            script = Path(tmp) / "verify_spec_vectors.py"
            shutil.copy(ROOT / "docs/spec/verify_spec_vectors.py", script)
            run = subprocess.run([sys.executable, str(script)], capture_output=True, text=True)
            self.assertEqual(run.returncode, 0, run.stderr)
            out = json.loads((Path(tmp) / "spec_vector_results.json").read_text())
        self.assertEqual(out["status"], "passed")
        self.assertEqual(out["check_count"], 26)
        self.assertTrue(all(c["passed"] for c in out["checks"]))


if __name__ == "__main__":
    unittest.main()
