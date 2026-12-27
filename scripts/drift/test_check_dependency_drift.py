from __future__ import annotations

import json
import tempfile
import unittest
from pathlib import Path

from scripts.common import REPO_ROOT
from scripts.drift.check_dependency_drift import (
    check_dependency_drift,
    declares_dependency,
    internal_umbrella_dependents,
    validate_msrv,
)


class InternalUmbrellaDependencyTests(unittest.TestCase):
    def test_shared_repo_root_is_importable(self) -> None:
        self.assertTrue((REPO_ROOT / "scripts" / "common.py").is_file())

    def test_detects_direct_and_target_specific_dependencies(self) -> None:
        self.assertTrue(declares_dependency({"dependencies": {"ccr": "7"}}, "ccr"))
        self.assertTrue(
            declares_dependency(
                {"target": {"cfg(windows)": {"dev-dependencies": {"ccr": "7"}}}},
                "ccr",
            )
        )

    def test_ignores_unrelated_dependency_names(self) -> None:
        self.assertFalse(
            declares_dependency({"dependencies": {"ccr-core": "7"}}, "ccr")
        )

    def test_root_facade_is_not_reported_as_its_own_dependent(self) -> None:
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            facade = root / "crates/ccr/Cargo.toml"
            facade.parent.mkdir(parents=True)
            facade.write_text(
                '[package]\nname = "ccr"\nversion = "7.0.0"\n', encoding="utf-8"
            )
            consumer = root / "crates/consumer/Cargo.toml"
            consumer.parent.mkdir(parents=True)
            consumer.write_text(
                '[package]\nname = "consumer"\nversion = "1.0.0"\n'
                '[dependencies]\nccr = { path = "../ccr" }\n',
                encoding="utf-8",
            )
            self.assertEqual(
                internal_umbrella_dependents(root), ["crates/consumer/Cargo.toml"]
            )


class DesktopDependencyDriftTests(unittest.TestCase):
    def setUp(self) -> None:
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)
        (self.root / "Cargo.toml").write_text(
            '[workspace.dependencies]\ntokio = { version = "1.55.0" }\n'
            'rusqlite = "0.43.0"\nroot_only = "1.0.0"\n',
            encoding="utf-8",
        )
        self.manifest = self.root / "ccr-desktop/Cargo.toml"
        self.manifest.parent.mkdir()
        self.allowlist = self.root / "scripts/drift/dependency-drift-allowlist.json"
        self.allowlist.parent.mkdir(parents=True)
        self.exception = {
            "dependency": "tokio",
            "owner": "desktop",
            "rationale": "pending compatibility testing",
            "expires": "2099-01-01",
        }

    def check(self, version: str, *entries: dict[str, str]) -> list[str]:
        self.manifest.write_text(
            f'[dependencies]\ntokio = "{version}"\n'
            'rusqlite = { version = "=0.43.0" }\ndesktop_only = "1.0.0"\n',
            encoding="utf-8",
        )
        self.allowlist.write_text(
            json.dumps({"max_active_exceptions": 1, "exceptions": entries}),
            encoding="utf-8",
        )
        return check_dependency_drift(self.root)

    def test_exact_pins_and_caret_notation_compare_by_full_version(self) -> None:
        for equivalent in ("=1.55.0", "^1.55.0", "1.55.0"):
            self.assertEqual(self.check(equivalent), [])
        for drift in ("=1.55.1", ">=1.55.0", "1.55.*", "1.55.0-rc.1"):
            self.assertEqual(self.check(drift), [f"tokio root=1.55.0 gpui={drift}"])

    def test_exception_must_still_cover_a_real_difference(self) -> None:
        self.assertEqual(self.check("=1.55.1", self.exception), [])
        self.assertIn("stale", self.check("=1.55.0", self.exception)[0])
        removed = dict(self.exception, dependency="root_only")
        self.assertIn("no longer maps", self.check("=1.55.0", removed)[0])

    def test_missing_dependency_table_is_not_an_empty_comparison(self) -> None:
        self.manifest.write_text('[package]\nname = "ccr-gpui"\n', encoding="utf-8")
        self.assertEqual(
            check_dependency_drift(self.root),
            ["ccr-desktop/Cargo.toml requires [dependencies]"],
        )

    def test_invalid_or_excess_exceptions_cannot_hide_drift(self) -> None:
        for field, value in (
            ("owner", " "),
            ("rationale", ""),
            ("expires", "2000-01-01"),
            ("expires", "invalid"),
        ):
            entry = {**self.exception, field: value}
            self.assertTrue(self.check("=1.55.1", entry), field)
        failures = self.check("=1.55.1", self.exception, self.exception)
        self.assertTrue(any("duplicate" in failure for failure in failures))
        self.assertTrue(any("exceed" in failure for failure in failures))


class RustVersionGovernanceTests(unittest.TestCase):
    def write_fixture(
        self,
        root: Path,
        *,
        toolchain: str,
        crate_msrv: str,
        desktop_msrv: str | None = "1.100",
        desktop_toolchain: str = "1.100.1",
    ) -> None:
        (root / "crates" / "sample").mkdir(parents=True)
        (root / "crates" / "sample" / "Cargo.toml").write_text(
            f'[package]\nname = "sample"\nversion = "1.0.0"\nrust-version = "{crate_msrv}"\n',
            encoding="utf-8",
        )
        (root / "rust-toolchain.toml").write_text(
            f'[toolchain]\nchannel = "{toolchain}"\n', encoding="utf-8"
        )
        if desktop_msrv is not None:
            (root / "ccr-desktop").mkdir(parents=True)
            (root / "ccr-desktop" / "Cargo.toml").write_text(
                f'[package]\nname = "ccr-gpui"\nversion = "1.0.0"\nrust-version = "{desktop_msrv}"\n',
                encoding="utf-8",
            )
            (root / "ccr-desktop" / "rust-toolchain.toml").write_text(
                f'[toolchain]\nchannel = "{desktop_toolchain}"\n', encoding="utf-8"
            )

    def test_development_toolchain_and_msrv_are_independent(self) -> None:
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            self.write_fixture(
                root, toolchain="1.98.0", crate_msrv="1.95"
            )

            self.assertEqual(validate_msrv(root), [])

    def test_stale_development_pin_and_msrv_drift_are_rejected(self) -> None:
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            self.write_fixture(
                root, toolchain="1.95.0", crate_msrv="1.96"
            )

            self.assertEqual(
                validate_msrv(root),
                [
                    "crates/sample/Cargo.toml rust-version='1.96', expected '1.95'",
                    "rust-toolchain.toml channel='1.95.0', expected '1.98.0'",
                ],
            )

    def test_desktop_exception_is_checked_against_its_own_pin(self) -> None:
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            self.write_fixture(
                root,
                toolchain="1.98.0",
                crate_msrv="1.95",
                desktop_msrv="1.95",
                desktop_toolchain="1.98.0",
            )

            self.assertEqual(
                validate_msrv(root),
                [
                    "ccr-desktop/Cargo.toml rust-version='1.95', expected '1.100'",
                    "ccr-desktop/rust-toolchain.toml channel='1.98.0', expected '1.100.1'",
                ],
            )

    def test_missing_desktop_manifest_is_not_silently_skipped(self) -> None:
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            self.write_fixture(
                root,
                toolchain="1.98.0",
                crate_msrv="1.95",
                desktop_msrv=None,
            )

            self.assertEqual(
                validate_msrv(root),
                [
                    "ccr-desktop/Cargo.toml is missing",
                    "ccr-desktop/rust-toolchain.toml is missing",
                ],
            )


if __name__ == "__main__":
    unittest.main()
