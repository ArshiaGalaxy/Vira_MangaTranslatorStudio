"""Clean erases untranslated blocks; empty ones only after confirmation.

``include_empty`` gates the *completely empty* block class (no original text
and no translation — e.g. a fresh double-click box). Blocks that carry
original OCR text but no translation are always erased; SFX blocks are never
erased. A Clean run with nothing to erase must still write the cleaned
artifact (cleaned = original), otherwise Render stays locked for
untranslated-only projects.
"""
import tempfile
from pathlib import Path
from unittest.mock import patch

from django.conf import settings
from django.test import TestCase, override_settings
from PIL import Image

from . import services
from .jobs import JobContext
from .models import Job, Page, Project, TextBlock


class CleanIncludeEmptyTests(TestCase):
    def setUp(self):
        self._media = tempfile.TemporaryDirectory()
        self._override = override_settings(MEDIA_ROOT=self._media.name)
        self._override.enable()
        self.addCleanup(self._override.disable)
        self.addCleanup(self._media.cleanup)

        # "color" keeps the inpaint path off the optional cv2/lama backends.
        self.project = Project.objects.create(
            name="P", inpaint_config={"method": "color"})
        self._media = self._media  # media override from the subclass
        self.page = Page.objects.create(project=self.project, page_number=1,
                                        width=64, height=64)
        self._write_source()
        self.captured: list[dict] = []

    def _write_source(self):
        directory = (Path(self._media.name) / "projects" / str(self.project.id)
                     / "pages")
        directory.mkdir(parents=True, exist_ok=True)
        Image.new("RGB", (64, 64), (250, 250, 250)).save(
            directory / "page-1.jpg", format="JPEG")

    def _block(self, original_text="", translation="", block_type="dialog"):
        return TextBlock.objects.create(
            project=self.project, page=self.page, key=f"p1_{original_text or 'x'}",
            original_text=original_text, translation=translation,
            block_type=block_type, x1=5, y1=5, x2=45, y2=35, order=0)

    def _run(self, include_empty=None):
        params: dict = {}
        if include_empty is not None:
            params["include_empty"] = include_empty

        def fake_inpaint(image, regions, **kwargs):
            self.captured.extend(regions)
            return image

        job = Job.objects.create(project=self.project, kind=Job.Kind.CLEAN,
                                 params=params)
        with patch("comic_translator.inpaint.inpaint_batch",
                   side_effect=fake_inpaint):
            return services.run_clean(JobContext(job))

    def _cleaned_path(self):
        return (Path(self._media.name) / "projects" / str(self.project.id)
                / "cleaned" / "page-1.jpg")

    def test_text_but_untranslated_block_is_always_erased(self):
        blk = self._block(original_text="こんにちは")

        self._run()  # include_empty absent → False

        regions = [(r["x1"], r["y1"], r["x2"], r["y2"]) for r in self.captured]
        self.assertIn((blk.x1, blk.y1, blk.x2, blk.y2), regions)

    def test_completely_empty_block_skipped_by_default(self):
        self._block(original_text="", translation="")

        self._run(include_empty=False)

        self.assertEqual(self.captured, [])

    def test_completely_empty_block_erased_when_confirmed(self):
        blk = self._block(original_text="", translation="")

        self._run(include_empty=True)

        regions = [(r["x1"], r["y1"], r["x2"], r["y2"]) for r in self.captured]
        self.assertIn((blk.x1, blk.y1, blk.x2, blk.y2), regions)

    def test_sfx_block_never_erased_either_way(self):
        self._block(original_text="ドン", translation="boom",
                    block_type="sfx")

        self._run(include_empty=False)
        self.assertEqual(self.captured, [])
        self._run(include_empty=True)
        self.assertEqual(self.captured, [])

    def test_declined_clean_still_marks_page_cleaned(self):
        # Untranslated-only project: the user declined the empty blocks and
        # the run has nothing to erase — it must still write cleaned=original
        # so the Render step unlocks.
        self._block(original_text="こんにちは", translation="")

        result = self._run(include_empty=False)

        self.assertEqual(result["cleaned"], [1])
        self.assertTrue(self._cleaned_path().exists())
        self.project.refresh_from_db()
        self.assertEqual(self.project.status, Project.Status.READY)

    def test_noop_clean_marks_cleaned_without_any_blocks(self):
        result = self._run()

        self.assertEqual(result["cleaned"], [1])
        self.assertTrue(self._cleaned_path().exists())


