"""Validation and negative-fixture tests for the entity index builder."""
import json
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
FILES = (
    "lexicon/entity_index_v1.json",
    "lexicon/entity_index_sources_v1.json",
    "lexicon/entity_index_collisions_v1.json",
    "lexicon/entity_index_confusables_v1.json",
)


class EntityIndexTests(unittest.TestCase):
    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory()
        self.root = Path(self._tmp.name)
        for relative in FILES:
            target = self.root / relative
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(ROOT / relative, target)
        tool = self.root / "lexicon/tools/build_entity_index.py"
        tool.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(ROOT / "lexicon/tools/build_entity_index.py", tool)

    def tearDown(self):
        self._tmp.cleanup()

    def run_tool(self, *args):
        return subprocess.run(
            [sys.executable, str(self.root / "lexicon/tools/build_entity_index.py"), *args],
            cwd=self.root,
            capture_output=True,
            text=True,
        )

    def test_checked_in_index_passes_and_rebuild_is_byte_identical(self):
        checked = self.run_tool("--check")
        self.assertEqual(checked.returncode, 0, checked.stderr)
        report = self.root / "lexicon/entity_index_collisions_v1.json"
        before = report.read_bytes()
        rebuilt = self.run_tool()
        self.assertEqual(rebuilt.returncode, 0, rebuilt.stderr)
        self.assertEqual(report.read_bytes(), before)
        again = self.run_tool("--check")
        self.assertEqual(again.returncode, 0, again.stderr)

    def test_missing_provenance_is_rejected(self):
        path = self.root / "lexicon/entity_index_sources_v1.json"
        sources = json.loads(path.read_text(encoding="utf-8"))
        del sources["entries"]["wd:Q263621"]
        path.write_text(json.dumps(sources, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
        result = self.run_tool("--check")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("wd:Q263621: missing row provenance", result.stderr)

    def test_index_hash_mismatch_is_rejected(self):
        path = self.root / "lexicon/entity_index_sources_v1.json"
        sources = json.loads(path.read_text(encoding="utf-8"))
        sources["packaged_index_sha256"] = "0" * 64
        path.write_text(json.dumps(sources, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
        result = self.run_tool("--check")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("packaged_index_sha256 does not match the index", result.stderr)

    def test_stale_collision_report_is_rejected(self):
        path = self.root / "lexicon/entity_index_collisions_v1.json"
        path.write_text("{}\n", encoding="utf-8")
        result = self.run_tool("--check")
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("collision report is stale", result.stderr)

    def test_added_entities_keep_localized_aliases_and_manifest_rows(self):
        index = json.loads((ROOT / "lexicon/entity_index_v1.json").read_text(encoding="utf-8"))
        sources = json.loads((ROOT / "lexicon/entity_index_sources_v1.json").read_text(encoding="utf-8"))
        rows = {row["id"]: row for row in index["entries"]}
        for entity_id in ("wd:Q263621", "wd:Q2289691"):
            self.assertIn(entity_id, rows)
            self.assertIn(entity_id, sources["entries"])
            for language in ("en", "it", "pt"):
                self.assertTrue(rows[entity_id]["aliases"][language])


if __name__ == "__main__":
    unittest.main()
