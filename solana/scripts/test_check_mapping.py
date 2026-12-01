#!/usr/bin/env python3
"""Workflow tests for the CP01 mapping guard: it must catch each way behaviour can be dropped.

Each test starts from the real ABIs and a freshly generated MAPPING.md in a temp dir, then breaks
one thing the way a later checkpoint could, and expects check_mapping to fail for that reason.
    python3 -m unittest solana/scripts/test_check_mapping.py
"""
from __future__ import annotations

import contextlib
import io
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import check_mapping  # noqa: E402
import gen_mapping as g  # noqa: E402


class MappingGuardWorkflow(unittest.TestCase):
    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory()
        self.target = Path(self._tmp.name) / "MAPPING.md"
        self._orig = (g.TARGET, dict(g.MUTATING), dict(g.KEYED_READS), g.OVERVIEW)
        g.TARGET = self.target
        self.target.write_text(g.render())

    def tearDown(self):
        g.TARGET, mutating, keyed, g.OVERVIEW = self._orig
        g.MUTATING.clear(); g.MUTATING.update(mutating)
        g.KEYED_READS.clear(); g.KEYED_READS.update(keyed)
        self._tmp.cleanup()

    def run_check(self) -> tuple[int, str]:
        out = io.StringIO()
        with contextlib.redirect_stdout(out):
            code = check_mapping.main()
        return code, out.getvalue()

    def test_fresh_generation_passes(self):
        code, out = self.run_check()
        self.assertEqual(code, 0, out)

    def test_dropping_a_documented_instruction_is_caught(self):
        text = self.target.read_text()
        row = next(l for l in text.splitlines() if l.startswith("| `fn BookRiskEngine.placeOrder`"))
        self.target.write_text(text.replace(row + "\n", ""))
        code, out = self.run_check()
        self.assertEqual(code, 1)
        self.assertIn("not in MAPPING.md: fn BookRiskEngine.placeOrder", out)

    def test_removing_a_state_changing_rule_is_caught_even_if_the_doc_is_unchanged(self):
        del g.MUTATING[("ResolutionOracle", "onReport")]
        code, out = self.run_check()
        self.assertEqual(code, 1)
        self.assertIn("state-changing ResolutionOracle.onReport has no MUTATING rule", out)

    def test_argument_taking_view_without_rule_is_caught(self):
        del g.KEYED_READS[("MarketRegistry", "globalsAt")]
        code, out = self.run_check()
        self.assertEqual(code, 1)
        self.assertIn("MarketRegistry.globalsAt", out)

    def test_editing_rules_or_overview_without_regenerating_is_stale(self):
        overview = Path(self._tmp.name) / "overview.md"
        overview.write_text(self._orig[3].read_text() + "\nA new paragraph.\n")
        g.OVERVIEW = overview
        code, out = self.run_check()
        self.assertEqual(code, 1)
        self.assertIn("MAPPING.md is stale", out)

    def test_row_for_a_removed_evm_function_is_caught(self):
        self.target.write_text(self.target.read_text() + "| `fn BookRiskEngine.removedThing` x | y | z | |\n")
        code, out = self.run_check()
        self.assertEqual(code, 1)
        self.assertIn("not in any ABI (removed?): fn BookRiskEngine.removedThing", out)


if __name__ == "__main__":
    unittest.main()