class BrushMarkPaddingTests(TestCase):
    """The brush erases what the user painted — plus a small fixed buffer.

    The mark polygon used to be inflated twice: once by BRUSH_EXTRA_PAD_PX
    and again by the engine's config padding_x/y (30px) — a stroke drawn
    tight around text erased ~38px beyond the line on every side.
    """

    def setUp(self):
        self._media = tempfile.TemporaryDirectory()
        self._override = override_settings(MEDIA_ROOT=self._media.name)
        self._override.enable()
        self.addCleanup(self._override.disable)
        self.addCleanup(self._media.cleanup)

        # "color" keeps the inpaint path off the optional cv2/lama backends.
        self.project = Project.objects.create(
            name="P", inpaint_config={"method": "color"})
        self.page = Page.objects.create(project=self.project, page_number=1,
                                        width=64, height=64)

    def _square_mark(self):
        from .models import MaskMark

        return MaskMark.objects.create(
            project=self.project, page=self.page,
            points=[[10, 10], [50, 10], [50, 50], [10, 50]])

    def test_region_bbox_inflates_by_the_small_brush_pad_only(self):
        from . import services

        self._square_mark()
        regions = services._mask_regions_by_page(self.project)
        region = regions[1][0]
        # Owner: the brush erased far past the painted line — the pad is
        # pinned at 4px (was 8, plus the engine's 30px config padding).
        # approxPolyDP's contour simplification wobbles ~1px, allow +-2.
        self.assertEqual(services.BRUSH_EXTRA_PAD_PX, 4)
        self.assertAlmostEqual(region["x1"], 10 - 4, delta=2)
        self.assertAlmostEqual(region["y1"], 10 - 4, delta=2)
        self.assertAlmostEqual(region["x2"], 50 + 4, delta=2)
        self.assertAlmostEqual(region["y2"], 50 + 4, delta=2)

    def test_marks_group_inpaints_without_the_config_padding(self):
        captured: list[dict] = []

        def fake_inpaint(image, regions, **kwargs):
            captured.append(kwargs)
            return image

        from .models import Job, MaskMark

        MaskMark.objects.create(
            project=self.project, page=self.page,
            points=[[10, 10], [50, 10], [50, 50], [10, 50]])
        pages_dir = (Path(self._media.name) / "projects" / str(self.project.id)
                     / "pages")
        pages_dir.mkdir(parents=True, exist_ok=True)
        Image.new("RGB", (64, 64), (250, 250, 250)).save(
            pages_dir / "page-1.jpg", format="JPEG")
        job = Job.objects.create(project=self.project, kind=Job.Kind.CLEAN,
                                 params={})
        with patch("comic_translator.inpaint.inpaint_batch",
                   side_effect=fake_inpaint):
            services.run_clean(JobContext(job))

        # The brush-marks pass must NOT carry the text padding config.
        self.assertTrue(captured)
        self.assertTrue(all(kw.get("pad_x") == 0 and kw.get("pad_y") == 0
                            for kw in captured))


class CleanViewIncludeEmptyTests(TestCase):
    def setUp(self):
        self.project = Project.objects.create(name="P")

    def test_include_empty_reaches_the_job_params(self):
        with patch("studio.views.submit_job") as submit:
            submit.return_value = Job.objects.create(
                project=self.project, kind=Job.Kind.CLEAN, params={})
            response = self.client.post(
                f"/api/projects/{self.project.id}/clean",
                {"include_empty": "true"}, format="json")

        self.assertEqual(response.status_code, 202, response.data)
        self.assertIs(submit.call_args.args[2]["include_empty"], True)

    def test_include_empty_defaults_to_false(self):
        with patch("studio.views.submit_job") as submit:
            submit.return_value = Job.objects.create(
                project=self.project, kind=Job.Kind.CLEAN, params={})
            response = self.client.post(
                f"/api/projects/{self.project.id}/clean", {}, format="json")

        self.assertEqual(response.status_code, 202, response.data)
        self.assertIs(submit.call_args.args[2]["include_empty"], False)
