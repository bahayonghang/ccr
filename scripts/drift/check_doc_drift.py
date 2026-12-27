#!/usr/bin/env python3
"""Validate GPUI README facts, independent Cargo locks and the docs Bun pin."""

from __future__ import annotations

import argparse
import json
import re
import sys
import tomllib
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


REQUIRED_FILES = (
    "Cargo.lock",
    "ccr-desktop/README.md",
    "ccr-desktop/Cargo.toml",
    "ccr-desktop/Cargo.lock",
    "ccr-desktop/rust-toolchain.toml",
    "docs/README.md",
    "docs/package.json",
    "docs/bun.lock",
)
DOCS_LOCK_AUTHORITY = "`docs/bun.lock` is the only maintained docs dependency lockfile"
DOCS_PACKAGE_MANAGER_AUTHORITY = "`docs/package.json#packageManager` is the canonical Bun pin"
PACKAGE_MANAGER_RE = re.compile(r"bun@\d+\.\d+\.\d+")


def check_doc_drift(root: Path = REPO_ROOT, *, verbose: bool = False) -> list[str]:
    failures: list[str] = []
    for relative in REQUIRED_FILES:
        if not (root / relative).is_file():
            failures.append(f"文件不存在: {relative}")
    if (root / "docs/package-lock.json").is_file():
        failures.append("docs/package-lock.json 存在；docs 只维护 Bun/bun.lock")
    if failures:
        return failures

    docs_package_path = root / "docs" / "package.json"
    try:
        docs_package = json.loads(docs_package_path.read_text(encoding="utf-8"))
    except (OSError, UnicodeError, json.JSONDecodeError) as error:
        return [f"docs/package.json: {error}"]
    docs_package_manager = str(docs_package.get("packageManager") or "")
    if not PACKAGE_MANAGER_RE.fullmatch(docs_package_manager):
        failures.append(
            "docs/package.json#packageManager 必须声明 bun@x.y.z，"
            f"当前: {docs_package_manager}"
        )

    desktop = root / "ccr-desktop"
    with (desktop / "Cargo.toml").open("rb") as handle:
        package = tomllib.load(handle).get("package", {})
    with (desktop / "rust-toolchain.toml").open("rb") as handle:
        channel = tomllib.load(handle).get("toolchain", {}).get("channel")
    for field in ("name", "rust-version"):
        if not package.get(field):
            failures.append(f"ccr-desktop/Cargo.toml 缺少 package.{field}")
    if not channel:
        failures.append("ccr-desktop/rust-toolchain.toml 缺少 toolchain.channel")
    if failures:
        return failures
    readme = (desktop / "README.md").read_text(encoding="utf-8")
    for fact in (
        f"`{package['name']}`",
        f"MSRV {package['rust-version']}",
        f"Rust {channel}",
        "Cargo.lock",
        "just gpui-ci",
    ):
        if fact not in readme:
            failures.append(f"ccr-desktop/README.md 缺少当前事实: {fact}")

    docs_readme = (root / "docs" / "README.md").read_text(encoding="utf-8")
    if DOCS_LOCK_AUTHORITY not in docs_readme:
        failures.append(
            f"docs/README.md 缺少锁文件权威声明: {DOCS_LOCK_AUTHORITY}"
        )
    if DOCS_PACKAGE_MANAGER_AUTHORITY not in docs_readme:
        failures.append(
            "docs/README.md 缺少 Bun 版本权威声明: "
            f"{DOCS_PACKAGE_MANAGER_AUTHORITY}"
        )
    if verbose and not failures:
        print(f"docs package manager: {docs_package_manager}")
        print("Dependency locks: Cargo.lock, ccr-desktop/Cargo.lock, docs/bun.lock")
    return failures


def main() -> int:
    for stream in (sys.stdout, sys.stderr):
        reconfigure = getattr(stream, "reconfigure", None)
        if callable(reconfigure):
            try:
                reconfigure(encoding="utf-8", errors="replace")
            except (OSError, ValueError):
                pass
    parser = argparse.ArgumentParser()
    parser.add_argument("--verbose", "-v", action="store_true")
    args = parser.parse_args()

    failures = check_doc_drift(verbose=args.verbose)
    if failures:
        print("文档/锁文件 drift 检查失败:", file=sys.stderr)
        for failure in failures:
            print(f"  - {failure}", file=sys.stderr)
        return 1

    print("✅ 文档/锁文件 drift 检查通过")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
