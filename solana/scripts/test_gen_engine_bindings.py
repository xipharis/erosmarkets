"""The engine-bindings generator refuses an error variant it cannot name (CP05 review item 7)."""
import importlib.util
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
spec = importlib.util.spec_from_file_location("gen", HERE / "gen_engine_bindings.py")
gen = importlib.util.module_from_spec(spec)
spec.loader.exec_module(gen)


class MissingNames(unittest.TestCase):
    def sources(self):
        return gen.ERROR_RS.read_text(), gen.BOOK_RS.read_text(), gen.math_source()

    def test_the_committed_sources_name_every_variant(self):
        self.assertEqual(gen.missing_names(*self.sources()), [])

    def test_a_risk_variant_without_an_arm_is_reported(self):
        err, book, math = self.sources()
        err = err.replace('RiskError::Stale => "Stale",', "", 1)
        self.assertEqual(gen.missing_names(err, book, math), ["RiskError::Stale"])

    def test_book_and_math_variants_are_checked_too(self):
        err, book, math = self.sources()
        err = err.replace('B::BookFull => "BookFull",', "", 1)
        err = err.replace('MathError::Domain => "Domain",', "", 1)
        self.assertEqual(gen.missing_names(err, book, math), ["BookError::BookFull", "MathError::Domain"])

    def test_unknown_names_map_to_their_own_code(self):
        text = gen.generate()
        self.assertIn("_ => EngineError::Unknown,", text)
        self.assertNotIn("_ => EngineError::BadAccount,", text)


if __name__ == "__main__":
    unittest.main()
