"""The delta guard follows checkpoint completion and explicit owner-approval requests."""
from __future__ import annotations

import contextlib
import io
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parent))
import check_deltas as guard


class DeltaGuardWorkflow(unittest.TestCase):
    def test_headings_require_unique_numeric_and_suffix_order(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            delta, status = root / "deltas.md", root / "status.md"
            status.write_text("## Checkpoints\n| CP15 | Cutover | CP14 | not_started | | |\n")
            with patch.multiple(guard, DELTAS=delta, STATUS=status, CITING=[], SEARCH_ROOT=root):
                for headings, code in [
                    (["SD-02", "SD-03", "SD-03a", "SD-03b", "SD-04", "SD-10"], 0),
                    (["SD-10", "SD-02"], 1),
                    (["SD-03", "SD-03b", "SD-03a"], 1),
                    (["SD-03", "SD-03"], 1),
                ]:
                    with self.subTest(headings=headings):
                        delta.write_text("".join(
                            f"### {sd} · Example\n- **Tests:** `workflow` (CP15).\n"
                            "- **Approval:** no. **Status:** proposed.\n" for sd in headings
                        ))
                        with contextlib.redirect_stdout(io.StringIO()) as output:
                            self.assertEqual(guard.main([]), code)
                        if code:
                            self.assertIn("unique and in numeric/suffix order", output.getvalue())

    def test_pending_test_becomes_required_when_its_checkpoint_is_done(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            delta, status = root / "deltas.md", root / "status.md"
            delta.write_text("### SD-01 · Example\n- **Tests:** `workflow` (CP06: covers the bound).\n"
                             "- **Approval:** no. **Status:** proposed.\n")
            with patch.multiple(guard, DELTAS=delta, STATUS=status, CITING=[], SEARCH_ROOT=root):
                for checkpoint, code in [("in_progress", 0), ("done", 1)]:
                    status.write_text(f"## Checkpoints\n| CP06 | Tests | CP05 | {checkpoint} | | |\n"
                                      "## Open human inputs\n| CP06 | A decision | done |\n")
                    with contextlib.redirect_stdout(io.StringIO()) as output:
                        self.assertEqual(guard.main([]), code)
                    if code:
                        self.assertIn("owner CP06 is done", output.getvalue())
                # A helper a test calls is not the named test.
                (root / "workflow.rs").write_text("fn workflow() {}\n")
                with contextlib.redirect_stdout(io.StringIO()):
                    self.assertEqual(guard.main([]), 1)
                (root / "workflow.rs").write_text("#[test]\nfn workflow() {}\n")
                with contextlib.redirect_stdout(io.StringIO()):
                    self.assertEqual(guard.main([]), 0)

    def test_needed_approval_is_reported_even_with_proposed_status(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            delta, status = root / "deltas.md", root / "status.md"
            delta.write_text("### SD-01 · Example\n- **Tests:** `workflow` (CP15).\n"
                             "- **Approval:** **needed** for the bound. **Status:** proposed.\n")
            status.write_text("## Checkpoints\n| CP15 | Cutover | CP14 | not_started | | |\n")
            with patch.multiple(guard, DELTAS=delta, STATUS=status, CITING=[], SEARCH_ROOT=root):
                with contextlib.redirect_stdout(io.StringIO()) as output:
                    self.assertEqual(guard.main([]), 0)
                self.assertIn("awaiting owner approval: SD-01", output.getvalue())
                with contextlib.redirect_stdout(io.StringIO()):
                    self.assertEqual(guard.main(["--strict"]), 1)


if __name__ == "__main__":
    unittest.main()
