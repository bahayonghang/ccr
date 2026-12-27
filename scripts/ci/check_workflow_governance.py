#!/usr/bin/env python3
"""Fail closed on mutable GitHub Actions and hosted/local CI drift."""

from __future__ import annotations

import json
import re
import sys
from pathlib import Path

try:
    from scripts.common import REPO_ROOT
except ModuleNotFoundError:
    # pywin32 在 site-packages 注册了同名 namespace package `scripts`
    _scripts_dir = Path(__file__).resolve().parent
    while _scripts_dir.name != "scripts":
        _scripts_dir = _scripts_dir.parent
    sys.path.insert(0, str(_scripts_dir.parent))
    sys.modules.pop("scripts", None)
    from scripts.common import REPO_ROOT

from scripts.ci.ci_surface_policy import SURFACE_PATHS, is_readme, path_matches
from scripts.drift.check_dependency_drift import DESKTOP_TOOLCHAIN


WORKFLOW_DIR = REPO_ROOT / ".github" / "workflows"
SHA_RE = re.compile(r"^[0-9a-f]{40}$")
USES_RE = re.compile(r"^\s*-?\s*uses:\s*([^\s#]+)", re.MULTILINE)
RUST_TOOLCHAIN_RE = re.compile(r"^\s*toolchain:\s*([^\s#]+)", re.MULTILINE)
BUN_VERSION_RE = re.compile(r"^\s*bun-version:\s*([^\s#]+)", re.MULTILINE)
NODE_VERSION_RE = re.compile(r"^\s*node-version:\s*([^\s#]+)", re.MULTILINE)
SETUP_NODE_USES_RE = re.compile(
    r"^(?P<indent> *)(?P<sequence>-\s+)?uses:\s*actions/setup-node@[^\s#]+"
)
MAPPING_KEY_RE = re.compile(
    r"^(?P<indent> *)(?P<sequence>-\s+)?(?P<key>[A-Za-z_][A-Za-z0-9_-]*):(?P<value>.*)$"
)
SERIAL_TEST_RE = re.compile(r"#\[\s*(?:serial|serial_test::serial)(?:\([^]]*\))?\s*\]")
MAX_SERIAL_TESTS = 0
REQUIRED_BRANCHES = {"main", "develop", "dev"}
DEVELOPMENT_RUST_TOOLCHAIN = "1.98.0"
MSRV_RUST_TOOLCHAIN = "1.95.0"
QUALITY_WORKFLOWS = {
    "ci.yml": ("root", "root-required", "Root Workspace Required"),
    "gpui-ci.yml": ("gpui", "gpui-required", "GPUI Required"),
    "vscode-ci.yml": ("vscode", "vscode-required-gate", "VS Code Required"),
}
EXPECTED_BUN_WORKFLOWS = {"ci.yml"}
COMPILE_RUST_WORKFLOWS = {
    "ci.yml": DEVELOPMENT_RUST_TOOLCHAIN,
    "gpui-ci.yml": DESKTOP_TOOLCHAIN,
    "release.yml": DEVELOPMENT_RUST_TOOLCHAIN,
}
NO_RUST_WORKFLOWS = {"vscode-ci.yml"}
RUST_CACHE_ACTION = "Swatinem/rust-cache@d1527c8f67ef9af357290475d4af4b0fab8f12e0"
NODE_TOOLCHAIN = "24.20.0"
EXPECTED_NODE_WORKFLOW_INPUTS = {"ci.yml": 1, "release.yml": 1, "vscode-ci.yml": 1}
EXPECTED_CI_STEPS = (
    "version-check", "fmt-check", "omp-check", "harness-check", "copilot-check",
    "skill-pack-check",
    "lint-strict", "check-workspace", "test", "release", "audit",
    "ci-governance-check", "gpui-ci", "docs-check", "vscode-ci",
)


def duplicate_mapping_keys(text: str) -> list[tuple[int, str]]:
    """Detect duplicate keys in the workflow YAML subset without external packages."""
    seen_by_indent: dict[int, set[str]] = {}
    block_scalar_indent: int | None = None
    duplicates: list[tuple[int, str]] = []
    for line_number, raw_line in enumerate(text.splitlines(), start=1):
        if not raw_line.strip() or raw_line.lstrip().startswith("#"):
            continue
        indent = len(raw_line) - len(raw_line.lstrip(" "))
        if block_scalar_indent is not None:
            if indent > block_scalar_indent:
                continue
            block_scalar_indent = None
        match = MAPPING_KEY_RE.match(raw_line)
        if match is None:
            continue
        is_sequence_item = match.group("sequence") is not None
        effective_indent = indent + 2 if is_sequence_item else indent
        cutoff = effective_indent if is_sequence_item else effective_indent + 1
        for level in [level for level in seen_by_indent if level >= cutoff]:
            del seen_by_indent[level]
        key = match.group("key")
        seen = seen_by_indent.setdefault(effective_indent, set())
        if key in seen:
            duplicates.append((line_number, key))
        seen.add(key)
        if match.group("value").strip().startswith(("|", ">")):
            block_scalar_indent = effective_indent
    return duplicates


