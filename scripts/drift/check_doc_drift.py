#!/usr/bin/env python3
"""Validate UI/docs README facts, Bun lock authority, and Tauri manifest facts."""

from __future__ import annotations

import argparse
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


REQUIRED_FILES = (
    "ccr-ui/README.md",
    "ccr-ui/README_CN.md",
    "ccr-ui/package.json",
    "ccr-ui/bun.lock",
    "ccr-ui/src-tauri/Cargo.toml",
    "docs/README.md",
    "docs/package.json",
    "docs/bun.lock",
)
FORBIDDEN_NPM_LOCKS = (
    ("ccr-ui/package-lock.json", "ccr-ui 只维护 Bun/bun.lock"),
    ("docs/package-lock.json", "docs 只维护 Bun/bun.lock"),
)
DOCS_LOCK_AUTHORITY = (
    "`docs/bun.lock` is the only maintained docs dependency lockfile"
)
DOCS_PACKAGE_MANAGER_AUTHORITY = (
    "`docs/package.json#packageManager` must mirror the canonical "
    "`ccr-ui/package.json#packageManager` Bun pin"
)
PACKAGE_MANAGER_RE = re.compile(r"^bun@\d+\.\d+\.\d+$")
RUST_VERSION_RE = re.compile(r'(?m)^\s*rust-version\s*=\s*"([^"]+)"')
EDITION_RE = re.compile(r'(?m)^\s*edition\s*=\s*"([^"]+)"')
STALE_PATTERNS = (
    "version-2.5.0",
    "TypeScript-5.7",
    "TypeScript-5.9",
    "Rust >= 1.70",
    "Edition 2021",
    "Tokio 1.48",
    "Axios",
    "HTTP API",
    "13 个命令",
    "Web 模式: 浏览器访问，通过 HTTP API",
    "自动检测环境，透明切换后端",
    "Vue 3",
    "Vue-3",
    "Pinia",
    "Vue Router",
    "README.dev.md",
)
README_CN_REQUIRED_NEEDLES = (
    "React 19",
    "Tauri",
    "bun.lock",
)
README_CN_STALE_PATTERNS = (
    "3.9.4",
    "Vue 3",
    "Axum",
    "Axios",
    "Pinia",
    "vue-router",
    "vue-tsc",
    "/api/mcp",
)
FOOTER_VERSION_RE = re.compile(r"\*\*Version\*\*:\s*(\d+\.\d+\.\d+)")


def required_readme_needles(
    frontend_version: str,
    package_manager: str,
    rust_version: str,
    edition: str,
) -> tuple[str, ...]:
    return (
        f"version-{frontend_version}",
        "React 19",
        "Bun is the only maintained frontend package manager",
        "bun.lock is the dependency source of truth",
        f"Bun | `{package_manager}`",
        f"Rust | `>= {rust_version}`",
        f"Rust edition | Edition {edition}",
        "Tauri invoke APIs",
        "Web runtime",
        "bun run lint:fix",
    )


