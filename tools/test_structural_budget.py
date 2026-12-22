import os
import sys
import unittest
from unittest import mock

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

import rust_metrics  # noqa: E402
import structural_budget as budget  # noqa: E402


def fn(name: str, loc: int = 10, cc: int = 1, cognitive: int = 1, params: int = 0):
    return rust_metrics.FunctionMetrics(name, 1, loc, cc, cognitive, params)


def file_entry(loc: int = 100, functions=None):
    return {"loc": loc, "functions": functions or {}}


def exception(owner="owner", motivation="motivation", **kwargs):
    entry = {"owner": owner, "motivation": motivation}
    entry.update(kwargs)
    return entry


class StructuralBudgetTest(unittest.TestCase):
    def test_production_files_pass_the_safe_directory_exemption(self):
        # BR-NEW-07: container CI runs git ls-files from a checkout owned by
        # another uid, so the runner's global safe.directory is not visible.
        completed = mock.Mock(stdout="crate/src/a.rs\ncrate/tests/b.rs\n")
        with mock.patch.object(rust_metrics.subprocess, "run", return_value=completed) as run:
            paths = rust_metrics.production_files("/repo")
        command = run.call_args.args[0]
        self.assertEqual(
            command[:5],
            ["git", "-c", "safe.directory=*", "-C", "/repo"],
        )
        self.assertEqual(paths, ["crate/src/a.rs"])

    def test_baselined_violations_pass_unchanged(self):
        measured = {
            "crate/src/a.rs": file_entry(
                900, {"big": fn("big", loc=120, cc=40, cognitive=30, params=9)}
            )
        }
        baseline = {
            "exceptions": {
                "crate/src/a.rs": exception(
                    file_loc=900,
                    functions={"big": {"fn_loc": 120, "cc": 40, "cognitive": 30, "params": 9}},
                )
            }
        }
        self.assertEqual(budget.check(measured, baseline), [])

    def test_growth_past_the_frozen_value_fails(self):
        measured = {
            "crate/src/a.rs": file_entry(
                950, {"big": fn("big", loc=130, cc=40, cognitive=30, params=9)}
            )
        }
        baseline = {
            "exceptions": {
                "crate/src/a.rs": exception(
                    file_loc=900,
                    functions={"big": {"fn_loc": 120, "cc": 40, "cognitive": 30, "params": 9}},
                )
            }
        }
        errors = budget.check(measured, baseline)
        self.assertTrue(any("LOC grew" in e for e in errors), errors)
        self.assertTrue(any("fn_loc grew" in e for e in errors), errors)

    def test_new_file_and_function_violations_fail(self):
        measured = {
            "crate/src/new.rs": file_entry(
                801, {"fresh": fn("fresh", loc=101, cc=31, cognitive=26, params=9)}
            )
        }
        errors = budget.check(measured, {"exceptions": {}})
        self.assertTrue(any("new.rs" in e and "exceeds" in e for e in errors), errors)
        self.assertTrue(any("fresh: new violation" in e for e in errors), errors)

    def test_warnings_do_not_fail(self):
        measured = {
            "crate/src/warn.rs": file_entry(
                600, {"warm": fn("warm", loc=70, cc=20, cognitive=20, params=6)}
            )
        }
        self.assertEqual(budget.check(measured, {"exceptions": {}}), [])
        notes = budget.warnings(measured)
        self.assertTrue(any("600 LOC" in n for n in notes), notes)
        self.assertTrue(any("warm" in n for n in notes), notes)

    def test_stale_baseline_entries_fail(self):
        baseline = {
            "exceptions": {
                "crate/src/gone.rs": exception(file_loc=900),
                "crate/src/a.rs": exception(
                    functions={"renamed": {"fn_loc": 120, "cc": 40, "cognitive": 30, "params": 9}}
                ),
            }
        }
        measured = {
            "crate/src/a.rs": file_entry(
                100, {"actual": fn("actual", loc=120, cc=40, cognitive=30, params=9)}
            )
        }
        errors = budget.check(measured, baseline)
        self.assertTrue(any("no longer exists" in e for e in errors), errors)
        self.assertTrue(any("renamed no longer exists" in e for e in errors), errors)

    def test_exception_needs_owner_and_motivation(self):
        baseline = {
            "exceptions": {
                "crate/src/a.rs": exception(owner="", motivation="", file_loc=900)
            }
        }
        measured = {"crate/src/a.rs": file_entry(900)}
        errors = budget.check(measured, baseline)
        self.assertTrue(any("no owner" in e for e in errors), errors)
        self.assertTrue(any("no motivation" in e for e in errors), errors)

    def test_thresholds_are_only_in_the_script(self):
        # A baseline that carries its own thresholds could raise them silently.
        loaded = budget.load_baseline("/nonexistent/baseline.json")
        self.assertEqual(loaded, {"version": 1, "exceptions": {}})
        self.assertEqual(budget.LIMITS["file_loc"], (500, 800))
        self.assertEqual(budget.LIMITS["params"], (5, 8))


if __name__ == "__main__":
    unittest.main()