def workflow_event_values(text: str, event: str, key: str) -> set[str]:
    """Read a branches/paths sequence from the conventional workflow layout."""
    lines = text.splitlines()
    on_index = next((index for index, line in enumerate(lines) if line == "on:"), None)
    if on_index is None:
        return set()
    event_index: int | None = None
    for index in range(on_index + 1, len(lines)):
        line = lines[index]
        if line and not line.startswith(" "):
            break
        if line == f"  {event}:":
            event_index = index
            break
    if event_index is None:
        return set()
    key_index: int | None = None
    inline_value = ""
    for index in range(event_index + 1, len(lines)):
        line = lines[index]
        if line.startswith("  ") and not line.startswith("    ") and line.strip():
            break
        prefix = f"    {key}:"
        if line.startswith(prefix):
            key_index = index
            inline_value = line[len(prefix) :].strip()
            break
    if key_index is None:
        return set()
    if inline_value.startswith("[") and inline_value.endswith("]"):
        return {
            value.strip().strip("'\"")
            for value in inline_value[1:-1].split(",")
            if value.strip()
        }
    values: set[str] = set()
    for line in lines[key_index + 1 :]:
        if line.startswith("      - "):
            values.add(line.removeprefix("      - ").strip().strip("'\""))
            continue
        if line.strip() and not line.startswith("      "):
            break
    return values


def workflow_job_block(text: str, job_id: str) -> str:
    lines = text.splitlines()
    start = next(
        (index for index, line in enumerate(lines) if line == f"  {job_id}:"),
        None,
    )
    if start is None:
        return ""
    end = next(
        (
            index
            for index in range(start + 1, len(lines))
            if lines[index].startswith("  ")
            and not lines[index].startswith("    ")
            and lines[index].strip()
        ),
        len(lines),
    )
    return "\n".join(lines[start:end])


def rust_toolchain_inputs(text: str) -> list[str]:
    return RUST_TOOLCHAIN_RE.findall(text)


def bun_version_inputs(text: str) -> list[str]:
    return BUN_VERSION_RE.findall(text)


def node_version_inputs(text: str) -> list[str]:
    return NODE_VERSION_RE.findall(text)


def setup_node_version_inputs(text: str) -> list[list[str]]:
    """Return node-version inputs grouped by each actions/setup-node step."""
    lines = text.splitlines()
    inputs_by_step: list[list[str]] = []
    for index, line in enumerate(lines):
        match = SETUP_NODE_USES_RE.match(line)
        if match is None:
            continue
        uses_indent = len(match.group("indent"))
        step_indent = uses_indent if match.group("sequence") else max(uses_indent - 2, 0)
        end = len(lines)
        for candidate in range(index + 1, len(lines)):
            candidate_line = lines[candidate]
            if not candidate_line.strip() or candidate_line.lstrip().startswith("#"):
                continue
            candidate_indent = len(candidate_line) - len(candidate_line.lstrip(" "))
            if candidate_indent <= step_indent:
                end = candidate
                break
        inputs_by_step.append(node_version_inputs("\n".join(lines[index:end])))
    return inputs_by_step


def node_pin_failures(workflows: dict[str, str]) -> list[str]:
    failures: list[str] = []
    for name, expected_count in sorted(EXPECTED_NODE_WORKFLOW_INPUTS.items()):
        inputs = setup_node_version_inputs(workflows.get(name, ""))
        expected = [[NODE_TOOLCHAIN]] * expected_count
        if inputs != expected:
            failures.append(
                f"{name}: expected {expected_count} Node {NODE_TOOLCHAIN} setup "
                f"input(s); found {inputs or 'none'}"
            )
    for name, workflow in sorted(workflows.items()):
        if name in EXPECTED_NODE_WORKFLOW_INPUTS:
            continue
        inputs = setup_node_version_inputs(workflow)
        if inputs:
            failures.append(
                f"{name}: unexpected Node setup input outside governed workflows: "
                f"{inputs}"
            )
    return failures


def canonical_bun_version(root: Path = REPO_ROOT) -> str:
    package_path = root / "docs" / "package.json"
    package = json.loads(package_path.read_text(encoding="utf-8"))
    if not isinstance(package, dict):
        raise ValueError("docs/package.json must be an object")
    package_manager = str(package.get("packageManager") or "").strip()
    match = re.fullmatch(r"bun@(\d+\.\d+\.\d+)", package_manager)
    if match is None:
        raise ValueError(
            "docs/package.json#packageManager must be an exact bun@x.y.z pin"
        )
    return match.group(1)


