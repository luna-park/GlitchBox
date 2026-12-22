"""Portable guardrails, no Cargo build or Windows session required."""
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import check_sandbox
import portable_checks as checks


class PackageTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        for name in checks.FIXED:
            path = self.root/name
            path.parent.mkdir(exist_ok=True, parents=True)
            path.write_bytes(b"")
        (self.root/"README.md").write_text("GlitchBox 1.0.0")
        (self.root/"docs/editor.md").write_text("# Редактор", encoding="utf-8")
        self.quick = self.root/"README-portable.md"
        self.quick.write_text("[start](docs/editor.md#редактор)", encoding="utf-8")

    def docs(self):
        return checks.check_docs(self.root, "1.0.0")

    def test_links_and_anchors(self):
        docs = self.docs()
        checks.check_bundle(docs, docs.__getitem__, set(docs))
        for bad in ("gone.md", "docs/editor.md#gone"):
            self.quick.write_text(f"[bad]({bad})")
            with self.assertRaisesRegex(ValueError, "README-portable.md"):
                self.docs()
        self.quick.write_text("[local](Cargo.toml)")
        docs = self.docs()
        with self.assertRaisesRegex(ValueError, "Cargo.toml"):
            checks.check_bundle(docs, docs.__getitem__, set(docs))

    def test_wrong_version_and_changed_packaged_guide(self):
        with self.assertRaisesRegex(ValueError, "version|GlitchBox"):
            checks.check_docs(self.root, "1.1.0")
        docs = self.docs()
        files = dict(docs, **{"README.md": b"old"})
        with self.assertRaisesRegex(ValueError, "README.md"):
            checks.check_bundle(docs, files.__getitem__, set(files))

    def test_preview_inputs(self):
        before = checks.snapshot(self.root)
        (self.root/"private.mhr").write_text("not a build input")
        checks.verify_snapshot(self.root, before)
        source = self.root/"src/extra.rs"
        source.parent.mkdir()
        source.write_text("fn a() {}")
        with self.assertRaisesRegex(ValueError, "extra.rs"):
            checks.verify_snapshot(self.root, before)
        second = checks.snapshot(self.root)
        self.assertNotEqual(before, second)
        self.assertNotIn(str(self.root), json.dumps(second))
        source.write_text("fn b() {}")
        with self.assertRaisesRegex(ValueError, "extra.rs"):
            checks.verify_snapshot(self.root, second)

    def test_foreign_sandbox_is_not_stopped(self):
        box = check_sandbox.Sandbox(self.root)
        with patch.object(check_sandbox, "wsb", return_value={"Id": "other"}) as invoke:
            with self.assertRaisesRegex(RuntimeError, "ownership"):
                box.start(self.root, True)
            box.stop()
            self.assertEqual(invoke.call_count, 1)

    def test_gui_evidence(self):
        box = check_sandbox.Sandbox(self.root)
        (self.root/"recent.json").write_text(json.dumps([r"C:\Input\test.mhr"]))
        with patch.object(box, "run") as run:
            self.assertIn("PASS", box.gui(1))
            self.assertIn("tasklist", run.call_args.args[0])
            self.assertEqual("ExistingLogin", run.call_args.args[1])


if __name__ == "__main__":
    unittest.main()
