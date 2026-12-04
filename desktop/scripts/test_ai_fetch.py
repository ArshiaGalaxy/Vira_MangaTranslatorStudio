"""Tests for ai_fetch.py asset-spec handling.

The rule under test: a model assets spec that is malformed or lists no
models must FAIL the install (exit 2 + ERR record naming the spec file)
before any network work happens — never be WARN-skipped, otherwise
"Install AI" can report success while the model was never downloaded.

Run:
    python -m unittest discover -s desktop/scripts -p "test_*.py"
    python desktop/scripts/test_ai_fetch.py
"""

import contextlib
import io
import os
import sys
import tempfile
import unittest
from unittest import mock

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

import ai_fetch  # noqa: E402


def run_main(argv):
    """Run ai_fetch.main() with argv; return (exit_code, captured_stdout)."""
    buf = io.StringIO()
    with mock.patch.object(sys, "argv", ["ai_fetch.py", *argv]):
        with contextlib.redirect_stdout(buf):
            code = ai_fetch.main()
    return code, buf.getvalue()


def err_records(stdout):
    return [line for line in stdout.splitlines() if line.startswith("ERR|")]


class ParseAssetsTests(unittest.TestCase):
    def test_valid_line_is_parsed(self):
        with tempfile.TemporaryDirectory() as d:
            spec = os.path.join(d, "assets.txt")
            with open(spec, "w", encoding="utf-8") as fh:
                fh.write("# comment line\n")
                fh.write("https://example.com/lama.onnx|lama.onnx|abc123\n")
            assets = ai_fetch.parse_assets(spec)
        self.assertEqual(len(assets), 1)
        self.assertEqual(assets[0]["filename"], "lama.onnx")
        self.assertEqual(assets[0]["sha256"], "abc123")

    def test_malformed_line_is_rejected(self):
        """A malformed line must abort, not be WARN-skipped — a skipped
        line means the model silently never downloads while the install
        still reports success."""
        with tempfile.TemporaryDirectory() as d:
            spec = os.path.join(d, "assets.txt")
            with open(spec, "w", encoding="utf-8") as fh:
                fh.write("https://example.com/lama.onnx|lama.onnx\n")  # no sha
            with self.assertRaises(ValueError):
                ai_fetch.parse_assets(spec)


class MainValidationTests(unittest.TestCase):
    """--assets must be validated before any network work."""

    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self._tmp.cleanup)
        d = self._tmp.name
        self.req = os.path.join(d, "requirements-ai.txt")
        with open(self.req, "w", encoding="utf-8") as fh:
            fh.write("onnxruntime==1.23.2\n")
        self.assets = os.path.join(d, "requirements-ai-assets.txt")
        self.dest = os.path.join(d, "wheels")
        self.asset_dest = os.path.join(d, "models")

    def args(self):
        return [
            "--requirements", self.req,
            "--dest", self.dest,
            "--assets", self.assets,
            "--asset-dest", self.asset_dest,
        ]

    def test_empty_assets_spec_fails_install(self):
        with open(self.assets, "w", encoding="utf-8") as fh:
            fh.write("# no models listed\n")
        # fetch_index mocked so the test can never touch the network.
        with mock.patch.object(
            ai_fetch, "fetch_index", return_value=([], "offline-test")
        ):
            code, out = run_main(self.args())
        self.assertEqual(code, 2, f"expected failure, got {code}:\n{out}")
        errs = err_records(out)
        self.assertTrue(errs, f"no ERR record in:\n{out}")
        self.assertIn(self.assets, errs[0])
        self.assertIn("lists no models", errs[0])

    def test_malformed_assets_spec_fails_install(self):
        with open(self.assets, "w", encoding="utf-8") as fh:
            fh.write("https://example.com/lama.onnx|lama.onnx\n")  # no sha
        with mock.patch.object(
            ai_fetch, "fetch_index", return_value=([], "offline-test")
        ):
            code, out = run_main(self.args())
        self.assertEqual(code, 2, f"expected failure, got {code}:\n{out}")
        errs = err_records(out)
        self.assertTrue(errs, f"no ERR record in:\n{out}")
        self.assertIn(self.assets, errs[0])
        self.assertIn("malformed", errs[0])


if __name__ == "__main__":
    unittest.main()
