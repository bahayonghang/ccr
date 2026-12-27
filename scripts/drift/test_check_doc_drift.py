from __future__ import annotations

import json
import tempfile
import unittest
from pathlib import Path

from scripts.common import REPO_ROOT
from scripts.drift.check_doc_drift import check_doc_drift


class DocDriftTests(unittest.TestCase):
    def test_shared_repo_root_is_importable(self) -> None:
        self.assertTrue((REPO_ROOT / "scripts" / "common.py").is_file())

    def _write_happy_tree(self, root: Path) -> None:
        desktop = root / "ccr-desktop"
        docs = root / "docs"
        desktop.mkdir()
        docs.mkdir()
        (root / "Cargo.lock").touch()
        (desktop / "Cargo.lock").touch()
        (desktop / "Cargo.toml").write_text(
            '[package]\nname = "ccr-gpui"\nrust-version = "1.100"\n',
            encoding="utf-8",
        )
        (desktop / "rust-toolchain.toml").write_text(
            '[toolchain]\nchannel = "1.100.1"\n', encoding="utf-8"
        )
        (desktop / "README.md").write_text(
            "`ccr-gpui` Cargo.lock\nRust 1.100.1, MSRV 1.100\njust gpui-ci\n",
            encoding="utf-8",
        )
        (docs / "package.json").write_text(
            json.dumps(
                {"name": "ccr-docs", "packageManager": "bun@1.4.0"}, indent=2
            )
            + "\n",
            encoding="utf-8",
        )
        (docs / "bun.lock").write_text("{}\n", encoding="utf-8")
        (docs / "README.md").write_text(
            "\n".join(
                [
                    "`docs/bun.lock` is the only maintained docs dependency lockfile",
                    "`docs/package.json#packageManager` is the canonical Bun pin",
                    "",
                ]
            ),
            encoding="utf-8",
        )

    def test_each_workspace_and_docs_lock_is_required(self) -> None:
        for path in ("Cargo.lock", "ccr-desktop/Cargo.lock", "docs/bun.lock"):
            with tempfile.TemporaryDirectory() as directory:
                root = Path(directory)
                self._write_happy_tree(root)
                (root / path).unlink()
                self.assertIn(f"文件不存在: {path}", check_doc_drift(root))

    def test_docs_package_lock_present_fails(self) -> None:
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            self._write_happy_tree(root)
            (root / "docs" / "package-lock.json").write_text(
                "{}\n", encoding="utf-8"
            )
            failures = check_doc_drift(root)
            self.assertTrue(
                any("docs/package-lock.json" in failure for failure in failures)
            )

    def test_docs_lock_authority_missing_fails(self) -> None:
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            self._write_happy_tree(root)
            (root / "docs" / "README.md").write_text(
                "Documentation site\n", encoding="utf-8"
            )
            failures = check_doc_drift(root)
            self.assertTrue(any("锁文件权威声明" in failure for failure in failures))

    def test_docs_pin_authority_missing_fails(self) -> None:
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            self._write_happy_tree(root)
            (root / "docs/README.md").write_text(
                "`docs/bun.lock` is the only maintained docs dependency lockfile",
                encoding="utf-8",
            )
            failures = check_doc_drift(root)
            self.assertTrue(any("Bun 版本权威声明" in failure for failure in failures))

    def test_docs_require_an_exact_bun_pin(self) -> None:
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            self._write_happy_tree(root)
            for pin in ("bun@1.4", "bun@latest", "npm@10.0.0", ""):
                (root / "docs/package.json").write_text(
                    json.dumps({"packageManager": pin}), encoding="utf-8"
                )
                failures = check_doc_drift(root)
                self.assertTrue(any("bun@x.y.z" in failure for failure in failures), pin)

    def test_desktop_manifest_must_declare_its_own_msrv(self) -> None:
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            self._write_happy_tree(root)
            (root / "ccr-desktop/Cargo.toml").write_text(
                '[package]\nname = "ccr-gpui"\n', encoding="utf-8"
            )
            self.assertIn(
                "ccr-desktop/Cargo.toml 缺少 package.rust-version", check_doc_drift(root)
            )

    def test_desktop_readme_must_match_manifest_and_toolchain(self) -> None:
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            self._write_happy_tree(root)
            (root / "ccr-desktop/README.md").write_text(
                "Rust 1.98.0, MSRV 1.95", encoding="utf-8"
            )
            failures = check_doc_drift(root)
            for fact in ("ccr-gpui", "MSRV 1.100", "Rust 1.100.1", "Cargo.lock", "just gpui-ci"):
                self.assertTrue(any(fact in failure for failure in failures), fact)

    def test_happy_path_passes(self) -> None:
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            self._write_happy_tree(root)
            self.assertEqual(check_doc_drift(root), [])


if __name__ == "__main__":
    unittest.main()
