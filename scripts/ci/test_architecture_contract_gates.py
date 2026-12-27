from __future__ import annotations

import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import unittest

from scripts.common import REPO_ROOT
from scripts.ci.check_workflow_governance import local_aggregate_failures, recipe_block


class ArchitectureAggregateTests(unittest.TestCase):
    def test_all_local_platforms_reuse_complete_desktop_gate(self) -> None:
        source = (REPO_ROOT / "justfile").read_text(encoding="utf-8")
        self.assertEqual(local_aggregate_failures(source), [])
        for platform in ("windows", "linux", "macos"):
            block = recipe_block(source, f"_ci-timed-{platform}")
            broken = source.replace(block, block.replace('"gpui-ci"', '"gpui-check"'))
            self.assertEqual(len(local_aggregate_failures(broken)), 1, platform)
        desktop = recipe_block(source, "gpui-ci")
        broken = source.replace(desktop, desktop.replace("desktop-ci", "desktop-check"))
        self.assertTrue(local_aggregate_failures(broken))

    def test_real_aggregate_propagates_desktop_test_failure(self) -> None:
        just = shutil.which("just")
        self.assertIsNotNone(just, "just is required to verify aggregate execution")
        source = (REPO_ROOT / "justfile").read_text(encoding="utf-8")
        blocks = [recipe_block(source, name) for name in (
            "ci", "_ci-timed-windows", "_ci-timed-linux", "_ci-timed-macos", "gpui-ci",
        )]
        self.assertTrue(all(blocks))
        settings = re.findall(r"^(?:set (?:windows-shell|shell)|desktop_exit) := .*", source, re.MULTILINE)
        leaves = set(re.findall(r'Name\s*=\s*"([^"]+)"', blocks[1])) - {"gpui-ci"}
        with tempfile.TemporaryDirectory(prefix="ccr-aggregate-") as temporary:
            root = Path(temporary)
            trace = root / "calls.jsonl"
            desktop = root / "ccr-desktop"
            (desktop / "scripts").mkdir(parents=True)
            (desktop / "tests").mkdir()
            (desktop / "tests/test_workspace.py").write_text(
                "from pathlib import Path\n"
                "import unittest\n"
                "class WorkspaceTests(unittest.TestCase):\n"
                "    def test_desktop_working_directory(self):\n"
                "        self.assertEqual(Path.cwd(), Path(__file__).resolve().parents[1])\n",
                encoding="utf-8",
            )
            shutil.copyfile(REPO_ROOT / "ccr-desktop/justfile", desktop / "justfile")
            # 保留真实父子配方，只替换会触发编译或访问宿主环境的叶子命令。
            runner = root / "fixture.py"
            runner.write_text(
                "import json, os, pathlib, sys\n"
                "args = sys.argv[1:]\n"
                "with pathlib.Path(os.environ['CCR_FIXTURE_TRACE']).open('a', encoding='utf-8') as out:\n"
                "    out.write(json.dumps(args) + chr(10))\n"
                "if args[:2] == ['cargo', 'test'] and os.environ['CCR_FIXTURE_DESKTOP_FAIL'] == '1':\n"
                "    sys.exit('injected desktop behavior failure')\n",
                encoding="utf-8",
            )
            for script in ("desktop.py", "test_accesskit_patch.py"):
                shutil.copyfile(runner, desktop / "scripts" / script)
            python_command = "python" if os.name == "nt" else "python3"
            stubs = [f"{name}:\n    @{python_command} fixture.py {name}\n" for name in sorted(leaves)]
            (root / "justfile").write_text("\n".join(settings + blocks + stubs), encoding="utf-8")
            env = {**os.environ, "CCR_FIXTURE_TRACE": str(trace)}
            for fail in (True, False):
                with self.subTest(desktop_failure=fail):
                    trace.unlink(missing_ok=True)
                    env["CCR_FIXTURE_DESKTOP_FAIL"] = "1" if fail else "0"
                    result = subprocess.run([just, "ci"], cwd=root, env=env, capture_output=True, text=True, encoding="utf-8", errors="replace", timeout=90)
                    self.assertEqual(result.returncode != 0, fail, result.stdout + result.stderr)
                    calls = [json.loads(line) for line in trace.read_text(encoding="utf-8").splitlines()]
                    cargo = [call for call in calls if call[:1] == ["cargo"]]
                    expected = ["fmt", "check", "clippy", "test"]
                    if not fail:
                        expected.append("build")
                    self.assertEqual([call[1] for call in cargo], expected)
                    self.assertIn("--check", cargo[0])
                    self.assertEqual(cargo[2][-2:], ["-D", "warnings"])
                    self.assertEqual(cargo[3][2:], ["--locked", "--", "--skip", "export_bindings"])
                    for step in ("stack-budget", "docs-check", "vscode-ci"):
                        self.assertEqual([step] in calls, not fail, step)
                    if fail:
                        self.assertIn("injected desktop behavior failure", result.stderr)
                    else:
                        self.assertIn("--release", cargo[-1])
                        self.assertIn("ccr-gpui", cargo[-1])
if __name__ == "__main__":
    unittest.main()
