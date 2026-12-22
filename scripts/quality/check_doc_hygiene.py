#!/usr/bin/env python3
"""Repository-wide documentation and agent-guidance hygiene guard.

Enforces three mechanical invariants using only the Python standard library:
1. Active tracked docs, READMEs, code maps, and agent instructions have zero broken relative Markdown links.
2. Retired one-off process residue paths (handoffs, stale critiques, abandoned design dirs) do not return.
3. Always-loaded agent instruction files stay at or below their recorded UTF-8 byte ceilings.
"""

from __future__ import annotations

import argparse
import fnmatch
import re
import subprocess
import sys
from pathlib import Path

try:
    from scripts.common import REPO_ROOT
except ModuleNotFoundError:
    _scripts_dir = Path(__file__).resolve().parent
    while _scripts_dir.name != "scripts":
        _scripts_dir = _scripts_dir.parent
    sys.path.insert(0, str(_scripts_dir.parent))
    sys.modules.pop("scripts", None)
    from scripts.common import REPO_ROOT


ACTIVE_LINK_GLOBS: tuple[str, ...] = (
    "README.md",
    "README_CN.md",
    "AGENTS.md",
    "*/AGENTS.md",
    ".github/**/*.md",
    "ccr-desktop/*.md",
    "ccr-ui/README*.md",
    "ccr-vscode/README.md",
    "examples/README.md",
    "scripts/README.md",
    "branding/README.md",
)

# Local-only gitignored archive root intentionally absent in fresh checkouts.
ALLOWED_LOCAL_ARCHIVE_PREFIXES: tuple[str, ...] = (
    ".trellis/research/archive/",
)

BANNED_RESIDUE_GLOBS: tuple[tuple[str, str], ...] = (
    ("TODO.md", "retired root TODO stub"),
    ("HANDOFF-*.md", "one-off root session handoff"),
    ("docs/reports/*.md", "unlinked one-off audit report under docs/reports/"),
    ("ccr-ui/.impeccable/critique/*.md", "one-off critique snapshot"),
    ("ccr-ui/design-system/ccr-skill-hub/**", "retired ccr-skill-hub design system contradicting DESIGN.md"),
    ("ccr-ui/PRODUCT.md", "retired PRODUCT.md contradicting DESIGN.md"),
    (".trellis/research/*next-session-prompt*.md", "one-off next-session prompt"),
    ("code_map.md", "retired root directory-layout restatement"),
    ("*/code_map.md", "retired subsystem directory-layout restatement"),
    ("ccr-ui/.tmp-*.mjs", "temporary local UI probe script"),
    ("ccr-ui/**/*.vue", "retired Vue SFC; ccr-ui uses React 19 (.tsx) — do not add .vue files"),
)

# Byte ceilings ratcheted down after approved instruction pruning (CRLF-safe).
GUIDANCE_BYTE_CEILINGS: dict[str, int] = {
    "AGENTS.md": 6_360,
    "ccr-ui/AGENTS.md": 680,
    "crates/AGENTS.md": 470,
    "ccr-vscode/AGENTS.md": 555,
    ".github/copilot-instructions.md": 960,
    ".github/instructions/rust.instructions.md": 450,
    ".github/instructions/ui.instructions.md": 420,
    ".github/instructions/docs.instructions.md": 490,
}

MD_LINK_RE = re.compile(r"!?\[[^\]\n]*\]\(([^)\n]+)\)")
FENCE_RE = re.compile(r"```[\s\S]*?```|~~~[\s\S]*?~~~")
INLINE_CODE_RE = re.compile(r"`[^`\n]+`")


def _tracked_files(root: Path) -> list[str]:
    if (root / ".git").exists():
        result = subprocess.run(
            ["git", "ls-files", "-z"],
            cwd=root,
            capture_output=True,
            check=False,
        )
        if result.returncode == 0:
            return sorted(
                path.decode("utf-8", errors="surrogateescape")
                for path in result.stdout.split(b"\0")
                if path
            )
    return sorted(
        path.relative_to(root).as_posix()
        for path in root.rglob("*")
        if path.is_file() and ".git" not in path.parts
    )


