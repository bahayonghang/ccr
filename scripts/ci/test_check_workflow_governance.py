from __future__ import annotations

import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import textwrap
import unittest
from pathlib import Path
from unittest.mock import patch

from scripts.common import REPO_ROOT
from scripts.ci.ci_surface_policy import SURFACE_PATHS, is_relevant, path_matches
from scripts.ci.check_workflow_governance import (
    DESKTOP_TOOLCHAIN,
    DEVELOPMENT_RUST_TOOLCHAIN,
    EXPECTED_CI_STEPS,
    EXPECTED_BUN_WORKFLOWS,
    EXPECTED_NODE_WORKFLOW_INPUTS,
    MSRV_RUST_TOOLCHAIN,
    NO_RUST_WORKFLOWS,
    NODE_TOOLCHAIN,
    bun_version_inputs,
    canonical_bun_version,
    check_relevance_failures,
    dependabot_failures,
    dependabot_update_fields,
    desktop_gate_failures,
    duplicate_mapping_keys,
    hosted_gate_failures,
    local_aggregate_failures,
    local_gate_failures,
    node_pin_failures,
    node_version_inputs,
    recipe_block,
    rust_toolchain_inputs,
    setup_node_version_inputs,
    speed_failures,
    workflow_event_values,
    workflow_job_block,
)


def _bash_executable() -> str | None:
    if sys.platform != "win32":
        return shutil.which("bash")

    # Windows' PATH may resolve bash to the WSL launcher instead of Git Bash.
    git = shutil.which("git")
    if git is not None:
        exec_path = subprocess.check_output(
            [git, "--exec-path"], text=True, encoding="utf-8", timeout=10,
        ).strip()
        bash = Path(exec_path).parents[2] / "bin" / "bash.exe"
        if bash.is_file():
            return str(bash)
    raise RuntimeError("Git for Windows Bash is required for shell execution probes")


def _workflow_step_fields(text: str, needle: str) -> dict[str, str]:
    """Return scalar keys from the YAML sequence item that contains *needle*."""
    lines = text.splitlines()
    match_index = next(
        (index for index, line in enumerate(lines) if needle in line),
        None,
    )
    if match_index is None:
        return {}

    start: int | None = None
    start_indent = 0
    for index in range(match_index, -1, -1):
        line = lines[index]
        if not line.strip():
            continue
        indent = len(line) - len(line.lstrip(" "))
        if line.lstrip().startswith("- "):
            start = index
            start_indent = indent
            break
    if start is None:
        return {}

    end = len(lines)
    for index in range(start + 1, len(lines)):
        line = lines[index]
        if not line.strip() or line.lstrip().startswith("#"):
            continue
        indent = len(line) - len(line.lstrip(" "))
        if indent < start_indent:
            end = index
            break
        if indent == start_indent and line.lstrip().startswith("- "):
            end = index
            break

    fields: dict[str, str] = {}
    for line in lines[start:end]:
        stripped = line.strip()
        if stripped.startswith("- "):
            stripped = stripped[2:].strip()
        if ":" not in stripped:
            continue
        key, value = stripped.split(":", 1)
        fields[key.strip()] = value.strip()
    return fields


