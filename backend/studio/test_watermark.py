"""Watermark tests: burn geometry, export wiring, and the watermark API.

The burn helper stamps a page's watermark image at 20% of the page width
with a 2% margin, into one of the nine grid positions. Rendered exports
(PDF/ZIP/PSD) always burn; the Clean ZIP burns only when the project's
`watermark_on_cleaned` toggle is on.
"""
import tempfile
import zipfile
from io import BytesIO
from pathlib import Path

from django.conf import settings
from django.core.files.uploadedfile import SimpleUploadedFile
from django.test import TestCase, override_settings
from PIL import Image
from rest_framework.test import APIClient

from . import services
from .jobs import JobContext
from .models import Job, Page, Project

RED = (255, 0, 0)
WHITE = (255, 255, 255)

# A 100x100 page with a 40x40 watermark scales to 20x20 at a 2px margin,
# so the stamp's centre lands here for each grid position.
EXPECTED_CENTRE = {
    "top-left": (12, 12),
    "top-center": (50, 12),
    "top-right": (88, 12),
    "mid-left": (12, 50),
    "center": (50, 50),
    "mid-right": (88, 50),
    "bottom-left": (12, 88),
    "bottom-center": (50, 88),
    "bottom-right": (88, 88),
}


class WatermarkTestBase(TestCase):
    """Shared fixtures: an isolated MEDIA_ROOT and a project with pages."""

    def setUp(self):
        self._media = tempfile.TemporaryDirectory()
        self._override = override_settings(MEDIA_ROOT=self._media.name)
        self._override.enable()
        self.addCleanup(self._override.disable)
        self.addCleanup(self._media.cleanup)

        self.project = Project.objects.create(name="Watermark Project")

    def write_watermark(self, name="logo.png", color=(255, 0, 0, 255),
                        size=(40, 40)):
        """Drop a watermark PNG into the project's media dir; return its URL."""
        directory = (Path(self._media.name) / "projects" / str(self.project.id)
                     / "watermarks")
        directory.mkdir(parents=True, exist_ok=True)
        Image.new("RGBA", size, color).save(directory / name, format="PNG")
        return f"/media/projects/{self.project.id}/watermarks/{name}"

    def make_page(self, position=Page.WatermarkPosition.BOTTOM_RIGHT,
                  watermark="", number=1, size=(100, 100)):
        return Page.objects.create(
            project=self.project, page_number=number,
            width=size[0], height=size[1],
            watermark_image=watermark, watermark_position=position)

    def assertPixel(self, image, xy, expected, tolerance=8):
        """Lossy codecs (JPEG/WebP) drift a little — allow a small gap."""
        got = image.getpixel(xy)[:3]
        for g, e in zip(got, expected):
            self.assertLessEqual(
                abs(g - e), tolerance,
                f"pixel {got} not within {tolerance} of {expected} at {xy}")


