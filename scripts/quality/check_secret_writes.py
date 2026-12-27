#!/usr/bin/env python3
"""Reject unsafe writes in known credential and settings persistence modules."""

from __future__ import annotations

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

SENSITIVE_MODULES = (
    "crates/ccr-cli/src/managers/settings.rs",
    "crates/ccr-cli/src/platforms/claude.rs",
    "crates/ccr-codex/src/platforms/codex.rs",
    "crates/ccr-codex/src/services/codex_auth_service.rs",
    "crates/ccr-codex/src/services/codex_oauth_token_service.rs",
    "crates/ccr-codex/src/services/codex_oauth_pending_store.rs",
    "crates/ccr-codex/src/services/codex_registry_store.rs",
    "crates/ccr-codex/src/services/codex_runtime_service.rs",
    "crates/ccr-codex/src/services/codex_quota_service.rs",
    "ccr-desktop/src/runtime/platforms/accounts.rs",
    "ccr-desktop/src/runtime/checkin/operations/credentials.rs",
)
DIRECT_ASYNC_WRITE = re.compile(r"(?:tokio::fs|async_fs)::write\s*\(")
ATOMIC_WRITE = re.compile(
    r"(?:Async)?AtomicWriter::new\s*\([^;]{0,300}?\.write(?:_string)?(?:_async)?\s*\(",
    re.DOTALL,
)


def check_secret_writes(root: Path = REPO_ROOT) -> list[str]:
    violations: list[str] = []
    for relative in SENSITIVE_MODULES:
        path = root / relative
        if not path.is_file():
            continue
        source = path.read_text(encoding="utf-8")
        for match in DIRECT_ASYNC_WRITE.finditer(source):
            line = source.count("\n", 0, match.start()) + 1
            violations.append(
                f"{relative}:{line}: direct async write is forbidden; "
                "use AtomicWriter::new(...).secret(true) or AsyncAtomicWriter::new(...).secret(true)"
            )
        for match in ATOMIC_WRITE.finditer(source):
            if ".secret(true)" not in match.group(0):
                line = source.count("\n", 0, match.start()) + 1
                violations.append(
                    f"{relative}:{line}: sensitive AtomicWriter call lacks .secret(true); "
                    "chain .secret(true) before .write*"
                )
    return violations


def main() -> int:
    violations = check_secret_writes()
    if violations:
        print("Sensitive persistence policy violations:", file=sys.stderr)
        for violation in violations:
            print(f"  {violation}", file=sys.stderr)
        return 1

    print(f"Sensitive persistence policy check passed ({len(SENSITIVE_MODULES)} modules)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