def dependabot_update_fields(text: str) -> list[dict[str, str]]:
    """Read scalar update fields from the repository's conventional YAML layout."""
    updates: list[dict[str, str]] = []
    current: dict[str, str] | None = None
    in_updates = False
    for raw_line in text.splitlines():
        line = raw_line.split(" #", 1)[0].rstrip()
        if not line.strip() or line.lstrip().startswith("#"):
            continue
        if not in_updates:
            in_updates = line == "updates:"
            continue
        if not line.startswith(" "):
            break
        if line.startswith("  - "):
            current = {}
            updates.append(current)
            field = line[4:]
        elif line.startswith("    ") and not line.startswith("     "):
            field = line[4:]
        else:
            continue
        match = re.fullmatch(r"(package-ecosystem|directory):\s*(.*)", field)
        if current is not None and match is not None:
            current[match.group(1)] = match.group(2).strip().strip("'\"")
    return updates


def dependabot_failures(root: Path = REPO_ROOT) -> list[str]:
    config_path = root / ".github" / "dependabot.yml"
    try:
        text = config_path.read_text(encoding="utf-8")
    except (OSError, UnicodeError) as error:
        return [f".github/dependabot.yml: {error}"]
    failures = [
        f".github/dependabot.yml:{line}: duplicate YAML mapping key '{key}'"
        for line, key in duplicate_mapping_keys(text)
    ]
    updates = dependabot_update_fields(text)
    seen: set[tuple[str, str]] = set()
    for index, update in enumerate(updates, start=1):
        ecosystem = update.get("package-ecosystem", "")
        directory = update.get("directory", "")
        if not ecosystem or not directory:
            failures.append(f"Dependabot update {index}: missing ecosystem or directory")
            continue
        pair = (ecosystem, directory)
        if pair in seen:
            failures.append(f"duplicate Dependabot mapping: {ecosystem} {directory}")
        seen.add(pair)
    for ecosystem, directory in (
        ("github-actions", "/"),
        ("cargo", "/"),
        ("cargo", "/ccr-desktop"),
    ):
        if (ecosystem, directory) not in seen:
            failures.append(f"missing Dependabot mapping: {ecosystem} {directory}")
        if ecosystem == "cargo" and not (root / directory.lstrip("/") / "Cargo.lock").is_file():
            failures.append(f"Dependabot {directory}: Cargo.lock is missing")
    for directory, ecosystem, lockfile, other_lock in (
        ("/docs", "bun", "bun.lock", "package-lock.json"),
        ("/ccr-vscode", "npm", "package-lock.json", "bun.lock"),
    ):
        matches = [update for update in updates if update.get("directory") == directory]
        if len(matches) != 1 or matches[0].get("package-ecosystem") != ecosystem:
            failures.append(f"Dependabot {directory}: expected exactly one {ecosystem} mapping")
        package_dir = root / directory.lstrip("/")
        if not (package_dir / lockfile).is_file():
            failures.append(f"Dependabot {directory}: {lockfile} is missing")
        if (package_dir / other_lock).is_file():
            failures.append(f"Dependabot {directory}: conflicting lockfile {other_lock}")
        try:
            if ecosystem == "bun":
                canonical_bun_version(root)
                continue
            manifest = json.loads((package_dir / "package.json").read_text(encoding="utf-8"))
            if not isinstance(manifest, dict):
                raise ValueError("package.json must be an object")
        except (OSError, UnicodeError, json.JSONDecodeError, ValueError) as error:
            failures.append(f"Dependabot {directory}: {error}")
            continue
        manager = str(manifest.get("packageManager") or "").strip()
        if manager and manager.split("@", 1)[0] != "npm":
            failures.append(f"Dependabot {directory}: packageManager must use npm when declared")
    return failures


def recipe_block(text: str, name: str) -> str:
    match = re.search(rf"^{re.escape(name)}:[^\n]*\n(?:[ \t]+[^\n]*\n|\n)*", text, re.MULTILINE)
    return match.group(0).rstrip() + "\n" if match else ""


def local_aggregate_failures(justfile: str) -> list[str]:
    failures = []
    for platform in ("windows", "linux", "macos"):
        block = recipe_block(justfile, f"_ci-timed-{platform}")
        if platform == "windows":
            steps = re.findall(r'Name\s*=\s*"([^"]+)"', block)
        else:
            line = re.search(r"^    steps=\(([^\n]+)\)", block, re.MULTILINE)
            steps = re.findall(r'"([^"]+)"', line.group(1)) if line else []
        if tuple(steps) != EXPECTED_CI_STEPS:
            failures.append(f"local {platform} CI must use the ordered check-only steps: {', '.join(EXPECTED_CI_STEPS)}")
    for gate in ("ci", "audit"):
        command = f"just --justfile ccr-desktop/justfile desktop-{gate}" + "{{ desktop_exit }}"
        if recipe_commands(justfile, f"gpui-{gate}") != [command]:
            failures.append(f"gpui-{gate} must dispatch to the complete desktop-{gate} recipe")
    for recipe in ("test", "test-all", "coverage-rust"):
        block = recipe_block(justfile, recipe)
        if "--skip export_bindings" not in block:
            failures.append(f"{recipe} must leave binding exports to the transaction guard")
    return failures


