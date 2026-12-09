import os
import subprocess
import sys
import tempfile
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
                (root / name / "inference.onnx").write_bytes(b"x")
                (root / name / "inference.yml").write_text("x")
            self.assertEqual(ai_warmup.missing_model_files(root), [])

    def test_empty_model_file_counts_as_missing(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            for name in ai_warmup.REQUIRED_MODELS:
                (root / name).mkdir()
                (root / name / "inference.onnx").write_bytes(b"")
                (root / name / "inference.yml").write_text("x")
            missing = ai_warmup.missing_model_files(root)
            self.assertEqual(len(missing), 3)

    def test_models_dir_honors_vira_ocr_models_env(self):
        with tempfile.TemporaryDirectory() as tmp:
            det = Path(tmp) / "PP-OCRv6_medium_det"
            det.mkdir()
            (det / "inference.onnx").write_bytes(b"x")
            with mock.patch.dict(os.environ, {"VIRA_OCR_MODELS": tmp}):
                self.assertEqual(ai_warmup.ocr_models_dir(), Path(tmp))


class FailureDetailTests(SimpleTestCase):
    def test_model_failure_detail_names_missing_files(self):
        with tempfile.TemporaryDirectory() as tmp:
            detail = ai_warmup.model_failure_detail(
                RuntimeError("download failed"), Path(tmp)
            )
        self.assertIn("download failed", detail)
        self.assertIn("PP-OCRv6_medium_det/inference.onnx", detail)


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