class DependabotGovernanceTests(unittest.TestCase):
    CONFIG = """version: 2
updates:
  - package-ecosystem: github-actions
    directory: /
  - package-ecosystem: cargo
    directory: /
  - package-ecosystem: cargo
    directory: /ccr-desktop
  - package-ecosystem: bun
    directory: /docs
  - package-ecosystem: npm
    directory: /ccr-vscode
"""

    def setUp(self) -> None:
        temporary = tempfile.TemporaryDirectory(prefix="ccr-dependabot-test-")
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        self.config = self.root / ".github" / "dependabot.yml"
        self.config.parent.mkdir()
        self.config.write_text(self.CONFIG, encoding="utf-8")
        for directory, lockfile, manifest in (
            ("docs", "bun.lock", {"packageManager": "bun@1.4.0"}),
            ("ccr-vscode", "package-lock.json", {}),
        ):
            package = self.root / directory
            package.mkdir()
            (package / lockfile).write_text("{}\n", encoding="utf-8")
            (package / "package.json").write_text(json.dumps(manifest), encoding="utf-8")
        (self.root / "Cargo.lock").write_text("# fixture\n", encoding="utf-8")
        desktop = self.root / "ccr-desktop"
        desktop.mkdir()
        (desktop / "Cargo.lock").write_text("# fixture\n", encoding="utf-8")

    def test_valid_mapping_allows_actions_and_cargo_at_root(self) -> None:
        self.assertEqual(dependabot_failures(self.root), [])
        self.assertEqual(dependabot_failures(REPO_ROOT), [])

    def test_quotes_comments_field_order_and_nested_schedule_are_supported(self) -> None:
        config = self.CONFIG.replace(
            "  - package-ecosystem: bun\n    directory: /docs\n",
            '  - directory: "/docs" # documentation\n'
            "    package-ecosystem: 'bun'\n"
            "    schedule:\n      interval: weekly\n    labels: [dependencies, docs]\n",
        )
        self.config.write_text(config, encoding="utf-8")
        self.assertIn(
            {"directory": "/docs", "package-ecosystem": "bun"},
            dependabot_update_fields(config),
        )
        self.assertEqual(dependabot_failures(self.root), [])

    def test_wrong_or_missing_javascript_mapping_fails(self) -> None:
        for directory, ecosystem, wrong in (
            ("/docs", "bun", "npm"),
            ("/ccr-vscode", "npm", "bun"),
        ):
            entry = f"  - package-ecosystem: {ecosystem}\n    directory: {directory}\n"
            for replacement in ("", entry.replace(ecosystem, wrong, 1)):
                with self.subTest(directory=directory, replacement=replacement):
                    self.config.write_text(self.CONFIG.replace(entry, replacement), encoding="utf-8")
                    self.assertIn(
                        f"Dependabot {directory}: expected exactly one {ecosystem} mapping",
                        dependabot_failures(self.root),
                    )

    def test_duplicate_directory_fails_for_same_and_different_ecosystems(self) -> None:
        for ecosystem in ("bun", "npm"):
            with self.subTest(ecosystem=ecosystem):
                self.config.write_text(
                    self.CONFIG + f"  - package-ecosystem: {ecosystem}\n    directory: /docs\n",
                    encoding="utf-8",
                )
                failures = dependabot_failures(self.root)
                self.assertIn("Dependabot /docs: expected exactly one bun mapping", failures)
                if ecosystem == "bun":
                    self.assertIn("duplicate Dependabot mapping: bun /docs", failures)

    def test_missing_file_and_update_fields_fail(self) -> None:
        entry = "  - package-ecosystem: bun\n    directory: /docs\n"
        for incomplete in ("  - package-ecosystem: bun\n", "  - directory: /docs\n"):
            self.config.write_text(self.CONFIG.replace(entry, incomplete), encoding="utf-8")
            self.assertTrue(any(
                "missing ecosystem or directory" in failure
                for failure in dependabot_failures(self.root)
            ))
        self.config.unlink()
        self.assertTrue(any("dependabot.yml" in failure for failure in dependabot_failures(self.root)))

    def test_missing_actions_and_cargo_mappings_fail(self) -> None:
        for ecosystem, directory in (
            ("github-actions", "/"),
            ("cargo", "/"),
            ("cargo", "/ccr-desktop"),
        ):
            with self.subTest(ecosystem=ecosystem, directory=directory):
                entry = f"  - package-ecosystem: {ecosystem}\n    directory: {directory}\n"
                self.config.write_text(self.CONFIG.replace(entry, ""), encoding="utf-8")
                self.assertIn(
                    f"missing Dependabot mapping: {ecosystem} {directory}",
                    dependabot_failures(self.root),
                )

    def test_duplicate_yaml_field_fails(self) -> None:
        self.config.write_text(
            self.CONFIG.replace("    directory: /docs\n", "    directory: /docs\n    directory: /docs\n"),
            encoding="utf-8",
        )
        self.assertTrue(any("duplicate YAML mapping key 'directory'" in failure for failure in dependabot_failures(self.root)))

    def test_missing_authoritative_locks_fail(self) -> None:
        for relative in ("docs/bun.lock", "ccr-vscode/package-lock.json", "Cargo.lock", "ccr-desktop/Cargo.lock"):
            with self.subTest(lockfile=relative):
                lockfile = self.root / relative
                original = lockfile.read_bytes()
                lockfile.unlink()
                self.assertTrue(any(f"{lockfile.name} is missing" in failure for failure in dependabot_failures(self.root)))
                lockfile.write_bytes(original)

    def test_competing_javascript_locks_fail(self) -> None:
        for relative in ("docs/package-lock.json", "ccr-vscode/bun.lock"):
            with self.subTest(lockfile=relative):
                lockfile = self.root / relative
                lockfile.write_text("{}", encoding="utf-8")
                self.assertTrue(any("conflicting lockfile" in failure for failure in dependabot_failures(self.root)))
                lockfile.unlink()

    def test_package_manager_mismatch_and_pin_drift_fail(self) -> None:
        for directory, manager in (("docs", "npm@11.0.0"), ("docs", "bun@^1.4.0"), ("ccr-vscode", "bun@1.4.0")):
            with self.subTest(directory=directory, manager=manager):
                manifest = self.root / directory / "package.json"
                original = manifest.read_bytes()
                manifest.write_text(json.dumps({"packageManager": manager}), encoding="utf-8")
                self.assertTrue(any("packageManager" in failure for failure in dependabot_failures(self.root)))
                manifest.write_bytes(original)

    def test_invalid_manifests_fail_without_crashing(self) -> None:
        for directory in ("docs", "ccr-vscode"):
            for invalid in ("[", "[]"):
                with self.subTest(directory=directory, invalid=invalid):
                    manifest = self.root / directory / "package.json"
                    original = manifest.read_bytes()
                    manifest.write_text(invalid, encoding="utf-8")
                    self.assertTrue(dependabot_failures(self.root))
                    manifest.write_bytes(original)