def recipe_commands(text: str, name: str) -> list[str]:
    return [
        line.strip().removeprefix("@")
        for line in recipe_block(text, name).splitlines()[1:]
        if line.strip() and not line.lstrip().startswith("#")
    ]


def desktop_gate_failures(desktop: str) -> list[str]:
    failures: list[str] = []
    steps = ("fmt-check", "check", "lint", "test", "build")
    if recipe_commands(desktop, "desktop-ci") != [
        "just desktop-" + step + "{{native_exit}}" for step in steps
    ]:
        failures.append("desktop-ci must run format check, check, lint, test and release build in order")
    cargo = "{{python}} scripts/desktop.py cargo "
    for recipe, command in (
        ("fmt-check", "fmt --all -- --check"),
        ("check", "check --locked --all-targets"),
        ("lint", "clippy --locked --all-targets -- -D warnings"),
        ("test", "test --locked -- --skip export_bindings"),
        ("build", "build --locked --release --bin ccr-gpui"),
        ("audit", "audit --file Cargo.lock"),
    ):
        if cargo + command + "{{native_exit}}" not in recipe_commands(desktop, f"desktop-{recipe}"):
            failures.append(f"desktop-{recipe} is missing its required Cargo command: {command}")
    return failures


def local_gate_failures(justfile: str, vscode_justfile: str, scripts: dict[str, str]) -> list[str]:
    """Keep the aggregate's leaf checks connected to their real validators."""
    failures: list[str] = []
    required_commands = {
        "ci": ["just _ci-timed-{{os()}}"],
        "omp-check": ["bun test scripts/trellis/omp-context.test.ts"],
        "harness-check": ["just _harness-check-{{os()}}"],
        "copilot-check": [
            "node --test scripts/quality/check-copilot-assets.test.mjs",
            "node scripts/quality/check-copilot-assets.mjs",
        ],
        "skill-pack-check": ["just _skill-pack-check-{{os()}}"],
        "audit": [
            "just _ensure-cargo-audit-{{os()}}",
            "cargo audit --file Cargo.lock",
            "just gpui-audit",
        ],
        "docs-check": [
            "cd docs && bun install --frozen-lockfile && bun run audit && bun run build",
            "just doc-hygiene-check",
        ],
        "vscode-ci": ["just _vscode-run ci"],
    }
    for platform in ("windows", "linux", "macos"):
        python = "python" if platform == "windows" else "python3"
        required_commands[f"_harness-check-{platform}"] = [
            f"{python} -m unittest scripts.quality.test_check_harness_contracts",
            f"{python} scripts/quality/check_harness_contracts.py",
        ]
        required_commands[f"_skill-pack-check-{platform}"] = [
            f"{python} -m unittest scripts.quality.test_check_ccr_cli_skill",
            f"{python} scripts/quality/check_ccr_cli_skill.py",
        ]
        prerequisite = recipe_block(justfile, f"_ensure-cargo-audit-{platform}")
        if not prerequisite or "exit 1" not in prerequisite or re.search(
            r"^\s*(?:@|sudo\s+)?cargo(?:\s+\S+)?\s+(?:install|binstall)\b",
            prerequisite, re.MULTILINE,
        ):
            failures.append(f"{platform} audit prerequisite must fail without installing global tools")
    for recipe, commands in required_commands.items():
        actual = recipe_commands(justfile, recipe)
        cursor = 0
        for command in commands:
            try:
                cursor = actual.index(command, cursor) + 1
            except ValueError:
                failures.append(f"{recipe} is missing its ordered check: {command}")
    extension_ci = recipe_block(vscode_justfile, "ci").splitlines()
    if not extension_ci or extension_ci[0] != "ci: install lint test build":
        failures.append("VS Code CI must install, lint, test, and build the final package")
    if "npm run package" not in recipe_commands(vscode_justfile, "build"):
        failures.append("VS Code build must use the validated package script")
    if not re.search(
        r"^_vscode-run recipe:\n    just --justfile {{CCR_VSCODE_JUSTFILE}} {{recipe}}$",
        justfile, re.MULTILINE,
    ) or 'CCR_VSCODE_JUSTFILE := "ccr-vscode/justfile"' not in justfile:
        failures.append("vscode-ci must dispatch to the extension justfile")
    if scripts.get("package") != "npm run build:package && vsce package --no-dependencies -o ccr-vscode.vsix && npm run check:vsix":
        failures.append("VS Code package must validate the final VSIX after packaging")
    if scripts.get("check:vsix") != "node scripts/check-package-files.mjs --vsix ccr-vscode.vsix":
        failures.append("VS Code check:vsix must inspect the delivered ccr-vscode.vsix")
    return failures


