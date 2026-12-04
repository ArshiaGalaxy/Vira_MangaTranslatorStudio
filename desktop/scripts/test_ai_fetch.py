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


class ProgressRecordTests(unittest.TestCase):
    """PROGRESS must carry the ABSOLUTE byte count, not just the current
    file's bytes.

    The launcher renders "X MB of Y MB" for the whole install. The only
    per-record numbers are the current file's got/size, so without an
    absolute `done` field the UI cannot show overall bytes without
    guessing (base + got is only known inside ai_fetch).
    """

    def test_progress_record_carries_absolute_done_bytes(self):
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            prog = ai_fetch.Progress(base_bytes=1_000, total_box=[10_000], idx=1, n=2)
            prog.emit("paddlepaddle.whl", 500, 2_000, force=True)
        records = [l for l in buf.getvalue().splitlines()
                   if l.startswith("PROGRESS|")]
        self.assertTrue(records, f"no PROGRESS record in:\n{buf.getvalue()}")
        parts = records[0].split("|")
        self.assertEqual(len(parts), 8, f"expected 8 fields: {records[0]}")
        # fields 0..6 are unchanged (old layout), field 7 = absolute done.
        self.assertEqual(parts[5], "500")        # got (current file)
        self.assertEqual(parts[6], "2000")       # size (current file)
        self.assertEqual(parts[7], "1500")       # base 1000 + got 500

    def test_progress_absolute_done_grows_across_files(self):
        buf = io.StringIO()
        with contextlib.redirect_stdout(buf):
            prog = ai_fetch.Progress(base_bytes=4_000, total_box=[10_000], idx=2, n=3)
            prog.emit("b.whl", 250, 1_000, force=True)
        parts = buf.getvalue().strip().split("|")
        self.assertEqual(parts[7], "4250")


class TotalRecordTests(unittest.TestCase):
    """TOTAL must report how many bytes are already on disk.

    The launcher shows "(N MB already saved)" and starts the byte bar at
    the saved amount instead of at zero — which would make a resumed
    install look like it is going backwards.
    """

    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self._tmp.cleanup)
        d = self._tmp.name
        self.req = os.path.join(d, "requirements-ai.txt")
        with open(self.req, "w", encoding="utf-8") as fh:
            fh.write("demo==1.0\n")
        self.assets = os.path.join(d, "requirements-ai-assets.txt")
        self.dest = os.path.join(d, "wheels")
        self.asset_dest = os.path.join(d, "models")
        os.makedirs(self.dest, exist_ok=True)
        os.makedirs(self.asset_dest, exist_ok=True)

    @staticmethod
    def _zip(path):
        import zipfile
        with zipfile.ZipFile(path, "w") as zf:
            zf.writestr("demo/__init__.py", "x = 1\n")

    @staticmethod
    def _sha256(path):
        import hashlib
        h = hashlib.sha256()
        with open(path, "rb") as fh:
            h.update(fh.read())
        return h.hexdigest()

    def test_total_reports_already_saved_bytes(self):
        # Wheel already present and valid (a real zip, no index sha given).
        wheel = os.path.join(self.dest, "demo-1.0-py3-none-any.whl")
        self._zip(wheel)
        wheel_size = os.path.getsize(wheel)

        # Model asset already present with a matching pinned sha256.
        model = os.path.join(self.asset_dest, "m.onnx")
        with open(model, "wb") as fh:
            fh.write(b"model-bytes")
        with open(self.assets, "w", encoding="utf-8") as fh:
            fh.write(f"https://example.com/m.onnx|m.onnx|"
                     f"{self._sha256(model)}\n")
        model_size = os.path.getsize(model)

        def fake_index(index_base, pkg):
            return [("demo-1.0-py3-none-any.whl",
                     "https://example.com/demo-1.0-py3-none-any.whl",
                     None)], None

        with mock.patch.object(ai_fetch, "fetch_index", side_effect=fake_index):
            with mock.patch.object(ai_fetch, "probe_size") as probe:
                with mock.patch.object(ai_fetch, "fetch_one") as fetch:
                    code, out = run_main([
                        "--requirements", self.req, "--dest", self.dest,
                        "--assets", self.assets, "--asset-dest", self.asset_dest,
                    ])
        self.assertEqual(code, 0, f"expected success, got {code}:\n{out}")
        # Nothing was pending: no size probes, no downloads.
        probe.assert_not_called()
        fetch.assert_not_called()

        expected = wheel_size + model_size
        totals = [l for l in out.splitlines() if l.startswith("TOTAL|")]
        self.assertTrue(totals, f"no TOTAL record in:\n{out}")
        parts = totals[0].split("|")
        self.assertEqual(len(parts), 5, f"expected 5 fields: {totals[0]}")
        self.assertEqual(parts[1], "0")            # pending
        self.assertEqual(parts[2], "2")            # already ok
        self.assertEqual(parts[3], str(expected))  # bytes_total
        self.assertEqual(parts[4], str(expected))  # ok_bytes


if __name__ == "__main__":
    unittest.main()
