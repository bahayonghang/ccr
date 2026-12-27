#!/usr/bin/env python3
"""Validate root/GPUI dependency drift, exception metadata, and MSRV pinning."""

from __future__ import annotations

import argparse
import datetime as dt
import json
import re
import sys
import tomllib
from pathlib import Path
from typing import Any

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


ALLOWLIST = "scripts/drift/dependency-drift-allowlist.json"
EXPECTED_MSRV = "1.95"
EXPECTED_TOOLCHAIN = "1.98.0"
# GPUI 独立工作区有自己的锁文件和工具链，不能继承根工作区的 MSRV。
DESKTOP_CARGO = "ccr-desktop/Cargo.toml"
DESKTOP_TOOLCHAIN_FILE = "ccr-desktop/rust-toolchain.toml"
DESKTOP_MSRV = "1.100"
DESKTOP_TOOLCHAIN = "1.100.1"
INTERNAL_UMBRELLA_ALLOWLIST: frozenset[str] = frozenset()


def load_toml(path: Path) -> dict[str, Any]:
    with path.open("rb") as handle:
        return tomllib.load(handle)


def dependency_versions(section: dict[str, Any]) -> dict[str, str]:
    versions: dict[str, str] = {}
    for name, value in section.items():
        if isinstance(value, str):
            versions[name] = value
        elif isinstance(value, dict) and isinstance(value.get("version"), str):
            versions[name] = value["version"]
    return versions


def _version_base(requirement: str) -> str:
    # 只比较明确声明的完整版本；不把范围、通配符或其他补丁版本视作相同。
    value = requirement.strip()
    match = re.fullmatch(r"[=^]\s*(\d+\.\d+\.\d+(?:[-+][\w.+-]+)?)", value)
    return match[1] if match else value


def validate_exceptions(
    root_deps: dict[str, str], desktop_deps: dict[str, str], allowlist: Path
) -> tuple[dict[str, dict[str, str]], list[str]]:
    payload = json.loads(allowlist.read_text(encoding="utf-8"))
    max_active = payload.get("max_active_exceptions")
    entries = payload.get("exceptions")
    failures: list[str] = []
    if not isinstance(max_active, int) or max_active < 0:
        failures.append("max_active_exceptions must be a non-negative integer")
        max_active = 0
    if not isinstance(entries, list):
        return {}, failures + ["exceptions must be an array"]
    if len(entries) > max_active:
        failures.append(f"active exceptions {len(entries)} exceed target {max_active}")

    today = dt.datetime.now(dt.timezone.utc).date()
    result: dict[str, dict[str, str]] = {}
    for index, raw in enumerate(entries):
        if not isinstance(raw, dict):
            failures.append(f"exception[{index}] must be an object")
            continue
        values = {key: raw.get(key) for key in ("dependency", "owner", "rationale", "expires")}
        for key, value in values.items():
            if not isinstance(value, str) or not value.strip():
                failures.append(f"exception[{index}].{key} must be a non-empty string")
        name = values["dependency"]
        if not isinstance(name, str) or not name:
            continue
        if name in result:
            failures.append(f"duplicate exception: {name}")
            continue
        try:
            expiry = dt.date.fromisoformat(str(values["expires"]))
            if expiry < today:
                failures.append(f"exception '{name}' expired on {expiry.isoformat()}")
        except ValueError:
            failures.append(f"exception '{name}' has invalid ISO expiry")
        if name not in root_deps or name not in desktop_deps:
            failures.append(f"exception '{name}' no longer maps to a repeated dependency")
        elif _version_base(root_deps[name]) == _version_base(desktop_deps[name]):
            failures.append(f"exception '{name}' is stale because versions now match")
        result[name] = {key: str(value) for key, value in values.items()}
    return result, failures