class BurnWatermarkGeometryTests(WatermarkTestBase):
    """`_burn_watermark` placement, scaling and passthrough behaviour."""

    def _white_page(self, size=(100, 100)):
        return Image.new("RGB", size, WHITE)

    def test_stamps_into_the_chosen_corner(self):
        url = self.write_watermark()
        page = self.make_page(watermark=url)

        out = services._burn_watermark(self._white_page(), page)

        self.assertEqual(out.getpixel((88, 88)), RED)
        self.assertEqual(out.getpixel((5, 5)), WHITE)

    def test_all_nine_positions_land_in_their_grid_cell(self):
        url = self.write_watermark()
        page = self.make_page(watermark=url)
        for position, (x, y) in EXPECTED_CENTRE.items():
            with self.subTest(position=position):
                page.watermark_position = position
                page.save(update_fields=["watermark_position"])
                out = services._burn_watermark(self._white_page(), page)
                self.assertEqual(out.getpixel((x, y)), RED,
                                 f"{position} did not stamp at {(x, y)}")
                # The 2% margin means no stamp ever reaches the very corner.
                self.assertEqual(out.getpixel((1, 1)), WHITE,
                                 f"{position} spilled into the margin")
                if position != "center":
                    self.assertEqual(out.getpixel((99 - x, 99 - y)), WHITE,
                                     f"{position} leaked past its cell")

    def test_watermark_width_is_twenty_percent_of_the_page(self):
        # A 40px-wide source on a 100px page must be downscaled to 20px,
        # leaving the 2% margin clear on both sides of the stamp.
        url = self.write_watermark()
        page = self.make_page(position=Page.WatermarkPosition.TOP_LEFT,
                              watermark=url)
        out = services._burn_watermark(self._white_page(), page)

        self.assertEqual(out.getpixel((1, 1)), WHITE)      # before margin
        self.assertEqual(out.getpixel((2, 2)), RED)        # stamp starts
        self.assertEqual(out.getpixel((21, 21)), RED)      # stamp ends
        self.assertEqual(out.getpixel((22, 22)), WHITE)    # past the stamp

    def test_result_is_rgb(self):
        url = self.write_watermark()
        page = self.make_page(watermark=url)
        out = services._burn_watermark(self._white_page(), page)
        self.assertEqual(out.mode, "RGB")

    def test_semi_transparent_watermark_blends_with_the_page(self):
        url = self.write_watermark(color=(255, 0, 0, 0))
        page = self.make_page(watermark=url)
        out = services._burn_watermark(self._white_page(), page)
        self.assertEqual(out.getpixel((88, 88)), WHITE)

    def test_traversal_url_resolves_outside_media_to_nothing(self):
        page = self.make_page(watermark="/media/../outside.png")

        self.assertIsNone(services._watermark_path(page))

    def test_page_without_a_watermark_is_untouched(self):
        page = self.make_page(watermark="")
        source = self._white_page()

        out = services._burn_watermark(source, page)

        self.assertEqual(out.size, source.size)
        self.assertEqual(out.getpixel((88, 88)), WHITE)
        self.assertEqual(out.getpixel((5, 5)), WHITE)

    def test_missing_watermark_file_is_untouched(self):
        page = self.make_page(
            watermark=f"/media/projects/{self.project.id}/watermarks/gone.png")
        source = self._white_page()

        out = services._burn_watermark(source, page)

        self.assertEqual(out.getpixel((88, 88)), WHITE)
        self.assertEqual(out.getpixel((5, 5)), WHITE)


class RenderedExportBurnTests(WatermarkTestBase):
    """Rendered exports always burn the watermark (cached-render path)."""

    def setUp(self):
        super().setUp()
        self.page = self.make_page(size=(1200, 800))
        rendered = (Path(self._media.name) / "projects" / str(self.project.id)
                    / "rendered")
        rendered.mkdir(parents=True, exist_ok=True)
        Image.new("RGB", (1200, 800), WHITE).save(
            rendered / "page-1.jpg", format="JPEG", quality=95)

    def _run_zip(self):
        job = Job.objects.create(project=self.project, kind=Job.Kind.APPLY,
                                 params={"formats": ["zip"]})
        result = services.run_apply(JobContext(job))
        path = Path(settings.MEDIA_ROOT) / result["files"][0]["url"].removeprefix("/media/")
        with zipfile.ZipFile(path) as zf:
            with Image.open(zf.open(zf.namelist()[0])) as im:
                return im.convert("RGB")

    def test_zip_export_is_stamped(self):
        self.page.watermark_image = self.write_watermark()
        self.page.save(update_fields=["watermark_image"])

        out = self._run_zip()

        # 20% of 1200 = 240px stamp inset 24px from the bottom-right.
        self.assertPixel(out, (1056, 656), RED)
        self.assertPixel(out, (30, 30), WHITE)

    def test_zip_export_is_clean_without_a_watermark(self):
        out = self._run_zip()

        self.assertPixel(out, (1056, 656), WHITE)

    def test_export_leaves_the_rendered_cache_unstamped(self):
        """Exports burn into copies; the on-disk cache must stay clean.

        If a run ever wrote the stamp back to `rendered/page-1.jpg`, the
        next export would stack a second stamp on top of the first.
        """
        rendered_file = (Path(settings.MEDIA_ROOT) / "projects"
                         / str(self.project.id) / "rendered" / "page-1.jpg")
        before = rendered_file.read_bytes()
        self.page.watermark_image = self.write_watermark()
        self.page.save(update_fields=["watermark_image"])

        self._run_zip()

        self.assertEqual(rendered_file.read_bytes(), before,
                         "the rendered cache must not be mutated by an export")