def hosted_gate_failures(workflows: dict[str, str], bun_version: str | None) -> list[str]:
    failures: list[str] = []
    root = workflow_job_block(workflows.get("ci.yml", ""), "workspace-quality")
    if bun_version is None or bun_version_inputs(root) != [bun_version] or "uses: oven-sh/setup-bun@" not in root:
        failures.append("root workspace-quality must install canonical Bun for OMP tests")
    if setup_node_version_inputs(root) != [[NODE_TOOLCHAIN]]:
        failures.append("root workspace-quality must install pinned Node for Copilot tests")
    for gate in ("omp-check", "harness-check", "copilot-check", "skill-pack-check", "docs-check"):
        if f"run: just {gate}" not in root:
            failures.append(f"root workspace-quality is missing {gate}")
    audit = workflow_job_block(workflows.get("ci.yml", ""), "security-audit")
    if "run: cargo audit --file Cargo.lock" not in audit:
        failures.append("hosted security-audit must check Cargo.lock")
    gpui = workflows.get("gpui-ci.yml", "")
    if f"RUSTUP_TOOLCHAIN: {DESKTOP_TOOLCHAIN}" not in gpui:
        failures.append("gpui-ci.yml: Rust cache and desktop must use the same toolchain")
    for job_id, command in (("gpui-validation", "gpui-ci"), ("gpui-audit", "gpui-audit")):
        job = workflow_job_block(gpui, job_id)
        if rust_toolchain_inputs(job) != [DESKTOP_TOOLCHAIN] or "uses: dtolnay/rust-toolchain@" not in job:
            failures.append(f"{job_id}: must install Rust {DESKTOP_TOOLCHAIN}")
        for required in (
            "needs: changes",
            "if: needs.changes.outputs.relevant == 'true'",
            "install_prebuilt_tool.sh just",
            f"run: just {command}",
        ):
            if required not in job:
                failures.append(f"{job_id}: missing {required}")
    validation = workflow_job_block(gpui, "gpui-validation")
    for required in (
        "runs-on: ${{ matrix.os }}", "fail-fast: false", "ubuntu-24.04", "windows-2025", "macos-15",
        "components: clippy,rustfmt", "libfontconfig1-dev", "libfreetype-dev", "libxkbcommon-dev",
        "libxkbcommon-x11-dev", "libwayland-dev", "libxcb1-dev",
    ):
        if required not in validation:
            failures.append(f"gpui-validation: missing {required}")
    gate = workflow_job_block(gpui, "gpui-required")
    for required in (
        "needs: [changes, gpui-validation, gpui-audit]",
        "DETECTION: ${{ needs.changes.result }}",
        "RELEVANT: ${{ needs.changes.outputs.relevant }}",
        "VALIDATION: ${{ needs.gpui-validation.result }}",
        "AUDIT: ${{ needs.gpui-audit.result }}",
    ):
        if required not in gate:
            failures.append(f"gpui-required: missing {required}")
    release = workflows.get("release.yml", "")
    version = workflow_job_block(release, "version")
    if "bash scripts/version/version-sync.sh --check" not in version or '"$GITHUB_REF_NAME" != "v$version"' not in version:
        failures.append("release.yml: verify the tag and all package versions before publishing")
    if "needs: version" not in workflow_job_block(release, "build-and-release"):
        failures.append("release.yml: CLI uploads must wait for the version check")
    desktop = workflow_job_block(release, "build-gpui")
    if rust_toolchain_inputs(desktop) != [DESKTOP_TOOLCHAIN]:
        failures.append(f"build-gpui: must install Rust {DESKTOP_TOOLCHAIN}")
    for required in (
        "needs: [version, build-and-release]", "runs-on: ${{ matrix.os }}",
        "ubuntu-24.04", "windows-2025", "macos-15", "linux-x86_64", "windows-amd64", "darwin-arm64",
        f"RUSTUP_TOOLCHAIN: {DESKTOP_TOOLCHAIN}", "workspaces: ccr-desktop", "libxkbcommon-x11-dev",
        "install_prebuilt_tool.sh just", "run: just gpui-package",
        "ARCHIVE: ccr-gpui-${{ needs.version.outputs.version }}-${{ matrix.platform }}.zip",
        'shasum -a 256 "$ARCHIVE"', 'sha256sum "$ARCHIVE"', "fail_on_unmatched_files: true",
        "ccr-desktop/target/package/${{ env.ARCHIVE }}\n", "ccr-desktop/target/package/${{ env.ARCHIVE }}.sha256",
    ):
        if required not in desktop:
            failures.append(f"build-gpui: missing {required.strip()}")
    if "needs: [version, build-and-release, build-vscode, build-gpui]" not in workflow_job_block(release, "post-release"):
        failures.append("release.yml: the summary must wait for GPUI packages")
    if "ccr-ui" in release or "tauri-apps/" in release or "build-tauri:" in release:
        failures.append("release.yml: the retired desktop must not be built or uploaded")
    vscode = workflow_job_block(workflows.get("vscode-ci.yml", ""), "vscode-required")
    if "run: just vscode-ci" not in vscode:
        failures.append("hosted VS Code validation must invoke the final VSIX validation chain")
    return failures