def _matches_any(rel_path: str, patterns: tuple[str, ...]) -> bool:
    for pattern in patterns:
        if "**" in pattern:
            prefix, _, suffix = pattern.partition("/**/")
            if rel_path.startswith(prefix + "/") and fnmatch.fnmatchcase(
                rel_path[len(prefix) + 1 :], suffix
            ):
                return True
            prefix_only = pattern.removesuffix("/**")
            if pattern.endswith("/**") and rel_path.startswith(prefix_only + "/"):
                return True
        if fnmatch.fnmatchcase(rel_path, pattern):
            return True
    return False


def check_broken_links(root: Path, tracked: list[str]) -> list[str]:
    failures: list[str] = []
    root_resolved = root.resolve()
    for rel_path in tracked:
        if not rel_path.endswith(".md") or not _matches_any(rel_path, ACTIVE_LINK_GLOBS):
            continue
        file_path = root / rel_path
        if not file_path.is_file():
            continue
        text = file_path.read_text(encoding="utf-8", errors="replace")
        cleaned = INLINE_CODE_RE.sub("", FENCE_RE.sub("", text))
        for match in MD_LINK_RE.finditer(cleaned):
            raw = match.group(1).strip().split()[0].strip("<>")
            if not raw or raw.startswith(("http://", "https://", "mailto:", "#", "file://", "tel:", "data:")):
                continue
            target = raw.split("#", 1)[0].split("?", 1)[0]
            if not target:
                continue
            resolved = (file_path.parent / target).resolve()
            try:
                rel_target = resolved.relative_to(root_resolved).as_posix()
            except ValueError:
                failures.append(f"DH001 {rel_path}: link '{raw}' escapes repository root")
                continue
            if any(rel_target.startswith(prefix) for prefix in ALLOWED_LOCAL_ARCHIVE_PREFIXES):
                continue
            if not resolved.exists() and not (resolved.parent / f"{resolved.name}.md").exists():
                failures.append(f"DH001 {rel_path}: broken relative link '{raw}'")
    return failures


def check_banned_residue(tracked: list[str]) -> list[str]:
    failures: list[str] = []
    for rel_path in tracked:
        for pattern, reason in BANNED_RESIDUE_GLOBS:
            if _matches_any(rel_path, (pattern,)):
                failures.append(f"DH002 {rel_path}: banned residue ({reason})")
    return failures


def check_guidance_budgets(root: Path) -> list[str]:
    failures: list[str] = []
    for rel_path, ceiling in sorted(GUIDANCE_BYTE_CEILINGS.items()):
        file_path = root / rel_path
        if not file_path.is_file():
            continue
        size = file_path.stat().st_size
        if size > ceiling:
            failures.append(
                f"DH003 {rel_path}: UTF-8 byte size {size} exceeds guidance ceiling {ceiling}"
            )
    return failures


def check_doc_hygiene(root: Path = REPO_ROOT) -> list[str]:
    tracked = _tracked_files(root)
    failures: list[str] = []
    failures.extend(check_broken_links(root, tracked))
    failures.extend(check_banned_residue(tracked))
    failures.extend(check_guidance_budgets(root))
    return failures


def main(argv: list[str] | None = None) -> int:
    for stream in (sys.stdout, sys.stderr):
        reconfigure = getattr(stream, "reconfigure", None)
        if callable(reconfigure):
            try:
                reconfigure(encoding="utf-8", errors="replace")
            except (OSError, ValueError):
                pass
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--root", type=Path, default=REPO_ROOT)
    args = parser.parse_args(argv)

    failures = check_doc_hygiene(args.root)
    if failures:
        print("Doc hygiene check failed:", file=sys.stderr)
        for failure in failures:
            print(f"  - {failure}", file=sys.stderr)
        return 1

    print(
        f"Doc hygiene check passed: links verified, 0 banned residue paths, "
        f"{len(GUIDANCE_BYTE_CEILINGS)} guidance ceilings respected"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