class CleanZipToggleTests(WatermarkTestBase):
    """The Clean ZIP burns only when `watermark_on_cleaned` is on."""

    def setUp(self):
        super().setUp()
        self.page = self.make_page(watermark=self.write_watermark(),
                                   size=(100, 100))
        cleaned = (Path(self._media.name) / "projects" / str(self.project.id)
                   / "cleaned")
        cleaned.mkdir(parents=True, exist_ok=True)
        Image.new("RGB", (100, 100), WHITE).save(
            cleaned / "page-1.jpg", format="JPEG", quality=95)

    def _run(self):
        job = Job.objects.create(project=self.project, kind=Job.Kind.APPLY,
                                 params={"formats": ["clean_zip"],
                                         "image_format": "jpg"})
        result = services.run_apply(JobContext(job))
        path = Path(settings.MEDIA_ROOT) / result["files"][0]["url"].removeprefix("/media/")
        with zipfile.ZipFile(path) as zf:
            with Image.open(zf.open("page_001.jpg")) as im:
                return im.convert("RGB")

    def test_toggle_on_stamps_the_cleaned_pages(self):
        self.project.watermark_on_cleaned = True
        self.project.save(update_fields=["watermark_on_cleaned"])

        out = self._run()

        self.assertPixel(out, (88, 88), RED)

    def test_toggle_off_leaves_the_cleaned_pages_alone(self):
        out = self._run()

        self.assertPixel(out, (88, 88), WHITE)