class BashExecutableTests(unittest.TestCase):
    def test_windows_uses_git_bash_when_path_starts_with_wsl(self) -> None:
        with tempfile.TemporaryDirectory(prefix="ccr-bash-test-") as temporary:
            root = Path(temporary)
            git = root / "Git" / "cmd" / "git.exe"
            bash = root / "Git" / "bin" / "bash.exe"
            bash.parent.mkdir(parents=True)
            bash.touch()
            executables = {"bash": str(root / "System32" / "bash.exe"), "git": str(git)}
            with (
                patch.object(sys, "platform", "win32"),
                patch.object(shutil, "which", side_effect=executables.get) as which,
                patch.object(subprocess, "check_output", return_value=str(root / "Git" / "mingw64" / "libexec" / "git-core")) as query,
            ):
                self.assertEqual(_bash_executable(), str(bash))
                which.assert_called_once_with("git")
                self.assertEqual(query.call_args.args[0], [str(git), "--exec-path"])
                bash.unlink()
                with self.assertRaisesRegex(RuntimeError, "Git for Windows Bash"):
                    _bash_executable()


class ReadonlyAggregateTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.source = (REPO_ROOT / "justfile").read_text(encoding="utf-8")
        cls.extension = (REPO_ROOT / "ccr-vscode/justfile").read_text(encoding="utf-8")
        cls.scripts = json.loads((REPO_ROOT / "ccr-vscode/package.json").read_text(encoding="utf-8"))["scripts"]
        cls.workflows = {
            name: (REPO_ROOT / ".github/workflows" / name).read_text(encoding="utf-8")
            for name in ("ci.yml", "gpui-ci.yml", "vscode-ci.yml", "release.yml")
        }

    def run_body(self, platform: str, recipe: str, stub: str) -> subprocess.CompletedProcess[str]:
        shell = shutil.which("pwsh") if platform == "windows" else _bash_executable()
        if shell is None:
            self.skipTest(f"{platform} recipe probe requires its shell, not the product toolchain")
        block = recipe_block(self.source, recipe)
        self.assertTrue(block, recipe)
        body = textwrap.dedent("\n".join(block.splitlines()[2:]))
        body = body.replace("{{CARGO_AUDIT_VERSION}}", "0.22.2").replace("{{RUST_TOOLCHAIN}}", DEVELOPMENT_RUST_TOOLCHAIN)
        script = stub + "\n" + body
        args = ["-NoLogo", "-NoProfile", "-NonInteractive", "-Command", script] if platform == "windows" else ["--noprofile", "--norc", "-s"]
        result = subprocess.run(
            [shell, *args], input=None if platform == "windows" else script.encode("utf-8"), cwd=REPO_ROOT,
            capture_output=True, timeout=30,
        )
        return subprocess.CompletedProcess(
            result.args, result.returncode,
            result.stdout.decode("utf-8", errors="replace"),
            result.stderr.decode("utf-8", errors="replace"),
        )

    def check_platform_execution(self, platform: str) -> None:
        # Execute each real timing body. Only its leaf command is a stub.
        for failed in (None, EXPECTED_CI_STEPS[0], "harness-check", "audit", "gpui-ci", "docs-check", EXPECTED_CI_STEPS[-1]):
            with self.subTest(platform=platform, failure=failed):
                if platform == "windows":
                    stub = f"""
function chcp {{}}
function just {{
    param([string]$Name)
    Write-Output "__CCR_STEP__$Name"
    $global:LASTEXITCODE = if ($Name -eq '{failed or ''}') {{ 37 }} else {{ 0 }}
}}
"""
                else:
                    stub = f"""
just() {{
    printf '__CCR_STEP__%s\\n' "$1"
    if [ "$1" = '{failed or ''}' ]; then return 37; fi
    return 0
}}
"""
                result = self.run_body(platform, f"_ci-timed-{platform}", stub)
                self.assertEqual(result.returncode, 37 if failed else 0, result.stdout + result.stderr)
                calls = re.findall(r"__CCR_STEP__([a-z-]+)", result.stdout)
                count = EXPECTED_CI_STEPS.index(failed) + 1 if failed else len(EXPECTED_CI_STEPS)
                self.assertEqual(calls, list(EXPECTED_CI_STEPS[:count]))
                self.assertFalse({"version-sync", "fmt"}.intersection(calls))

    def test_windows_aggregate_order_and_first_failure(self) -> None:
        self.check_platform_execution("windows")

    def test_linux_aggregate_order_and_first_failure(self) -> None:
        self.check_platform_execution("linux")

    def test_macos_aggregate_order_and_first_failure(self) -> None:
        self.check_platform_execution("macos")

    def test_audit_prerequisite_never_installs_tools(self) -> None:
        for platform in ("windows", "linux", "macos"):
            for installed in (False, True):
                with self.subTest(platform=platform, installed=installed):
                    if platform == "windows":
                        stub = (
                            "function Get-Command { " + ("return 'fixture'" if installed else "return $null") + " }\n"
                            "function cargo { Write-Output 'UNEXPECTED_INSTALL'; exit 79 }"
                        )
                    else:
                        stub = (
                            f"command() {{ return {0 if installed else 1}; }}\n"
                            "cargo() { printf 'UNEXPECTED_INSTALL'; exit 79; }"
                        )
                    result = self.run_body(platform, f"_ensure-cargo-audit-{platform}", stub)
                    self.assertEqual(result.returncode, 0 if installed else 1, result.stdout + result.stderr)
                    self.assertNotIn("UNEXPECTED_INSTALL", result.stdout + result.stderr)
                    if not installed:
                        self.assertIn("cargo-audit", result.stdout + result.stderr)
                        self.assertIn("0.22.2", result.stdout + result.stderr)
                        self.assertIn("--locked", result.stdout + result.stderr)

    def test_every_platform_rejects_omission_reorder_and_repair(self) -> None:
        self.assertEqual(local_aggregate_failures(self.source), [])
        for platform in ("windows", "linux", "macos"):
            block = recipe_block(self.source, f"_ci-timed-{platform}")
            for step in EXPECTED_CI_STEPS:
                with self.subTest(platform=platform, missing=step):
                    broken = self.source.replace(block, block.replace(f'"{step}"', '"omitted"', 1))
                    self.assertEqual(len(local_aggregate_failures(broken)), 1)
            for check, repair in (("fmt-check", "fmt"), ("version-check", "version-sync")):
                broken = self.source.replace(block, block.replace(f'"{check}"', f'"{repair}"', 1))
                self.assertTrue(local_aggregate_failures(broken))
            swapped = block.replace('"omp-check"', '"SWAP"').replace('"harness-check"', '"omp-check"').replace('"SWAP"', '"harness-check"')
            self.assertTrue(local_aggregate_failures(self.source.replace(block, swapped)))

    def test_leaf_check_commands_cannot_be_omitted(self) -> None:
        self.assertEqual(local_gate_failures(self.source, self.extension, self.scripts), [])
        commands = (
            "bun test scripts/trellis/omp-context.test.ts",
            "-m unittest scripts.quality.test_check_harness_contracts",
            "python scripts/quality/check_harness_contracts.py",
            "python3 scripts/quality/check_harness_contracts.py",
            "node --test scripts/quality/check-copilot-assets.test.mjs",
            "node scripts/quality/check-copilot-assets.mjs",
            "-m unittest scripts.quality.test_check_ccr_cli_skill",
            "python scripts/quality/check_ccr_cli_skill.py",
            "python3 scripts/quality/check_ccr_cli_skill.py",
            "cargo audit --file Cargo.lock",
            "just gpui-audit",
            "just _ensure-cargo-audit-{{os()}}",
            "bun install --frozen-lockfile && bun run audit && bun run build",
            "just doc-hygiene-check",
            "just _vscode-run ci",
        )
        for command in commands:
            with self.subTest(omitted=command):
                self.assertIn(command, self.source)
                broken = self.source.replace(command, "OMITTED")
                self.assertTrue(local_gate_failures(broken, self.extension, self.scripts))
        for platform in ("windows", "linux", "macos"):
            block = recipe_block(self.source, f"_ensure-cargo-audit-{platform}")
            broken = self.source.replace(block, block.replace("exit 1", "cargo install cargo-audit\n        exit 1"))
            self.assertTrue(local_gate_failures(broken, self.extension, self.scripts))

    def test_final_vsix_chain_cannot_be_shortened(self) -> None:
        for original, replacement in (("ci: install lint test build", "ci: install lint test"), ("npm run package", "npm run build")):
            self.assertTrue(local_gate_failures(self.source, self.extension.replace(original, replacement), self.scripts))
        for key in ("package", "check:vsix"):
            scripts = {**self.scripts, key: "echo omitted"}
            self.assertTrue(local_gate_failures(self.source, self.extension, scripts))
        scripts = {**self.scripts, "package": "npm run check:vsix && npm run build:package && vsce package --no-dependencies -o ccr-vscode.vsix"}
        self.assertTrue(local_gate_failures(self.source, self.extension, scripts))

    def test_hosted_checks_and_runtime_prerequisites_cannot_be_omitted(self) -> None:
        self.assertEqual(hosted_gate_failures(self.workflows, "1.4.0"), [])
        required = {
            "ci.yml": (
                "bun-version: 1.4.0", "node-version: 24.20.0", "run: just omp-check",
                "run: just harness-check", "run: just copilot-check", "run: just skill-pack-check",
                "run: just docs-check", "cargo audit --file Cargo.lock",
            ),
            "gpui-ci.yml": (
                f"toolchain: {DESKTOP_TOOLCHAIN}", "components: clippy,rustfmt",
                "windows-2025", "macos-15", "ubuntu-24.04", "libxkbcommon-x11-dev",
                "run: just gpui-ci", "run: just gpui-audit", "install_prebuilt_tool.sh just",
                "if: needs.changes.outputs.relevant == 'true'",
                "needs: [changes, gpui-validation, gpui-audit]",
                "needs.gpui-validation.result", "needs.gpui-audit.result",
            ),
            "release.yml": (
                "bash scripts/version/version-sync.sh --check", '"$GITHUB_REF_NAME" != "v$version"',
                f"toolchain: {DESKTOP_TOOLCHAIN}", "workspaces: ccr-desktop", "run: just gpui-package",
                "windows-amd64", "darwin-arm64", "linux-x86_64", "fail_on_unmatched_files: true",
                "ccr-desktop/target/package/${{ env.ARCHIVE }}.sha256", "needs: [version, build-and-release]",
                'sha256sum "$ARCHIVE"', 'shasum -a 256 "$ARCHIVE"',
            ),
            "vscode-ci.yml": ("run: just vscode-ci",),
        }
        for name, commands in required.items():
            for command in commands:
                with self.subTest(workflow=name, omitted=command):
                    self.assertIn(command, self.workflows[name])
                    broken = {**self.workflows, name: self.workflows[name].replace(command, "OMITTED")}
                    self.assertTrue(hosted_gate_failures(broken, "1.4.0"))

    def test_new_checker_inputs_are_in_the_relevance_policy(self) -> None:
        self.assertEqual(check_relevance_failures(SURFACE_PATHS), [])
        for surface in SURFACE_PATHS:
            with self.subTest(surface=surface):
                self.assertTrue(check_relevance_failures({**SURFACE_PATHS, surface: ()}))

    def test_desktop_gate_rejects_weaker_or_reordered_checks(self) -> None:
        desktop = (REPO_ROOT / "ccr-desktop/justfile").read_text(encoding="utf-8")
        self.assertEqual(desktop_gate_failures(desktop), [])
        for command, replacement in (
            ("just desktop-fmt-check", "just desktop-fmt"),
            ("just desktop-test", "just desktop-test-ui"),
            ("check --locked --all-targets", "check --locked"),
            ("-- -D warnings", ""),
            ("test --locked -- --skip export_bindings", "test --locked"),
            ("build --locked --release", "build --locked"),
            ("audit --file Cargo.lock", "audit --file ../Cargo.lock"),
        ):
            with self.subTest(command=command):
                self.assertTrue(desktop_gate_failures(desktop.replace(command, replacement)))
        swapped = desktop.replace("just desktop-lint", "SWAP").replace(
            "just desktop-test", "just desktop-lint"
        ).replace("SWAP", "just desktop-test")
        self.assertTrue(desktop_gate_failures(swapped))

    def test_gpui_cache_and_audit_cannot_drift_to_the_root(self) -> None:
        for command in ("workspaces: ccr-desktop", "install_prebuilt_tool.sh cargo-audit"):
            with self.subTest(command=command):
                broken = self.workflows["gpui-ci.yml"].replace(command, "OMITTED")
                self.assertTrue(speed_failures({**self.workflows, "gpui-ci.yml": broken}))

    def test_gpui_required_fails_closed_except_for_explicitly_unrelated_changes(self) -> None:
        bash = _bash_executable()
        if bash is None:
            self.skipTest("Bash is required to exercise the hosted required gate")
        gate = workflow_job_block(self.workflows["gpui-ci.yml"], "gpui-required")
        body = textwrap.dedent(gate.split("run: |\n", 1)[1])
        for detection, relevant, validation, audit, success in (
            ("success", "false", "skipped", "skipped", True),
            ("success", "true", "success", "success", True),
            ("failure", "false", "skipped", "skipped", False),
            ("cancelled", "true", "success", "success", False),
            ("success", "", "skipped", "skipped", False),
            ("success", "true", "failure", "success", False),
            ("success", "true", "success", "failure", False),
            ("success", "true", "skipped", "success", False),
            ("success", "true", "success", "cancelled", False),
            ("success", "false", "failure", "skipped", False),
        ):
            env = dict(DETECTION=detection, RELEVANT=relevant, VALIDATION=validation, AUDIT=audit)
            with self.subTest(**env):
                result = subprocess.run(
                    [bash, "--noprofile", "--norc", "-c", body],
                    env={**os.environ, **env}, capture_output=True, timeout=10,
                )
                self.assertEqual(result.returncode == 0, success, result.stderr)


