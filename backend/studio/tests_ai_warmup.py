import io
import os
import subprocess
import sys
import tempfile
from contextlib import redirect_stdout
from pathlib import Path
from unittest import mock

from django.test import SimpleTestCase

import ai_warmup


class ModelFileTests(SimpleTestCase):
    def test_missing_model_files_lists_every_required_part(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            missing = ai_warmup.missing_model_files(root)
            self.assertEqual(len(missing), 6)  # 3 model dirs x 2 files
            for name in ai_warmup.REQUIRED_MODELS:
                (root / name).mkdir()
                (root / name / "inference.json").write_text("{}")
                (root / name / "inference.pdiparams").write_bytes(b"x")
            self.assertEqual(ai_warmup.missing_model_files(root), [])

    def test_empty_model_file_counts_as_missing(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            for name in ai_warmup.REQUIRED_MODELS:
                (root / name).mkdir()
                (root / name / "inference.json").write_text("{}")
                (root / name / "inference.pdiparams").write_bytes(b"")
            missing = ai_warmup.missing_model_files(root)
            self.assertEqual(len(missing), 3)

    def test_cache_dir_honors_paddle_pdx_cache_home(self):
        with mock.patch.dict(os.environ, {"PADDLE_PDX_CACHE_HOME": r"C:\cache"}):
            self.assertEqual(
                ai_warmup.paddlex_models_dir(), Path(r"C:\cache") / "official_models"
            )


class AvxAndMainTests(SimpleTestCase):
    def test_force_no_avx_env_disables_avx(self):
        with mock.patch.dict(os.environ, {"VIRA_FORCE_NO_AVX": "1"}):
            self.assertFalse(ai_warmup.avx_available())

    def test_main_reports_avx_missing_before_importing_paddle(self):
        out = io.StringIO()
        with mock.patch.dict(os.environ, {"VIRA_FORCE_NO_AVX": "1"}):
            with redirect_stdout(out):
                code = ai_warmup.main()
        self.assertEqual(code, 2)
        text = out.getvalue()
        self.assertIn("CHECK avx FAIL", text)
        self.assertIn("RESULT FAIL avx_missing", text)

class FailureDetailTests(SimpleTestCase):
    def test_model_failure_detail_names_missing_files(self):
        with tempfile.TemporaryDirectory() as tmp:
            detail = ai_warmup.model_failure_detail(
                RuntimeError("download failed"), Path(tmp)
            )
        self.assertIn("download failed", detail)
        self.assertIn("PP-OCRv6_medium_det/inference.json", detail)


class EncodingTests(SimpleTestCase):
    def test_non_ascii_detail_survives_a_cp1252_pipe(self):
        code = (
            "import ai_warmup; "
            "ai_warmup._configure_stdio(); "
            "ai_warmup._check('models', False, '??? ?? C:\\\\Users\\\\?????')"
        )
        env = dict(os.environ)
        env["PYTHONIOENCODING"] = "cp1252"  # the encoding Windows gives a piped child
        proc = subprocess.run(
            [sys.executable, "-c", code],
            capture_output=True,
            env=env,
            cwd=Path(__file__).resolve().parent.parent,
        )
        self.assertEqual(proc.returncode, 0, proc.stderr.decode("utf-8", "replace"))
        self.assertIn(b"CHECK models FAIL", proc.stdout)
        self.assertIn("?????".encode("utf-8"), proc.stdout)
