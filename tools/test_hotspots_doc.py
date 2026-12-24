import pathlib
import subprocess
import unittest

ROOT = pathlib.Path(__file__).resolve().parent.parent


class HotspotsDocTest(unittest.TestCase):
    def test_whole_history_table_matches_measured_ranking(self):
        doc = (ROOT / "HOTSPOTS.md").read_text(encoding="utf-8")
        out = subprocess.run(
            ["python3", "tools/churn_hotspots.py", "--top", "20"],
            cwd=ROOT,
            capture_output=True,
            text=True,
            check=True,
        ).stdout
        rows = [line for line in out.splitlines() if line.startswith("| ") and "`" in line]
        self.assertEqual(len(rows), 20, "script must print 20 ranked rows")
        for row in rows:
            self.assertIn(row, doc, f"row missing from HOTSPOTS.md: {row}")


if __name__ == "__main__":
    unittest.main()