class WorkflowGovernanceParserTests(unittest.TestCase):
    ROOT = REPO_ROOT

    def test_duplicate_mapping_key_is_rejected(self) -> None:
        workflow = """jobs:
  build:
    steps:
      - name: Setup Rust
        uses: dtolnay/rust-toolchain@0123456789012345678901234567890123456789
        with:
          toolchain: 1.95.0
        with:
          components: clippy
"""

        self.assertEqual(duplicate_mapping_keys(workflow), [(8, "with")])

    def test_sequence_items_and_block_scalars_do_not_look_duplicate(self) -> None:
        workflow = """jobs:
  build:
    steps:
      - name: First
        run: |
          echo "name: inside script"
      - name: Second
        run: echo done
"""

        self.assertEqual(duplicate_mapping_keys(workflow), [])

    def test_trigger_values_are_read_from_the_requested_event(self) -> None:
        workflow = """on:
  push:
    branches: [main, develop, dev]
    paths:
      - 'ccr-desktop/**'
  pull_request:
    branches: [main, develop, dev]
    paths:
      - 'ccr-desktop/**'
      - 'justfile'
"""

        self.assertEqual(
            workflow_event_values(workflow, "pull_request", "branches"),
            {"main", "develop", "dev"},
        )
        self.assertEqual(
            workflow_event_values(workflow, "pull_request", "paths"),
            {"ccr-desktop/**", "justfile"},
        )
        self.assertEqual(
            workflow_event_values(workflow, "push", "paths"), {"ccr-desktop/**"}
        )

    def test_missing_event_is_reported_as_empty(self) -> None:
        workflow = """on:
  pull_request:
    branches: [main, develop, dev]
"""

        self.assertEqual(workflow_event_values(workflow, "push", "branches"), set())

    def test_surface_paths_match_nested_and_exact_files(self) -> None:
        self.assertTrue(path_matches("crates/ccr/src/main.rs", SURFACE_PATHS["root"]))
        self.assertTrue(path_matches("justfile", SURFACE_PATHS["vscode"]))
        self.assertTrue(path_matches("ccr-desktop/src/main.rs", SURFACE_PATHS["gpui"]))
        self.assertTrue(is_relevant("gpui", ["ccr-desktop/README.md", r".\ccr-desktop\src\main.rs"]))
        self.assertTrue(is_relevant("gpui", ["scripts/ci/install_prebuilt_tool.sh"]))
        self.assertTrue(is_relevant("root", ["docs/.vitepress/config.mjs"]))
        self.assertTrue(is_relevant("root", ["docs/package.json"]))
        self.assertTrue(is_relevant("root", ["docs/agents/harnesses.md"]))
        self.assertTrue(is_relevant("root", ["skills/ccr-cli/SKILL.md"]))
        self.assertTrue(is_relevant("root", ["skills/ccr-cli/README.md"]))
        self.assertTrue(is_relevant("root", ["./skills/ccr-cli/README.md"]))
        self.assertTrue(is_relevant("root", ["./.github/copilot-instructions.md"]))
        self.assertFalse(is_relevant("root", ["./README.md"]))
        self.assertFalse(is_relevant("root", [".skills/README.md"]))
        self.assertFalse(is_relevant("gpui", ["skills/ccr-cli/README.md"]))
        self.assertFalse(is_relevant("vscode", ["skills/ccr-cli/SKILL.md"]))
        self.assertTrue(is_relevant("vscode", ["scripts/ci/install_prebuilt_tool.py"]))

    def test_unrelated_and_retired_product_changes_skip_all_heavy_jobs(self) -> None:
        self.assertEqual(set(SURFACE_PATHS), {"root", "gpui", "vscode"})
        paths = [
            "README.md", "docs/index.md", "docs/guide/quick-start.md", "ccr-desktop/README.md",
            "ccr-vscode/README.md", "ccr-ui/package.json", "ccr-ui/bun.lock", "ccr-ui/src/App.tsx",
            "ccr-ui/src-tauri/Cargo.lock", "ccr-ui/src-tauri/src/main.rs", ".cargo/tauri-ci.toml",
        ]
        for surface in SURFACE_PATHS:
            with self.subTest(surface=surface):
                self.assertFalse(is_relevant(surface, paths))

    def test_relevance_is_true_when_any_changed_path_matches(self) -> None:
        self.assertTrue(
            is_relevant("vscode", ["README.md", "ccr-vscode/src/extension.ts"])
        )
        self.assertFalse(is_relevant("vscode", ["README.md", "docs/index.md"]))

    def test_policy_script_changes_validate_every_surface(self) -> None:
        for surface in SURFACE_PATHS:
            with self.subTest(surface=surface):
                self.assertTrue(
                    is_relevant(surface, ["scripts/ci/ci_surface_policy.py"])
                )

    def test_cargo_config_inputs_trigger_only_consumer_surfaces(self) -> None:
        expected = {
            ".cargo/config.toml": {"root", "gpui"},
            ".cargo/audit.toml": {"root"},
            "ccr-desktop/.cargo/config.toml": {"gpui"},
            "ccr-desktop/.cargo/audit.toml": {"gpui"},
            "ccr-desktop/Cargo.lock": {"root", "gpui"},
            "ccr-desktop/Cargo.toml": {"root", "gpui"},
            "crates/ccr-core/src/lib.rs": {"root", "gpui"},
            "Cargo.toml": {"root", "gpui"},
            "Cargo.lock": {"root"},
            "docs/scripts/audit-docs.mjs": {"root"},
            "ccr-vscode/src/extension.ts": {"vscode"},
        }
        for path, surfaces in expected.items():
            for surface in SURFACE_PATHS:
                with self.subTest(path=path, surface=surface):
                    self.assertEqual(
                        is_relevant(surface, [path]),
                        surface in surfaces,
                    )
        for patterns in SURFACE_PATHS.values():
            self.assertNotIn(".cargo/**", patterns)

    def test_vscode_coverage_step_uses_bash_pipefail(self) -> None:
        workflow = (
            self.ROOT / ".github" / "workflows" / "vscode-ci.yml"
        ).read_text(encoding="utf-8")
        step = _workflow_step_fields(workflow, "just vscode-coverage | tee")
        self.assertEqual(
            step.get("run"),
            "just vscode-coverage | tee vscode-coverage.txt",
        )
        self.assertEqual(step.get("shell"), "bash")

        bash = _bash_executable()
        if bash is None:
            self.skipTest(
                "bash is not available to probe GitHub pipefail semantics"
            )

        failed = subprocess.run(
            [
                bash,
                "--noprofile",
                "--norc",
                "-eo",
                "pipefail",
                "-c",
                "false | tee /dev/null",
            ],
            capture_output=True,
            check=False,
        )
        self.assertNotEqual(failed.returncode, 0)

        succeeded = subprocess.run(
            [
                bash,
                "--noprofile",
                "--norc",
                "-eo",
                "pipefail",
                "-c",
                "true | tee /dev/null",
            ],
            capture_output=True,
            check=False,
        )
        self.assertEqual(succeeded.returncode, 0)

    def test_job_block_stops_before_the_next_job(self) -> None:
        workflow = """jobs:
  validation:
    name: Validation
  required:
    name: Required
    if: ${{ always() }}
"""

        self.assertEqual(
            workflow_job_block(workflow, "required"),
            "  required:\n    name: Required\n    if: ${{ always() }}",
        )

    def test_rust_toolchain_inputs_are_extracted_from_action_inputs(self) -> None:
        workflow = """steps:
  - uses: dtolnay/rust-toolchain@0123456789012345678901234567890123456789
    with:
      toolchain: 1.98.0
"""

        self.assertEqual(rust_toolchain_inputs(workflow), ["1.98.0"])

    def test_bun_version_inputs_are_extracted_from_action_inputs(self) -> None:
        workflow = """steps:
  - uses: oven-sh/setup-bun@0123456789012345678901234567890123456789
    with:
      bun-version: 1.4.0
"""

        self.assertEqual(bun_version_inputs(workflow), ["1.4.0"])

    def test_node_version_inputs_are_extracted_from_action_inputs(self) -> None:
        workflow = """steps:
  - uses: actions/setup-node@0123456789012345678901234567890123456789
    with:
      node-version: 24.20.0
"""

        self.assertEqual(node_version_inputs(workflow), ["24.20.0"])
        self.assertEqual(setup_node_version_inputs(workflow), [["24.20.0"]])

    def test_node_toolchain_validator_fails_closed_on_drift_and_extra_inputs(
        self,
    ) -> None:
        workflows = {
            "release.yml": """steps:
  - uses: actions/setup-node@0123456789012345678901234567890123456789
    with:
      node-version: 24.19.0
""",
            "vscode-ci.yml": """steps:
  - uses: actions/setup-node@0123456789012345678901234567890123456789
    with:
      node-version: 24.20.0
""",
            "unexpected.yml": """steps:
  - uses: actions/setup-node@0123456789012345678901234567890123456789
    with:
      node-version: 26.8.1
""",
        }

        failures = node_pin_failures(workflows)

        self.assertTrue(
            any("release.yml: expected 1 Node 24.20.0" in item for item in failures)
        )
        self.assertTrue(
            any("unexpected.yml: unexpected Node setup input" in item for item in failures)
        )

    def test_unrelated_node_version_cannot_mask_an_unpinned_setup_step(self) -> None:
        workflows = {
            "release.yml": """steps:
  - uses: actions/setup-node@0123456789012345678901234567890123456789
  - uses: example/action@0123456789012345678901234567890123456789
    with:
      node-version: 24.20.0
""",
            "vscode-ci.yml": """steps:
  - uses: actions/setup-node@0123456789012345678901234567890123456789
    with:
      node-version: 24.20.0
""",
        }

        failures = node_pin_failures(workflows)

        self.assertTrue(any("release.yml: expected 1" in item for item in failures))

    def test_bun_toolchain_pin_has_one_canonical_source(self) -> None:
        self.assertEqual(canonical_bun_version(self.ROOT), "1.4.0")
        docs_package = json.loads(
            (self.ROOT / "docs" / "package.json").read_text(encoding="utf-8")
        )
        self.assertEqual(docs_package.get("packageManager"), "bun@1.4.0")

        for name in EXPECTED_BUN_WORKFLOWS:
            workflow = (self.ROOT / ".github" / "workflows" / name).read_text(
                encoding="utf-8"
            )
            with self.subTest(workflow=name):
                self.assertEqual(bun_version_inputs(workflow), ["1.4.0"])

    def test_node_toolchain_pin_is_exact_and_scoped(self) -> None:
        workflow_dir = self.ROOT / ".github" / "workflows"
        workflows = {
            path.name: path.read_text(encoding="utf-8")
            for path in workflow_dir.iterdir()
            if path.suffix in {".yml", ".yaml"}
        }

        for name, expected_count in EXPECTED_NODE_WORKFLOW_INPUTS.items():
            with self.subTest(workflow=name):
                self.assertEqual(
                    node_version_inputs(workflows[name]),
                    [NODE_TOOLCHAIN] * expected_count,
                )
        for name, workflow in workflows.items():
            if name in EXPECTED_NODE_WORKFLOW_INPUTS:
                continue
            with self.subTest(workflow=name):
                self.assertEqual(node_version_inputs(workflow), [])

    def test_workflows_split_development_toolchain_from_msrv(self) -> None:
        workflows = {
            name: (self.ROOT / ".github" / "workflows" / name).read_text(
                encoding="utf-8"
            )
            for name in (
                "ci.yml",
                "gpui-ci.yml",
                "release.yml",
                "vscode-ci.yml",
            )
        }
        msrv_job = workflow_job_block(workflows["ci.yml"], "workspace-msrv")

        self.assertEqual(rust_toolchain_inputs(msrv_job), [MSRV_RUST_TOOLCHAIN])
        self.assertIn(
            "cargo check --workspace --all-targets --all-features", msrv_job
        )
        for name, workflow in workflows.items():
            ordinary_workflow = (
                workflow.replace(msrv_job, "", 1) if name == "ci.yml" else workflow
            )
            if name == "release.yml":
                desktop = workflow_job_block(workflow, "build-gpui")
                self.assertEqual(rust_toolchain_inputs(desktop), [DESKTOP_TOOLCHAIN])
                ordinary_workflow = workflow.replace(desktop, "", 1)
            with self.subTest(workflow=name):
                if name in NO_RUST_WORKFLOWS:
                    self.assertEqual(rust_toolchain_inputs(ordinary_workflow), [])
                else:
                    self.assertEqual(
                        set(rust_toolchain_inputs(ordinary_workflow)),
                        {DESKTOP_TOOLCHAIN if name == "gpui-ci.yml" else DEVELOPMENT_RUST_TOOLCHAIN},
                    )
        self.assertEqual(speed_failures(workflows), [])

        root_required = workflow_job_block(workflows["ci.yml"], "root-required")
        self.assertIn("workspace-msrv", root_required)
        self.assertIn("MSRV:", root_required)

    def test_root_fmt_repairs_json_before_fmt_check(self) -> None:
        root_justfile = (self.ROOT / "justfile").read_text(encoding="utf-8")

        self.assertIn("fmt: json-format", root_justfile)
        self.assertIn("fmt-check: json-format-check", root_justfile)

    def test_quality_workflows_push_main_without_cancelling_it(self) -> None:
        for name in ("ci.yml", "gpui-ci.yml", "vscode-ci.yml"):
            workflow = (self.ROOT / ".github" / "workflows" / name).read_text(
                encoding="utf-8"
            )
            self.assertEqual(
                workflow_event_values(workflow, "push", "branches"),
                {"main"},
                msg=f"{name} must run every main commit and no other branch push",
            )
            self.assertEqual(
                workflow_event_values(workflow, "pull_request", "branches"),
                {"main", "develop", "dev"},
            )
            self.assertIn(
                "cancel-in-progress: ${{ github.event_name == 'pull_request' }}",
                workflow,
            )
            for key in ("paths", "paths-ignore"):
                self.assertFalse(workflow_event_values(workflow, "pull_request", key))


if __name__ == "__main__":
    unittest.main()