def speed_failures(workflows: dict[str, str]) -> list[str]:
    """Keep the hosted speed contract from drifting back to cold compiles."""
    failures: list[str] = []
    pr_cancel = "cancel-in-progress: ${{ github.event_name == 'pull_request' }}"
    pr_group = "group: ${{ github.workflow }}-${{ github.event.pull_request.number || github.ref }}"
    for name in QUALITY_WORKFLOWS:
        text = workflows.get(name, "")
        if pr_cancel not in text or pr_group not in text:
            failures.append(
                f"{name}: pull requests must cancel superseded runs without cancelling main"
            )
        if "install_prebuilt_tool.sh" not in text:
            failures.append(f"{name}: hosted tools must be downloaded prebuilt")
        if re.search(r"\b(?:cargo|go) install\b", text):
            failures.append(f"{name}: hosted workflows must not compile tools from source")
    for name in NO_RUST_WORKFLOWS:
        text = workflows.get(name, "")
        if "dtolnay/rust-toolchain@" in text or RUST_CACHE_ACTION in text:
            failures.append(f"{name}: this job does not compile Rust and must not restore a Rust cache")
    for name in COMPILE_RUST_WORKFLOWS:
        text = workflows.get(name, "")
        caches = text.count(RUST_CACHE_ACTION)
        if caches == 0:
            failures.append(f"{name}: Rust jobs must use the dependency cache")
        if text.count("cache-all-crates: false") != caches or text.count("cache-bin: false") != caches:
            failures.append(f"{name}: Rust cache must store dependency crates only")
        if text.count("cache-on-failure: true") != caches:
            failures.append(f"{name}: Rust cache must be saved when the job fails")
    for name, job_id in (("ci.yml", "security-audit"), ("gpui-ci.yml", "gpui-audit")):
        audit = workflow_job_block(workflows.get(name, ""), job_id)
        if RUST_CACHE_ACTION in audit:
            failures.append(f"{name}: {job_id} does not compile the workspace")
        if "install_prebuilt_tool.sh cargo-audit" not in audit:
            failures.append(f"{name}: {job_id} must download the prebuilt auditor")
    validation = workflow_job_block(workflows.get("gpui-ci.yml", ""), "gpui-validation")
    if RUST_CACHE_ACTION not in validation or "workspaces: ccr-desktop" not in validation:
        failures.append("gpui-ci.yml: cache the independent ccr-desktop workspace")
    release = workflows.get("release.yml", "")
    if "cancel-in-progress: false" not in release:
        failures.append("release.yml: a release tag must run to completion")
    if pr_cancel in release:
        failures.append("release.yml: release runs must not use pull-request cancellation")
    vscode_release = workflow_job_block(release, "build-vscode")
    if "needs: version" not in vscode_release:
        failures.append("release.yml: VS Code release must wait only for version validation")
    root = workflow_job_block(workflows.get("ci.yml", ""), "workspace-quality")
    if "path: ~/.bun/install/cache" not in root or "hashFiles('docs/bun.lock')" not in root:
        failures.append("ci.yml: cache the Bun download cache using the docs lockfile")
    vscode = workflows.get("vscode-ci.yml", "")
    if "cache: npm" not in vscode or "cache-dependency-path: ccr-vscode/package-lock.json" not in vscode:
        failures.append("vscode-ci.yml: setup-node must cache the extension lockfile")
    return failures


def check_relevance_failures(paths: dict[str, tuple[str, ...]]) -> list[str]:
    required = {
        "root": (
            "AGENTS.md", ".trellis/workflow.md",
            ".github/skills/ccr-gate-recovery/SKILL.md",
            "skills/ccr-cli/SKILL.md",
            "skills/ccr-cli/README.md",
            "skills/ccr-cli/manifest.json",
            "scripts/trellis/omp-context.test.ts",
            "scripts/quality/check_harness_contracts.py",
            "scripts/quality/test_check_harness_contracts.py",
            "scripts/quality/check_ccr_cli_skill.py",
            "scripts/quality/test_check_ccr_cli_skill.py",
            "scripts/quality/check-copilot-assets.mjs",
            "scripts/quality/check-copilot-assets.test.mjs",
            ".github/copilot-instructions.md", ".github/instructions/rust.instructions.md",
            ".github/prompts/rust-change.prompt.md", ".github/agents/reviewer.agent.md",
            "docs/agents/harnesses.md", "docs/en/agents/harnesses.md",
            "docs/guide/github-copilot-workspace.md", "docs/en/guide/github-copilot-workspace.md",
            "ccr-desktop/Cargo.toml", "ccr-desktop/Cargo.lock",
            "ccr-desktop/rust-toolchain.toml", "ccr-desktop/justfile",
            "docs/package.json", "docs/bun.lock", "docs/justfile",
            "docs/scripts/audit-docs.mjs", "docs/scripts/audit-docs.test.mjs", "docs/.vitepress/config.mjs",
            "ccr-vscode/package.json", "ccr-vscode/package-lock.json", "ccr-vscode/justfile",
        ),
        "gpui": (
            "ccr-desktop/Cargo.toml", "ccr-desktop/Cargo.lock", "ccr-desktop/rust-toolchain.toml",
            "ccr-desktop/.cargo/config.toml", "ccr-desktop/.cargo/audit.toml",
            "ccr-desktop/src/main.rs", "ccr-desktop/tests/native_ui.rs",
            "ccr-desktop/scripts/desktop.py", "ccr-desktop/justfile",
            "crates/ccr-app/Cargo.toml", "Cargo.toml", ".cargo/config.toml", "justfile",
            ".github/workflows/gpui-ci.yml",
            "scripts/ci/install_prebuilt_tool.py",
            "scripts/ci/install_prebuilt_tool.sh",
        ),
        "vscode": (
            "ccr-vscode/scripts/check-package-files.mjs",
            "ccr-vscode/scripts/check-package-files.test.mjs",
            "ccr-vscode/.vscodeignore",
            "scripts/ci/install_prebuilt_tool.py",
            "scripts/ci/install_prebuilt_tool.sh",
        ),
    }
    for surface in paths:
        required[surface] = (*required.get(surface, ()),
            "scripts/ci/ci_surface_policy.py", "scripts/ci/check_workflow_governance.py",
            "scripts/ci/test_check_workflow_governance.py")
    return [
        f"{surface} relevance omits check input: {path}"
        for surface, inputs in required.items()
        for path in inputs
        if is_readme(path) or not path_matches(path, paths.get(surface, ()))
    ]


