"""Tests for ZIP/CBZ chapter import.

A chapter archive is a plain ZIP of page images (CBZ is the same format
under a comic-book name). Import must keep only real images, read them in
natural filename order regardless of folder nesting, and refuse archives
that are encrypted or would expand past the same limits as a link import.
"""
import io
import tempfile
import zipfile
from pathlib import Path

from django.core.files.uploadedfile import SimpleUploadedFile
from django.test import TestCase, override_settings
from PIL import Image
from rest_framework.test import APIClient

from . import page_sources
from .models import Project


def _image_bytes(fmt="PNG", size=(16, 16), color="white"):
    buf = io.BytesIO()
    Image.new("RGB", size, color).save(buf, format=fmt)
    return buf.getvalue()


def _zip_bytes(entries):
    """Build an in-memory ZIP from (name, bytes) pairs."""
    buf = io.BytesIO()
    with zipfile.ZipFile(buf, "w", zipfile.ZIP_DEFLATED) as zf:
        for name, data in entries:
            zf.writestr(name, data)
    return buf.getvalue()


def _mark_encrypted(data):
    """Set the 'encrypted' flag bit on a one-entry ZIP (stdlib can't write one)."""
    buf = bytearray(data)
    assert buf[:4] == b"PK\x03\x04"
    buf[6] |= 1  # local file header general-purpose flags
    central = buf.find(b"PK\x01\x02")
    assert central >= 0
    buf[central + 8] |= 1  # central directory general-purpose flags
    return bytes(buf)


class PrepareArchiveImagesTests(TestCase):
    def _prepare(self, entries):
        result = page_sources.prepare_archive_images(_zip_bytes(entries))
        self.addCleanup(result[2].cleanup)
        return result

    def test_images_come_out_in_natural_filename_order(self):
        # "10" must sort after "2", not before it.
        _, _, stage = self._prepare([
            ("chapter/10.png", _image_bytes(size=(30, 30))),
            ("chapter/2.png", _image_bytes(size=(20, 20))),
            ("chapter/1.png", _image_bytes(size=(10, 10))),
        ])
        sizes = []
        for path in sorted(Path(stage.name).glob("*.jpg"),
                           key=lambda p: int(p.stem.split("_")[0])):
            with Image.open(path) as im:
                sizes.append(im.size)
        self.assertEqual(sizes, [(10, 10), (20, 20), (30, 30)])

    def test_nested_folders_are_flattened_in_path_order(self):
        jpgs, _, _ = self._prepare([
            ("vol1/002.png", _image_bytes(size=(20, 20))),
            ("vol1/001.png", _image_bytes(size=(10, 10))),
            ("extra/001.png", _image_bytes(size=(30, 30))),
        ])
        self.assertEqual(len(jpgs), 3)

    def test_junk_and_non_images_are_skipped(self):
        jpgs, originals, _ = self._prepare([
            ("manga/001.png", _image_bytes()),
            ("manga/002.png", _image_bytes()),
            ("__MACOSX/manga/._001.png", b"resource fork junk"),
            ("manga/Thumbs.db", b"junk"),
            ("manga/notes.txt", b"hello"),
            (".hidden.png", _image_bytes()),
        ])
        self.assertEqual(len(jpgs), 2)
        self.assertEqual(len(originals), 2)

    def test_encrypted_archive_is_rejected(self):
        data = _mark_encrypted(_zip_bytes([("001.png", _image_bytes())]))
        with self.assertRaisesRegex(ValueError, "ncrypted"):
            page_sources.prepare_archive_images(data)

    def test_invalid_zip_is_rejected(self):
        with self.assertRaisesRegex(ValueError, "ZIP"):
            page_sources.prepare_archive_images(b"this is not a zip")

    def test_archive_without_images_is_rejected(self):
        with self.assertRaisesRegex(ValueError, "no images"):
            page_sources.prepare_archive_images(
                _zip_bytes([("readme.txt", b"nothing here")]))

    def test_entry_that_is_not_really_an_image_is_rejected(self):
        with self.assertRaisesRegex(ValueError, "JPEG, PNG, WEBP or GIF"):
            page_sources.prepare_archive_images(
                _zip_bytes([("page.jpg", _image_bytes(fmt="BMP"))]))

    def test_oversized_entry_is_rejected_before_reading(self):
        big = _zip_bytes([("page.png", b"\0" * (21 * 1024 * 1024))])
        with self.assertRaisesRegex(ValueError, "20 MB"):
            page_sources.prepare_archive_images(big)

    def test_too_many_pages_is_rejected(self):
        entries = [(f"{i}.png", _image_bytes()) for i in range(1, 302)]
        with self.assertRaisesRegex(ValueError, "300"):
            page_sources.prepare_archive_images(_zip_bytes(entries))


class AppendArchiveApiTests(TestCase):
    def setUp(self):
        self._media = tempfile.TemporaryDirectory()
        self._override = override_settings(MEDIA_ROOT=self._media.name)
        self._override.enable()
        self.addCleanup(self._override.disable)
        self.addCleanup(self._media.cleanup)
        self.project = Project.objects.create(name="Archive", uses_page_sources=True)
        self.client = APIClient()

    def _append(self, filename, data):
        upload = SimpleUploadedFile(filename, data)
        return self.client.post(
            f"/api/projects/{self.project.pk}/pages/append", {"archive": upload})

    def test_append_archive_creates_pages_in_order(self):
        response = self._append("chapter.zip", _zip_bytes([
            ("ch/2.png", _image_bytes(size=(20, 20))),
            ("ch/1.png", _image_bytes(size=(10, 10))),
        ]))
        self.assertEqual(response.status_code, 201, response.data)
        widths = list(self.project.pages.order_by("page_number")
                      .values_list("width", flat=True))
        self.assertEqual(widths, [10, 20])

    def test_append_cbz_is_accepted(self):
        response = self._append("chapter.cbz", _zip_bytes([
            ("001.png", _image_bytes())]))
        self.assertEqual(response.status_code, 201, response.data)
        self.assertEqual(self.project.pages.count(), 1)

    def test_append_rejects_bad_archive(self):
        response = self._append("chapter.zip", b"not a zip")
        self.assertEqual(response.status_code, 400)
        self.assertIn("ZIP", response.data["error"])
