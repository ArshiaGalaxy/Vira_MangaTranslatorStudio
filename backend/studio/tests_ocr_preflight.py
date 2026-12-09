"""OCR health endpoint + Extract/ReOCR preflight (spec 6.5)."""
import uuid
from datetime import datetime, timedelta, timezone
from pathlib import Path
from unittest import mock

from django.test import SimpleTestCase
from rest_framework.response import Response
from rest_framework.test import APIRequestFactory

from studio import ocr_health
from studio.views import OcrHealthView, ProjectViewSet

REASON_CODES = ("not_installed", "avx_missing", "paddle_import_failed",
                "paddleocr_import_failed", "models_missing",
                "python_runtime_missing")


def err(reason: str, detail: str = "") -> dict:
    return {"status": "error", "reason": reason, "detail": detail,
            "avx": True, "engine": "PP-OCRv6", "ai_packages": "installed",
            "updated_at": "2026-12-06T10:00:00Z"}


class PersianTableTests(SimpleTestCase):
    def test_every_reason_code_has_copy_and_a_fix_hint(self):
        for code in REASON_CODES:
            self.assertIn(code, ocr_health.PERSIAN, code)
            self.assertTrue(ocr_health.PERSIAN[code].strip(), code)
            self.assertIn(code, ocr_health.FIXES, code)

    def test_the_table_has_no_extra_or_missing_codes(self):
        self.assertEqual(set(ocr_health.PERSIAN), set(REASON_CODES) | {"unknown"})
        self.assertEqual(set(ocr_health.FIXES), set(REASON_CODES) | {"unknown"})


class PreflightTests(SimpleTestCase):
    def test_a_healthy_engine_is_not_blocked(self):
        self.assertIsNone(ocr_health.preflight({"status": "ok", "reason": "ok"}))

    def test_every_reason_code_blocks_with_a_persian_payload(self):
        for code in REASON_CODES:
            p = ocr_health.preflight(err(code, "boom"))
            self.assertIsNotNone(p, code)
            self.assertEqual(p["code"], code)
            # Persian script, not a raw code (the spec copy for models/runtime
            # does not literally contain the word "متن").
            self.assertRegex(p["error"], r"[\u0600-\u06FF]", code)
            self.assertTrue(p["fix"], code)

    def test_an_unknown_reason_still_blocks(self):
        p = ocr_health.preflight(err("something_new"))
        self.assertIsNotNone(p)
        self.assertEqual(p["code"], "something_new")
        self.assertTrue(p["error"])


class StalenessTests(SimpleTestCase):
    def test_missing_file_is_stale(self):
        self.assertTrue(ocr_health.is_stale({"updated_at": "nonsense"}))

    def test_a_25_hour_old_file_is_stale(self):
        old = (datetime.now(timezone.utc) - timedelta(hours=25)) \
            .strftime("%Y-%m-%dT%H:%M:%SZ")
        self.assertTrue(ocr_health.is_stale({"updated_at": old}))

    def test_a_fresh_file_is_not_stale(self):
        now = datetime.now(timezone.utc)
        fresh = now.strftime("%Y-%m-%dT%H:%M:%SZ")
        with mock.patch.object(ocr_health, "marker_path", return_value=None):
            self.assertFalse(ocr_health.is_stale({"updated_at": fresh}, now))


class ProbeFailureTests(SimpleTestCase):
    def test_python_cannot_start_is_reported_as_runtime_missing(self):
        with mock.patch("subprocess.run", side_effect=OSError("no python")):
            h = ocr_health.run_probe()
        self.assertEqual(h["reason"], "python_runtime_missing")
        self.assertEqual(h["status"], "error")

    def test_a_hanging_probe_is_reported_not_hung(self):
        import subprocess
        with mock.patch("subprocess.run",
                        side_effect=subprocess.TimeoutExpired("py", 60)):
            h = ocr_health.run_probe()
        self.assertEqual(h["reason"], "paddle_import_failed")
        self.assertIn("timed out", h["detail"])


class EndpointTests(SimpleTestCase):
    def setUp(self):
        self.factory = APIRequestFactory()

    def test_get_ocr_health_returns_the_probe_payload(self):
        with mock.patch.object(ocr_health, "get_health",
                               return_value=err("models_missing")):
            response = OcrHealthView.as_view()(self.factory.get("/api/ocr-health"))
        self.assertEqual(response.status_code, 200)
        self.assertEqual(response.data["reason"], "models_missing")

    def _call_extract(self, health, body=None):
        with mock.patch.object(ocr_health, "get_health", return_value=health), \
             mock.patch.object(ProjectViewSet, "get_object",
                               return_value=mock.Mock()), \
             mock.patch.object(ProjectViewSet, "_start_job",
                               return_value=Response({}, status=202)) as start:
            view = ProjectViewSet.as_view({"post": "extract"})
            request = self.factory.post("/api/projects/x/extract",
                                        body or {}, format="json")
            response = view(request, pk=str(uuid.uuid4()))
        return response, start

    def test_extract_is_blocked_with_a_400_when_the_engine_is_broken(self):
        response, start = self._call_extract(err("not_installed"))
        self.assertEqual(response.status_code, 400)
        self.assertEqual(response.data["code"], "not_installed")
        self.assertTrue(response.data["error"])
        start.assert_not_called()

    def test_extract_runs_when_the_engine_is_healthy(self):
        response, start = self._call_extract(
            {"status": "ok", "reason": "ok"}, {"pdf_type": "manga"})
        start.assert_called_once()
        self.assertNotEqual(response.status_code, 400)

    def test_reocr_is_blocked_too(self):
        with mock.patch.object(ocr_health, "get_health",
                               return_value=err("models_missing")), \
             mock.patch.object(ProjectViewSet, "get_object",
                               return_value=mock.Mock()), \
             mock.patch.object(ProjectViewSet, "_start_job") as start:
            view = ProjectViewSet.as_view({"post": "reocr"})
            request = self.factory.post("/api/projects/x/reocr",
                                        {"page_number": 3}, format="json")
            response = view(request, pk=str(uuid.uuid4()))
        self.assertEqual(response.status_code, 400)
        self.assertEqual(response.data["code"], "models_missing")
        start.assert_not_called()
