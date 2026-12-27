from __future__ import annotations

import tempfile
import unittest
from pathlib import Path

from scripts.quality.check_secret_writes import REPO_ROOT, SENSITIVE_MODULES, check_secret_writes


class SecretWritesPolicyTests(unittest.TestCase):
    def test_repo_sensitive_modules_pass(self) -> None:
        self.assertGreaterEqual(len(SENSITIVE_MODULES), 11)
        self.assertEqual(check_secret_writes(REPO_ROOT), [])

    def test_direct_async_write_is_rejected(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            target = root / "crates/ccr-codex/src/services/codex_auth_service.rs"
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_text(
                "async fn save(p: &Path, d: &[u8]) { let _ = tokio::fs::write(p, d).await; }\n",
                encoding="utf-8",
            )
            violations = check_secret_writes(root)
            self.assertEqual(len(violations), 1)
            self.assertIn("direct async write is forbidden", violations[0])
            self.assertIn("AtomicWriter::new(...).secret(true)", violations[0])

    def test_atomic_writer_without_secret_is_rejected(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            target = root / "ccr-desktop/src/runtime/platforms/accounts.rs"
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_text(
                "fn save(p: &Path, s: &str) { let _ = AtomicWriter::new(p).write_string(s); }\n",
                encoding="utf-8",
            )
            violations = check_secret_writes(root)
            self.assertEqual(len(violations), 1)
            self.assertIn("lacks .secret(true)", violations[0])


if __name__ == "__main__":
    unittest.main()
