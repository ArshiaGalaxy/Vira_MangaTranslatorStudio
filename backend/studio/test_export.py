"""Tests for the Clean ZIP export (cleaned pages only, JPG or WebP).

The Clean ZIP option packages every page that has been through the Clean
step — original text erased and inpainted — into a single ZIP of image
files, without any translations. Pages not yet cleaned are skipped.
"""
import tempfile
import zipfile
from pathlib import Path

from django.conf import settings
from django.test import TestCase, override_settings
from PIL import Image

from . import services
from .jobs import JobContext
from .models import Job, Page, Project
from .serializers import ApplyParamsSerializer


class CleanZipExportTests(TestCase):
    def setUp(self):
        self._media = tempfile.TemporaryDirectory()
        self._override = override_settings(MEDIA_ROOT=self._media.name)
        self._override.enable()
        self.addCleanup(self._override.disable)
        self.addCleanup(self._media.cleanup)

        self.project = Project.objects.create(name="My Project")
        for n in (1, 2, 3):
            Page.objects.create(project=self.project, page_number=n,
                                width=16, height=16)

    def _write_cleaned(self, page_number, color):
        directory = (Path(self._media.name) / "projects" / str(self.project.id)
                     / "cleaned")
        directory.mkdir(parents=True, exist_ok=True)
        Image.new("RGB", (16, 16), color).save(
            directory / f"page-{page_number}.jpg", format="JPEG")

    def _run(self, image_format="jpg"):
        job = Job.objects.create(
            project=self.project, kind=Job.Kind.APPLY,
            params={"formats": ["clean_zip"], "image_format": image_format})
        return services.run_apply(JobContext(job))

    def _open_zip(self, result):
        url = result["files"][0]["url"]
        path = Path(settings.MEDIA_ROOT) / url.removeprefix("/media/")
        return zipfile.ZipFile(path)

    def _assert_pixel_close(self, im, xy, expected, tolerance=8):
        """Lossy codecs (JPEG/WebP) shift values slightly — allow a small drift."""
        got = im.getpixel(xy)
        for g, e in zip(got, expected):
            self.assertLessEqual(abs(g - e), tolerance,
                                 f"pixel {got} not within {tolerance} of {expected}")

    def test_zip_contains_only_cleaned_pages_as_jpg(self):
        # Pages 1 and 3 cleaned; page 2 not yet — it must be skipped.
        self._write_cleaned(1, (200, 30, 30))
        self._write_cleaned(3, (30, 30, 200))

        result = self._run("jpg")

        with self._open_zip(result) as zf:
            names = sorted(zf.namelist())
            self.assertEqual(names, ["page_001.jpg", "page_003.jpg"])
            with Image.open(zf.open("page_001.jpg")) as im:
                self.assertEqual(im.format, "JPEG")
                self._assert_pixel_close(im, (8, 8), (200, 30, 30))
            with Image.open(zf.open("page_003.jpg")) as im:
                self.assertEqual(im.format, "JPEG")
        self.assertIn("clean.zip", result["files"][0]["name"])

    def test_zip_uses_webp_when_requested(self):
        self._write_cleaned(1, (10, 200, 10))

        result = self._run("webp")

        with self._open_zip(result) as zf:
            self.assertEqual(sorted(zf.namelist()), ["page_001.webp"])
            with Image.open(zf.open("page_001.webp")) as im:
                self.assertEqual(im.format, "WEBP")
                self._assert_pixel_close(im, (8, 8), (10, 200, 10))

    def test_no_cleaned_pages_raises_helpful_error(self):
        with self.assertRaises(RuntimeError) as ctx:
            self._run("jpg")
        self.assertIn("cleaned", str(ctx.exception).lower())

    def test_project_marked_done_after_export(self):
        self._write_cleaned(1, (5, 5, 5))
        self._run("jpg")
        self.project.refresh_from_db()
        self.assertEqual(self.project.status, Project.Status.DONE)


class ApplySerializerCleanZipTests(TestCase):
    def test_accepts_clean_zip_with_image_format(self):
        s = ApplyParamsSerializer(
            data={"formats": ["clean_zip"], "image_format": "webp"})
        self.assertTrue(s.is_valid(), s.errors)
        self.assertEqual(s.validated_data["image_format"], "webp")

    def test_image_format_defaults_to_jpg(self):
        s = ApplyParamsSerializer(data={"formats": ["clean_zip"]})
        self.assertTrue(s.is_valid(), s.errors)
        self.assertEqual(s.validated_data["image_format"], "jpg")

    def test_rejects_unknown_image_format(self):
        s = ApplyParamsSerializer(
            data={"formats": ["clean_zip"], "image_format": "png"})
        self.assertFalse(s.is_valid())

    def test_legacy_formats_still_accepted(self):
        s = ApplyParamsSerializer(data={"formats": ["pdf", "zip", "psd"]})
        self.assertTrue(s.is_valid(), s.errors)