def main() -> int:
    failures: list[str] = []
    workflow_paths = sorted(
        path for path in WORKFLOW_DIR.iterdir() if path.suffix in {".yml", ".yaml"}
    )
    workflows = {
        path.name: path.read_text(encoding="utf-8") for path in workflow_paths
    }
    required = {*QUALITY_WORKFLOWS, "release.yml"}
    missing = sorted(required - workflows.keys())
    if missing:
        failures.append(f"missing workflows: {', '.join(missing)}")

    bun_version: str | None = None
    try:
        bun_version = canonical_bun_version()
    except (OSError, UnicodeError, json.JSONDecodeError, ValueError) as error:
        failures.append(f"canonical Bun pin is invalid: {error}")

    for name in sorted(required & workflows.keys()):
        workflow = workflows[name]
        ordinary_workflow = workflow
        if name == "ci.yml":
            msrv_job = workflow_job_block(workflow, "workspace-msrv")
            if not msrv_job:
                failures.append("ci.yml: missing explicit workspace-msrv job")
            else:
                if rust_toolchain_inputs(msrv_job) != [MSRV_RUST_TOOLCHAIN]:
                    failures.append(
                        "ci.yml: workspace-msrv must use exactly Rust 1.95.0"
                    )
                if "cargo check --workspace --all-targets --all-features" not in msrv_job:
                    failures.append(
                        "ci.yml: workspace-msrv must check all workspace targets and features"
                    )
                ordinary_workflow = workflow.replace(msrv_job, "", 1)
        elif name == "release.yml":
            desktop_job = workflow_job_block(workflow, "build-gpui")
            ordinary_workflow = workflow.replace(desktop_job, "", 1)
        ordinary_toolchains = rust_toolchain_inputs(ordinary_workflow)
        if name in NO_RUST_WORKFLOWS:
            if ordinary_toolchains:
                failures.append(
                    f"{name}: must not install Rust; found {', '.join(ordinary_toolchains)}"
                )
        elif name in COMPILE_RUST_WORKFLOWS:
            expected = COMPILE_RUST_WORKFLOWS[name]
            if not ordinary_toolchains:
                failures.append(f"{name}: missing Rust {expected} toolchain input")
            unexpected_toolchains = sorted(
                {
                    toolchain
                    for toolchain in ordinary_toolchains
                    if toolchain != expected
                }
            )
            if unexpected_toolchains:
                failures.append(
                    f"{name}: ordinary Rust jobs must use {expected}; "
                    f"found {', '.join(unexpected_toolchains)}"
                )

    action_count = 0
    for name, text in sorted(workflows.items()):
        for line_number, key in duplicate_mapping_keys(text):
            failures.append(f"{name}:{line_number}: duplicate YAML mapping key '{key}'")
        for reference in USES_RE.findall(text):
            if reference.startswith("./"):
                continue
            if "@" not in reference:
                failures.append(f"{name}: non-local action ref is missing an immutable SHA: {reference}")
                continue
            action, ref = reference.rsplit("@", maxsplit=1)
            action_count += 1
            if not SHA_RE.fullmatch(ref):
                failures.append(f"{name}: mutable action ref {action}@{ref}")

    for name, (surface, gate_id, context_name) in QUALITY_WORKFLOWS.items():
        text = workflows.get(name, "")
        branches = workflow_event_values(text, "pull_request", "branches")
        if branches != REQUIRED_BRANCHES:
            failures.append(f"{name}: pull_request branches must cover main/develop/dev")
        if any(workflow_event_values(text, "pull_request", key) for key in ("paths", "paths-ignore")):
            failures.append(
                f"{name}: pull_request paths must be delegated to the required-check relevance job"
            )
        if not SURFACE_PATHS.get(surface):
            failures.append(f"{name}: missing path policy for CI surface {surface}")
        if f"--surface {surface}" not in text:
            failures.append(f"{name}: missing relevance detection for CI surface {surface}")
        push_branches = workflow_event_values(text, "push", "branches")
        if push_branches != {"main"}:
            failures.append(f"{name}: quality workflows must push only main, found {sorted(push_branches)}")
        gate = workflow_job_block(text, gate_id)
        if not gate:
            failures.append(f"{name}: missing stable required gate {gate_id}")
        else:
            if f"name: {context_name}" not in gate:
                failures.append(f"{name}: required context must be named {context_name}")
            if "if: ${{ always() }}" not in gate:
                failures.append(f"{name}: required context must run with always()")
            if "needs:" not in gate or "changes" not in gate:
                failures.append(f"{name}: required context must depend on change detection")

    root_workflow = workflows.get("ci.yml", "")
    for runner in ("ubuntu-24.04", "windows-2025", "macos-15"):
        if runner not in root_workflow:
            failures.append(f"ci.yml: root workspace runner coverage missing {runner}")
    root_required = workflow_job_block(root_workflow, "root-required")
    if "workspace-msrv" not in root_required or "MSRV:" not in root_required:
        failures.append("ci.yml: root-required must fail closed on workspace-msrv")

    if bun_version is not None:
        for name in sorted(EXPECTED_BUN_WORKFLOWS):
            inputs = bun_version_inputs(workflows.get(name, ""))
            if inputs != [bun_version]:
                failures.append(
                    f"{name}: expected exactly one Bun {bun_version} setup input; "
                    f"found {inputs or 'none'}"
                )
        for name, workflow in sorted(workflows.items()):
            if name in EXPECTED_BUN_WORKFLOWS:
                continue
            inputs = bun_version_inputs(workflow)
            if inputs:
                failures.append(
                    f"{name}: unexpected Bun setup input outside governed workflows: "
                    f"{inputs}"
                )

    failures.extend(node_pin_failures(workflows))

    all_workflows = "\n".join(workflows.values())

    justfile = (REPO_ROOT / "justfile").read_text(encoding="utf-8")
    failures.extend(local_aggregate_failures(justfile))
    desktop = (REPO_ROOT / "ccr-desktop/justfile").read_text(encoding="utf-8")
    failures.extend(desktop_gate_failures(desktop))
    vscode_justfile = (REPO_ROOT / "ccr-vscode/justfile").read_text(encoding="utf-8")
    vscode_scripts = json.loads((REPO_ROOT / "ccr-vscode/package.json").read_text(encoding="utf-8"))["scripts"]
    failures.extend(local_gate_failures(justfile, vscode_justfile, vscode_scripts))
    failures.extend(hosted_gate_failures(workflows, bun_version))
    failures.extend(check_relevance_failures(SURFACE_PATHS))
    failures.extend(speed_failures(workflows))
    forbidden = "--test-threads=1"
    if forbidden in justfile or forbidden in desktop or forbidden in all_workflows:
        failures.append("global --test-threads=1 remains in justfile or hosted workflows")
    for recipe in (
        "ci-governance-check:",
        "workflow-governance-check:",
        "dependency-governance-check:",
        "coverage-rust:",
        "gpui-ci:",
        "gpui-audit:",
        "docs-check:",
        "vscode-ci:",
    ):
        if recipe not in justfile:
            failures.append(f"missing local recipe: {recipe[:-1]}")
    if "--overall 70 --gateway 85" not in justfile:
        failures.append("70% overall / 85% security-gateway coverage policy is missing")
    if "--test-coverage-lines=70" not in vscode_justfile:
        failures.append("VS Code 70% line-coverage policy is missing")

    serial_tests = 0
    for source_root in (REPO_ROOT / "crates", REPO_ROOT / "ccr-desktop/src", REPO_ROOT / "ccr-desktop/tests"):
        for source in source_root.rglob("*.rs"):
            serial_tests += len(SERIAL_TEST_RE.findall(source.read_text(encoding="utf-8")))
    if serial_tests > MAX_SERIAL_TESTS:
        failures.append(
            f"serial-only test annotations {serial_tests} exceed target {MAX_SERIAL_TESTS}"
        )
    failures.extend(dependabot_failures())

    if failures:
        print("CI governance check failed:", file=sys.stderr)
        for failure in failures:
            print(f"  - {failure}", file=sys.stderr)
        return 1
    print(f"CI governance check passed ({action_count} immutable action references)")
    print(f"Serial-only test annotations: {serial_tests} (target: {MAX_SERIAL_TESTS})")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