def validate_msrv(root: Path = REPO_ROOT) -> list[str]:
    failures: list[str] = []
    for manifest in sorted((root / "crates").glob("*/Cargo.toml")):
        package = load_toml(manifest).get("package", {})
        actual = package.get("rust-version")
        if actual != EXPECTED_MSRV:
            failures.append(
                f"{manifest.relative_to(root).as_posix()} rust-version={actual!r}, expected {EXPECTED_MSRV!r}"
            )
    channel = load_toml(root / "rust-toolchain.toml").get("toolchain", {}).get(
        "channel"
    )
    if channel != EXPECTED_TOOLCHAIN:
        failures.append(
            f"rust-toolchain.toml channel={channel!r}, expected {EXPECTED_TOOLCHAIN!r}"
        )
    failures.extend(validate_desktop_pin(root))
    return failures


def validate_desktop_pin(root: Path = REPO_ROOT) -> list[str]:
    """独立 GPUI 桌面 workspace 的显式例外：自有 MSRV 与工具链，缺失文件同样失败。"""
    failures: list[str] = []
    for relative, section, key, expected in (
        (DESKTOP_CARGO, "package", "rust-version", DESKTOP_MSRV),
        (DESKTOP_TOOLCHAIN_FILE, "toolchain", "channel", DESKTOP_TOOLCHAIN),
    ):
        path = root / relative
        if not path.is_file():
            failures.append(f"{relative} is missing")
            continue
        actual = load_toml(path).get(section, {}).get(key)
        if actual != expected:
            failures.append(f"{relative} {key}={actual!r}, expected {expected!r}")
    return failures


def declares_dependency(payload: Any, dependency: str) -> bool:
    if not isinstance(payload, dict):
        return False
    for key, value in payload.items():
        if key in {"dependencies", "dev-dependencies", "build-dependencies"}:
            if isinstance(value, dict) and dependency in value:
                return True
        if declares_dependency(value, dependency):
            return True
    return False


def internal_umbrella_dependents(root: Path = REPO_ROOT) -> list[str]:
    dependents: list[str] = []
    for manifest in sorted((root / "crates").glob("*/Cargo.toml")):
        relative = manifest.relative_to(root).as_posix()
        if relative == "crates/ccr/Cargo.toml" or relative in INTERNAL_UMBRELLA_ALLOWLIST:
            continue
        if declares_dependency(load_toml(manifest), "ccr"):
            dependents.append(relative)
    return dependents


def check_dependency_drift(root: Path = REPO_ROOT, *, verbose: bool = False) -> list[str]:
    workspace = load_toml(root / "Cargo.toml").get("workspace", {})
    desktop = load_toml(root / DESKTOP_CARGO)
    if not isinstance(workspace.get("dependencies"), dict):
        return ["Cargo.toml requires [workspace.dependencies]"]
    if not isinstance(desktop.get("dependencies"), dict):
        return [f"{DESKTOP_CARGO} requires [dependencies]"]
    root_deps = dependency_versions(workspace["dependencies"])
    desktop_deps = dependency_versions(desktop["dependencies"])
    exceptions, failures = validate_exceptions(root_deps, desktop_deps, root / ALLOWLIST)
    repeated = sorted(root_deps.keys() & desktop_deps.keys())
    drifts: list[str] = []
    for name in repeated:
        if _version_base(root_deps[name]) == _version_base(desktop_deps[name]):
            continue
        detail = f"{name} root={root_deps[name]} gpui={desktop_deps[name]}"
        if name not in exceptions:
            failures.append(detail)
        else:
            drifts.append(detail)
    if verbose:
        print(f"Repeated dependencies checked: {len(repeated)}")
        print(f"Active exceptions: {len(exceptions)}")
        for drift in drifts:
            print(f"  - {drift}")
    return failures


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--verbose", "-v", action="store_true")
    args = parser.parse_args()

    failures = validate_msrv()
    # 缺少桌面清单时 validate_desktop_pin 已报错；其他工具链错误不影响依赖检查。
    if (REPO_ROOT / DESKTOP_CARGO).is_file():
        failures.extend(check_dependency_drift(verbose=args.verbose))
    for manifest in internal_umbrella_dependents():
        failures.append(
            f"internal crate depends on umbrella ccr facade: {manifest}; use the owning domain crate"
        )

    if failures:
        print("Root/GPUI dependency governance check failed:", file=sys.stderr)
        for failure in failures:
            print(f"  - {failure}", file=sys.stderr)
        return 1
    print("root/GPUI dependency and MSRV governance check passed")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
