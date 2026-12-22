from __future__ import annotations

import tempfile
import unittest
from pathlib import Path

from scripts.quality.check_doc_hygiene import GUIDANCE_BYTE_CEILINGS, check_doc_hygiene


class DocHygieneTests(unittest.TestCase):
    def _seed_clean_root(self, root: Path) -> None:
        (root / "README.md").write_text("# CCR\n\nSee [Guide](./AGENTS.md).\n", encoding="utf-8")
        (root / "AGENTS.md").write_text("# Agents\n", encoding="utf-8")

    def test_clean_tree_passes(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            self._seed_clean_root(root)
            self.assertEqual(check_doc_hygiene(root), [])

    def test_broken_relative_link_fails(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            self._seed_clean_root(root)
            (root / "README.md").write_text("See [Missing](./README.dev.md).\n", encoding="utf-8")
            failures = check_doc_hygiene(root)
            self.assertTrue(any("DH001" in f and "README.dev.md" in f for f in failures))

    def test_local_archive_link_is_allowed_without_local_file(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            self._seed_clean_root(root)
            desktop = root / "ccr-desktop"
            desktop.mkdir()
            (desktop / "README.md").write_text(
                "See [Archive](../.trellis/research/archive/2026-11/sample/native.md).\n",
                encoding="utf-8",
            )
            self.assertEqual(check_doc_hygiene(root), [])

    def test_banned_residue_fails(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            self._seed_clean_root(root)
            (root / "HANDOFF-temp.md").write_text("# Handoff\n", encoding="utf-8")
            (root / "TODO.md").write_text("- [ ]\n", encoding="utf-8")
            ui = root / "ccr-ui"
            ui.mkdir()
            (ui / "PRODUCT.md").write_text("# Stale\n", encoding="utf-8")
            (root / "code_map.md").write_text("# Map\n", encoding="utf-8")
            (ui / ".tmp-probe.mjs").write_text("console.log('tmp')\n", encoding="utf-8")
            (ui / "src").mkdir()
            (ui / "src" / "Legacy.vue").write_text("<template></template>\n", encoding="utf-8")
            failures = check_doc_hygiene(root)
            self.assertTrue(any("DH002" in f and "HANDOFF-temp.md" in f for f in failures))
            self.assertTrue(any("DH002" in f and "TODO.md" in f for f in failures))
            self.assertTrue(any("DH002" in f and "ccr-ui/PRODUCT.md" in f for f in failures))
            self.assertTrue(any("DH002" in f and "code_map.md" in f for f in failures))
            self.assertTrue(any("DH002" in f and "ccr-ui/.tmp-probe.mjs" in f for f in failures))
            self.assertTrue(any("DH002" in f and "ccr-ui/src/Legacy.vue" in f and "React 19" in f for f in failures))

    def test_guidance_ceiling_exceeded_fails(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            self._seed_clean_root(root)
            ceiling = GUIDANCE_BYTE_CEILINGS["AGENTS.md"]
            (root / "AGENTS.md").write_text("x" * (ceiling + 1), encoding="utf-8")
            failures = check_doc_hygiene(root)
            self.assertTrue(any("DH003" in f and "AGENTS.md" in f for f in failures))


if __name__ == "__main__":
    unittest.main()
