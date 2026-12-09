import json
import os
import subprocess
import sys
import tempfile
from pathlib import Path
from unittest import mock

from django.test import SimpleTestCase

import ocr_health

CODES = ("ok", "not_installed", "paddle_import_failed", "models_missing",
         "python_runtime_missing")


class CheckTests(SimpleTestCase):
    def test_force_hook_sets_every_reason_code(self):
        for code in ("not_installed", "paddle_import_failed", "models_missing"):
            with mock.patch.dict(os.environ, {"VIRA_HEALTH_FORCE": code}):
                h = ocr_health.check()
            self.assertEqual(h["status"], "error")
            self.assertEqual(h["reason"], code)

    def test_force_ok_reports_ok(self):
        with mock.patch.dict(os.environ, {"VIRA_HEALTH_FORCE": "ok"}):
            h = ocr_health.check()
        self.assertEqual(h["status"], "ok")
        self.assertEqual(h["reason"], "ok")
        self.assertEqual(h["engine"], "PP-OCRv6")
        self.assertIn(h["ai_packages"], ("installed", "not_installed"))

    def test_real_environment_returns_a_known_reason_and_valid_schema(self):
        h = ocr_health.check()
        self.assertIn(h["reason"], CODES)
        self.assertIn(h["status"], ("ok", "error"))
        self.assertIsInstance(h["avx"], bool)
        self.assertRegex(h["updated_at"], r"^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}Z$")

    def test_error_carries_a_single_line_detail(self):
        with mock.patch.dict(os.environ, {"VIRA_HEALTH_FORCE": "paddle_import_failed"}):
            h = ocr_health.check()
        self.assertTrue(h["detail"])
        self.assertNotIn("\n", h["detail"])


class PathAndMainTests(SimpleTestCase):
    def test_health_file_path_honours_the_override(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = str(Path(tmp) / "h.json")
            with mock.patch.dict(os.environ, {"VIRA_HEALTH_OUT": out}):
                self.assertEqual(ocr_health.health_file_path(), Path(out))

    def test_main_prints_one_json_line_and_writes_the_file(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = str(Path(tmp) / "h.json")
            env = dict(os.environ, VIRA_HEALTH_OUT=out, VIRA_HEALTH_FORCE="models_missing")
            p = subprocess.run(
                [sys.executable, str(Path(ocr_health.__file__)), "--json"],
                capture_output=True, text=True, env=env, timeout=60,
            )
            self.assertEqual(p.returncode, 2, p.stderr)
            lines = [l for l in p.stdout.splitlines() if l.strip()]
            self.assertEqual(len(lines), 1)
            self.assertEqual(json.loads(lines[0])["reason"], "models_missing")
            self.assertEqual(json.loads(Path(out).read_text(encoding="utf-8"))["reason"],
                             "models_missing")

    def test_main_exits_zero_when_healthy(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = str(Path(tmp) / "h.json")
            env = dict(os.environ, VIRA_HEALTH_OUT=out, VIRA_HEALTH_FORCE="ok")
            p = subprocess.run(
                [sys.executable, str(Path(ocr_health.__file__)), "--json"],
                capture_output=True, text=True, env=env, timeout=60,
            )
            self.assertEqual(p.returncode, 0, p.stderr)
            self.assertEqual(json.loads(p.stdout.strip())["status"], "ok")