class WatermarkApiTests(WatermarkTestBase):
    """Upload + apply endpoints the modal drives."""

    def setUp(self):
        super().setUp()
        self.client = APIClient()
        self.pages = [self.make_page(number=n, size=(100, 100))
                      for n in (1, 2, 3)]
        self.upload_url = f"/api/projects/{self.project.id}/watermarks"
        self.apply_url = f"/api/projects/{self.project.id}/watermark"

    def _png_bytes(self, size=(40, 40)):
        buf = BytesIO()
        Image.new("RGBA", size, (255, 0, 0, 255)).save(buf, format="PNG")
        return buf.getvalue()

    def _upload(self, name="logo.png", content=None):
        return self.client.post(
            self.upload_url,
            {"image": SimpleUploadedFile(name, content or self._png_bytes(),
                                         "image/png")},
            format="multipart")

    def test_upload_saves_the_file_and_returns_its_url(self):
        response = self._upload()

        self.assertEqual(response.status_code, 201, response.data)
        url = response.data["url"]
        self.assertTrue(url.startswith(
            f"/media/projects/{self.project.id}/watermarks/"))
        path = Path(settings.MEDIA_ROOT) / url.removeprefix("/media/")
        self.assertTrue(path.exists())

    def test_upload_rejects_a_non_image_extension(self):
        response = self._upload(name="notes.txt", content=b"hello")

        self.assertEqual(response.status_code, 400)
        self.assertIn("error", response.data)

    def test_upload_rejects_a_missing_file(self):
        response = self.client.post(self.upload_url, {}, format="multipart")

        self.assertEqual(response.status_code, 400)

    def test_upload_rejects_an_oversized_image(self):
        response = self._upload(name="big.png",
                                content=b"x" * (5 * 1024 * 1024 + 1))

        self.assertEqual(response.status_code, 400)
        self.assertIn("5 MB", response.data["error"])

    def test_apply_sets_one_page_only(self):
        url = self._upload().data["url"]

        response = self.client.post(
            self.apply_url,
            {"pages": [str(self.pages[0].id)], "image": url,
             "position": "top-left"},
            format="json")

        self.assertEqual(response.status_code, 200, response.data)
        self.assertEqual(response.data["updated"], 1)
        self.pages[0].refresh_from_db()
        self.pages[1].refresh_from_db()
        self.assertEqual(self.pages[0].watermark_image, url)
        self.assertEqual(self.pages[0].watermark_position, "top-left")
        self.assertEqual(self.pages[1].watermark_image, "")

    def test_apply_all_touches_every_page(self):
        url = self._upload().data["url"]

        response = self.client.post(
            self.apply_url,
            {"pages": "all", "image": url, "position": "bottom-center"},
            format="json")

        self.assertEqual(response.data["updated"], 3)
        for page in self.pages:
            page.refresh_from_db()
            self.assertEqual(page.watermark_image, url)
            self.assertEqual(page.watermark_position, "bottom-center")

    def test_apply_can_clear_the_image(self):
        url = self._upload().data["url"]
        self.client.post(self.apply_url,
                         {"pages": "all", "image": url}, format="json")

        response = self.client.post(self.apply_url,
                                    {"pages": "all", "image": ""},
                                    format="json")

        self.assertEqual(response.data["updated"], 3)
        self.pages[0].refresh_from_db()
        self.assertEqual(self.pages[0].watermark_image, "")

    def test_apply_toggles_on_cleaned_project_wide(self):
        response = self.client.post(self.apply_url, {"on_cleaned": True},
                                    format="json")

        self.assertEqual(response.status_code, 200)
        self.assertTrue(response.data["on_cleaned"])
        self.project.refresh_from_db()
        self.assertTrue(self.project.watermark_on_cleaned)

    def test_apply_rejects_an_unknown_position(self):
        response = self.client.post(
            self.apply_url, {"pages": "all", "position": "diagonal"},
            format="json")

        self.assertEqual(response.status_code, 400)

    def test_apply_rejects_a_foreign_image_url(self):
        response = self.client.post(
            self.apply_url,
            {"pages": "all", "image": "/media/projects/other/watermarks/x.png"},
            format="json")

        self.assertEqual(response.status_code, 400)

    def test_apply_rejects_a_traversal_image_url(self):
        evil = (f"/media/projects/{self.project.id}/watermarks/"
                "../../../secret.png")
        response = self.client.post(self.apply_url,
                                    {"pages": "all", "image": evil},
                                    format="json")

        self.assertEqual(response.status_code, 400)

    def test_apply_rejects_malformed_page_ids_as_400(self):
        response = self.client.post(
            self.apply_url, {"pages": ["not-a-uuid"], "position": "top-left"},
            format="json")

        self.assertEqual(response.status_code, 400)

    def test_rejected_request_does_not_half_apply_on_cleaned(self):
        """Validation runs first — a 400 must not save the toggle anyway."""
        response = self.client.post(
            self.apply_url, {"on_cleaned": True, "position": "diagonal"},
            format="json")

        self.assertEqual(response.status_code, 400)
        self.project.refresh_from_db()
        self.assertFalse(self.project.watermark_on_cleaned)

    def test_apply_rejects_pages_without_image_or_position(self):
        response = self.client.post(self.apply_url, {"pages": "all"},
                                    format="json")

        self.assertEqual(response.status_code, 400)

    def test_page_detail_exposes_the_watermark_fields(self):
        url = self._upload().data["url"]
        self.client.post(self.apply_url,
                         {"pages": [str(self.pages[0].id)], "image": url,
                          "position": "mid-right"},
                         format="json")

        response = self.client.get(
            f"/api/projects/{self.project.id}/pages/{self.pages[0].id}")

        self.assertEqual(response.status_code, 200, response.data)
        self.assertEqual(response.data["watermark_image_url"], url)
        self.assertEqual(response.data["watermark_position"], "mid-right")
