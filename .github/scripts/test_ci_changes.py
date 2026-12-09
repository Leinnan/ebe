import json
import os
import subprocess
import tempfile
import unittest
from contextlib import redirect_stdout
from io import StringIO
from pathlib import Path
from unittest.mock import patch

from ci_changes import ALL_SUITES, GPU_PROJECTS, NATIVE_PROJECTS, changed_paths, main, outputs_for, select_suites


class ChangeSelectionTests(unittest.TestCase):
    def setUp(self):
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        self.root = Path(scratch.name)

    def write(self, name, content):
        path = self.root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(content, encoding="utf-8")

    def git(self, *args):
        return subprocess.check_output(
            ["git", "-c", "user.name=CI Test", "-c", "user.email=ci@example.com",
             "-c", "commit.gpgsign=false", "-c", "core.hooksPath=/dev/null", *args],
            cwd=self.root, text=True,
        ).strip()

    def test_select_known_inputs(self):
        cases = {
            "README.md": set(),
            "site/src/index.astro": set(),
            "editors/vscode/src/extension.ts": {"vscode"},
            "examples/inventory/src/main.ebe": {"vscode", "workspace"},
            "site/api-workspace/ebe.toml": {"workspace"},
            "site/src/api-fixture/docs.json": {"workspace"},
            "assets/icon/ebe-icon-256.png": {"workspace"},
            "skills/ebe/SKILL.md": {"workspace"},
            "tests/lang/src/sample.ebe": {"workspace"},
            "tests/ebegine_extras/src/sample.ebe": {"workspace", "gpu"},
            "crates/ebe-engine/src/lib.rs": ALL_SUITES,
            "Cargo.lock": ALL_SUITES,
            "vendor/deleted_package/ebe.toml": ALL_SUITES,
            ".github/workflows/ci.yml": ALL_SUITES,
            "unknown/input": ALL_SUITES,
        }
        for path, want in cases.items():
            with self.subTest(path=path):
                self.assertEqual(select_suites(self.root, [path]), want)

    def test_vendor_dependencies_across_mixed_changes(self):
        for project in (*GPU_PROJECTS, *(p for projects in NATIVE_PROJECTS.values() for p in projects)):
            self.write(f"{project}/ebe.toml", "")
        self.write("tests/ebegine/ebe.toml", "[dependencies]\nrenderer = { vendor = true }\n")
        self.write("vendor/renderer/ebe.toml", '[dev-dependencies]\nmesh = { path = "../mesh" }\n')
        self.write("vendor/mesh/ebe.toml", '[native.linux]\ninclude = ["../headers/include"]\n')
        self.write("vendor/headers/ebe.toml", "")
        self.write("vendor/other/ebe.toml", "")

        selected = select_suites(self.root, ["vendor/headers/include/h.h", "editors/vscode/package.json"])
        self.assertEqual(selected, {"workspace", "vendor_docs", "gpu", "vscode"})
        self.assertEqual(select_suites(self.root, ["vendor/other/ebe.toml"]), {"workspace", "vendor_docs"})

        libui = outputs_for(select_suites(self.root, ["vendor/libui/src/lib.ebe"]))
        self.assertEqual(libui["native_selection"], "libui")
        self.assertNotIn("macos-latest", libui["native_runners"])

    def test_commit_range_includes_deletions_and_both_sides_of_renames(self):
        self.git("init", "-q", "-b", "main")
        self.write("tests/lang/rename me.ebe", "original\n")
        self.write("tests/lang/delete.ebe", "old\n")
        self.git("add", ".")
        self.git("commit", "-qm", "Base")
        base = self.git("rev-parse", "HEAD")
        self.write("editors/vscode/sample.txt", "editor\n")
        self.git("add", ".")
        self.git("commit", "-qm", "First change")
        (self.root / "docs").mkdir()
        self.git("mv", "tests/lang/rename me.ebe", "docs/renamed.ebe")
        self.git("rm", "tests/lang/delete.ebe")
        self.git("commit", "-qm", "Second change")

        paths = changed_paths(self.root, base)
        self.assertCountEqual(paths, [
            "docs/renamed.ebe", "editors/vscode/sample.txt", "tests/lang/delete.ebe", "tests/lang/rename me.ebe",
        ])
        self.assertEqual(select_suites(self.root, paths), {"workspace", "vscode"})

    def test_full_runs_include_both_documentation_shards(self):
        for event, forced in [("workflow_dispatch", "false"), ("push", "true"), ("push", "false")]:
            with self.subTest(event=event, forced=forced):
                output = self.root / "output"
                output.write_text("", encoding="utf-8")
                with patch.dict(os.environ, {
                    "GITHUB_EVENT_NAME": event, "FORCED_PUSH": forced, "BASE_SHA": "0" * 40,
                    "GITHUB_OUTPUT": str(output), "GITHUB_STEP_SUMMARY": str(self.root / "summary"),
                }), redirect_stdout(StringIO()):
                    main()
                values = dict(line.split("=", 1) for line in output.read_text(encoding="utf-8").splitlines())
                self.assertTrue(all(values[suite] == "true" for suite in ALL_SUITES))
                for key, docs_runner in [("cranelift_matrix", "windows-latest"), ("llvm_matrix", "macos-15-intel")]:
                    rows = [row for row in json.loads(values[key]) if row["runner"] == docs_runner]
                    self.assertEqual([(row["suite"], row["vendor_docs"]) for row in rows], [
                        ("workspace", False), ("vendor-docs", True),
                    ])


if __name__ == "__main__":
    unittest.main()