def check_doc_drift(root: Path = REPO_ROOT) -> list[str]:
    failures: list[str] = []
    for relative in REQUIRED_FILES:
        if not (root / relative).is_file():
            failures.append(f"文件不存在: {relative}")
    for relative, rationale in FORBIDDEN_NPM_LOCKS:
        if (root / relative).is_file():
            failures.append(f"{relative} 存在；{rationale}")
    if failures:
        return failures

    package_path = root / "ccr-ui" / "package.json"
    try:
        package = json.loads(package_path.read_text(encoding="utf-8"))
    except (OSError, UnicodeError, json.JSONDecodeError) as error:
        return [f"ccr-ui/package.json: {error}"]

    frontend_version = str(package.get("version") or "").strip()
    package_manager = str(package.get("packageManager") or "").strip()
    if not frontend_version:
        failures.append("ccr-ui/package.json 缺少 version 字段")
    if not PACKAGE_MANAGER_RE.match(package_manager):
        failures.append(
            f"ccr-ui/package.json#packageManager 必须声明 bun@x.y.z，当前: {package_manager}"
        )

    docs_package_path = root / "docs" / "package.json"
    try:
        docs_package = json.loads(docs_package_path.read_text(encoding="utf-8"))
    except (OSError, UnicodeError, json.JSONDecodeError) as error:
        return [f"docs/package.json: {error}"]
    docs_package_manager = str(docs_package.get("packageManager") or "").strip()
    if not PACKAGE_MANAGER_RE.fullmatch(docs_package_manager):
        failures.append(
            "docs/package.json#packageManager 必须声明 bun@x.y.z，"
            f"当前: {docs_package_manager}"
        )
    elif docs_package_manager != package_manager:
        failures.append(
            "docs/package.json#packageManager 必须与 "
            "ccr-ui/package.json#packageManager 一致，"
            f"当前: {docs_package_manager} != {package_manager}"
        )

    tauri_cargo = (root / "ccr-ui" / "src-tauri" / "Cargo.toml").read_text(
        encoding="utf-8"
    )
    rust_match = RUST_VERSION_RE.search(tauri_cargo)
    edition_match = EDITION_RE.search(tauri_cargo)
    if rust_match is None:
        failures.append("ccr-ui/src-tauri/Cargo.toml 缺少 rust-version")
    if edition_match is None:
        failures.append("ccr-ui/src-tauri/Cargo.toml 缺少 edition")
    if failures:
        return failures

    rust_version = rust_match.group(1)
    edition = edition_match.group(1)
    readme = (root / "ccr-ui" / "README.md").read_text(encoding="utf-8")
    for needle in required_readme_needles(
        frontend_version, package_manager, rust_version, edition
    ):
        if needle not in readme:
            failures.append(f"ccr-ui/README.md 缺少当前事实: {needle}")
    for pattern in STALE_PATTERNS:
        if pattern in readme:
            failures.append(f"ccr-ui/README.md 仍包含过期描述: {pattern}")
    for footer_match in FOOTER_VERSION_RE.finditer(readme):
        if footer_match.group(1) != frontend_version:
            failures.append(
                f"ccr-ui/README.md 底部版本 ({footer_match.group(1)}) 与 package.json ({frontend_version}) 不一致"
            )
    readme_cn = (root / "ccr-ui" / "README_CN.md").read_text(encoding="utf-8")
    for needle in README_CN_REQUIRED_NEEDLES:
        if needle not in readme_cn:
            failures.append(f"ccr-ui/README_CN.md 缺少当前事实: {needle}")
    for pattern in README_CN_STALE_PATTERNS:
        if pattern in readme_cn:
            failures.append(f"ccr-ui/README_CN.md 仍包含过期描述: {pattern}")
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

    failures = check_doc_drift()
    if failures:
        print("文档/锁文件 drift 检查失败:", file=sys.stderr)
        for failure in failures:
            print(f"  - {failure}", file=sys.stderr)
        return 1

    if args.verbose:
        package = json.loads(
            (REPO_ROOT / "ccr-ui" / "package.json").read_text(encoding="utf-8")
        )
        docs_package = json.loads(
            (REPO_ROOT / "docs" / "package.json").read_text(encoding="utf-8")
        )
        tauri_cargo = (REPO_ROOT / "ccr-ui" / "src-tauri" / "Cargo.toml").read_text(
            encoding="utf-8"
        )
        rust_match = RUST_VERSION_RE.search(tauri_cargo)
        edition_match = EDITION_RE.search(tauri_cargo)
        print(f"📄 ccr-ui/README.md version: {package.get('version')}")
        print(f"📦 canonical package manager: {package.get('packageManager')}")
        print(f"📚 docs package manager mirror: {docs_package.get('packageManager')}")
        print(
            f"🦀 rust-version: {rust_match.group(1) if rust_match else '?'}, "
            f"edition: {edition_match.group(1) if edition_match else '?'}"
        )
        print("🔒 JS lock strategy: ccr-ui/bun.lock and docs/bun.lock only")
    print("✅ 文档/锁文件 drift 检查通过")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
