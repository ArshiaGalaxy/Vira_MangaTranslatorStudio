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
import hashlib
import io
import os
import sys
import tempfile
import unittest
from pathlib import Path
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

class WheelBundleTests(unittest.TestCase):
    """One archive replaces ~104 individual downloads; a bundle failure must
    WARN and fall back to the per-wheel path, never block the install."""

    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self._tmp.cleanup)
        self.d = self._tmp.name
        self.dest = os.path.join(self.d, "wheels")
        os.makedirs(self.dest, exist_ok=True)
        self.req = os.path.join(self.d, "requirements-ai.txt")
        with open(self.req, "w", encoding="utf-8") as fh:
            fh.write("demo==1.0\n")
        self.bundle = os.path.join(self.d, "vira-ai-wheels.zip")

    @staticmethod
    def _make_bundle(path, names):
        import zipfile
        with zipfile.ZipFile(path, "w") as zf:
            for n in names:
                zf.writestr(n, b"wheel-bytes")
            zf.writestr("README.txt", b"not a wheel")

    def test_extract_keeps_only_wheels(self):
        self._make_bundle(self.bundle, ["a-1.0-py3-none-any.whl",
                                       "b-2.0-cp310-cp310-win_amd64.whl"])
        n = ai_fetch.extract_wheel_bundle(self.bundle, self.dest)
        self.assertEqual(n, 2)
        self.assertEqual(
            sorted(os.listdir(self.dest)),
            ["a-1.0-py3-none-any.whl", "b-2.0-cp310-cp310-win_amd64.whl"],
        )

    def test_extract_never_escapes_the_dest_dir(self):
        import zipfile
        with zipfile.ZipFile(self.bundle, "w") as zf:
            zf.writestr("../evil.whl", b"x")
            zf.writestr("ok-1.0-py3-none-any.whl", b"x")
        ai_fetch.extract_wheel_bundle(self.bundle, self.dest)
        self.assertFalse(os.path.exists(os.path.join(self.d, "evil.whl")))
        self.assertTrue(os.path.exists(os.path.join(self.dest, "ok-1.0-py3-none-any.whl")))

    def test_bundle_failure_warns_and_continues(self):
        spec = os.path.join(self.d, "bundle.txt")
        with open(spec, "w", encoding="utf-8") as fh:
            fh.write("https://example.com/vira-ai-wheels.zip|vira-ai-wheels.zip|abc\n")
        wheel = ("demo-1.0-py3-none-any.whl", "https://example.com/demo.whl", None)
        with mock.patch.object(ai_fetch, "fetch_wheel_bundle",
                               side_effect=RuntimeError("network")):
            with mock.patch.object(ai_fetch, "fetch_index", return_value=([wheel], None)):
                with mock.patch.object(ai_fetch, "probe_size", return_value=0):
                    with mock.patch.object(ai_fetch, "fetch_one", return_value=123):
                        code, out = run_main([
                            "--requirements", self.req, "--dest", self.dest,
                            "--wheel-bundle", spec,
                        ])
        self.assertEqual(code, 0, out)
        self.assertIn("WARN|wheel bundle", out)
        self.assertIn("ALL_DONE", out)


class SubpathAssetTests(unittest.TestCase):
    """Assets may pin a subpath (ocr/<model>/inference.onnx) so downloads land
    in the exact layout paddleocr expects. fetch_one must create the parent
    dirs for both a fresh download and the HTTP-416 resume shortcut."""

    BODY = b"fake-model-bytes"

    def _item(self, tmp):
        return {
            "pkg": "ocr/x", "version": "",
            "filename": "ocr/PP-OCRv6_medium_det/inference.onnx",
            "url": "https://example.invalid/inference.onnx",
            "sha256": hashlib.sha256(self.BODY).hexdigest(),
            "size": 0, "dest": tmp,
        }

    def _prog(self):
        return mock.Mock(emit=mock.Mock())

    def test_subpath_download_creates_parent_dirs_and_verifies_sha(self):
        class FakeResp:
            status = 200
            headers = {"Content-Length": str(len(SubpathAssetTests.BODY))}
            def __enter__(self): return self
            def __exit__(self, *a): return False
            def read(self, n=-1):
                if getattr(self, "_done", False):
                    return b""
                self._done = True
                return SubpathAssetTests.BODY
        with tempfile.TemporaryDirectory() as tmp, \
             mock.patch.object(ai_fetch, "open_url", return_value=FakeResp()):
            size = ai_fetch.fetch_one(self._item(tmp), tmp, self._prog(), [0])
            target = Path(tmp) / "ocr" / "PP-OCRv6_medium_det" / "inference.onnx"
            self.assertTrue(target.is_file())
            self.assertEqual(size, len(self.BODY))
            self.assertEqual(target.read_bytes(), self.BODY)

    def test_complete_part_at_subpath_is_promoted_on_416(self):
        import urllib.error
        with tempfile.TemporaryDirectory() as tmp:
            target = Path(tmp) / "ocr" / "PP-OCRv6_medium_det" / "inference.onnx"
            target.parent.mkdir(parents=True)
            (target.parent / (target.name + ".part")).write_bytes(self.BODY)
            err = urllib.error.HTTPError("https://x", 416, "Requested Range Not Satisfiable", {}, None)
            with mock.patch.object(ai_fetch, "open_url", side_effect=err):
                size = ai_fetch.fetch_one(self._item(tmp), tmp, self._prog(), [0])
            self.assertEqual(size, len(self.BODY))
            self.assertEqual(target.read_bytes(), self.BODY)


class InstallAiBatTests(unittest.TestCase):
    """install-ai.bat is the Windows source-install path. It must fetch the
    model assets (OCR + LaMa) before ai_warmup.py verifies them, otherwise the
    user sees 'CHECK models FAIL models dir not found' and Extract fails."""

    def test_bat_fetches_model_assets_before_warmup(self):
        root = Path(__file__).resolve().parents[2]
        bat = (root / "install-ai.bat").read_text(encoding="utf-8", errors="replace")
        fetch_pos = bat.find("ai_fetch.py")
        assets_pos = bat.find("requirements-ai-assets.txt")
        asset_dest_pos = bat.find("--asset-dest")
        warmup_pos = bat.find("ai_warmup.py")
        self.assertGreaterEqual(fetch_pos, 0, "install-ai.bat never runs ai_fetch.py")
        self.assertGreater(assets_pos, 0, "install-ai.bat never passes requirements-ai-assets.txt")
        self.assertGreater(asset_dest_pos, 0, "install-ai.bat never passes --asset-dest")
        self.assertGreater(warmup_pos, 0, "install-ai.bat never runs ai_warmup.py")
        self.assertLess(fetch_pos, warmup_pos, "model assets must be fetched before warmup")
        dest_cmd = bat[asset_dest_pos:asset_dest_pos + 200]
        self.assertIn(r"Vira Translator Studio\models", dest_cmd)
        fetch_block = bat[fetch_pos:warmup_pos].lower()
        self.assertIn("errorlevel 1", fetch_block, "a failed model download must abort the bat")
