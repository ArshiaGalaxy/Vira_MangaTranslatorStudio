"""Clean erases translated blocks; untranslated ones only on confirmation.

``include_empty`` gates *all* untranslated blocks in a Clean run — both the
text-carrying class (original OCR text, no translation) and the completely
empty class (no original text and no translation, e.g. a fresh
double-click box). Declining keeps them: the original text stays visible
in the studio until Render/Export, where whatever is still untranslated
is emptied so final output never shows original text. SFX blocks are
never erased. A Clean run with nothing to erase must still write the
cleaned artifact (cleaned = original), otherwise Render stays locked for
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
        self.captured_kwargs: list[dict] = []

    def _write_source(self):
        directory = (Path(self._media.name) / "projects" / str(self.project.id)
                     / "pages")
        directory.mkdir(parents=True, exist_ok=True)
        Image.new("RGB", (64, 64), (250, 250, 250)).save(
            directory / "page-1.jpg", format="JPEG")

    def _block(self, original_text="", translation="", block_type="dialog",
               x1=5, y1=5, x2=45, y2=35, order=0, key=None):
        return TextBlock.objects.create(
            project=self.project, page=self.page,
            key=key or f"p1_{original_text or 'x'}",
            original_text=original_text, translation=translation,
            block_type=block_type, x1=x1, y1=y1, x2=x2, y2=y2, order=order)

    def _run(self, include_empty=None):
        params: dict = {}
        if include_empty is not None:
            params["include_empty"] = include_empty

        def fake_inpaint(image, regions, **kwargs):
            self.captured.extend(regions)
            self.captured_kwargs.append(kwargs)
            return image

        job = Job.objects.create(project=self.project, kind=Job.Kind.CLEAN,
                                 params=params)
        with patch("comic_translator.inpaint.inpaint_batch",
                   side_effect=fake_inpaint):
            return services.run_clean(JobContext(job))

    def _cleaned_path(self):
        return (Path(self._media.name) / "projects" / str(self.project.id)
                / "cleaned" / "page-1.jpg")

    def test_text_but_untranslated_block_kept_when_declined(self):
        # "No, only translated ones" must really keep text-carrying
        # untranslated blocks — the original text stays visible until
        # final Render/Export empties it.
        self._block(original_text="こんにちは")

        self._run(include_empty=False)

        self.assertEqual(self.captured, [])

    def test_text_but_untranslated_block_erased_when_confirmed(self):
        blk = self._block(original_text="こんにちは")

        self._run(include_empty=True)

        regions = [(r["x1"], r["y1"], r["x2"], r["y2"]) for r in self.captured]
        self.assertIn((blk.x1, blk.y1, blk.x2, blk.y2), regions)

    def test_translated_block_erased_even_when_declined(self):
        blk = self._block(original_text="こんにちは", translation="سلام")

        self._run(include_empty=False)

        regions = [(r["x1"], r["y1"], r["x2"], r["y2"]) for r in self.captured]
        self.assertIn((blk.x1, blk.y1, blk.x2, blk.y2), regions)

    def test_clean_stamp_records_erased_blocks(self):
        # Render uses this stamp to skip re-inpainting already-cleaned blocks.
        blk = self._block(original_text="こんにちは", translation="سلام")

        self._run(include_empty=False)

        stamp = services._read_clean_stamp(self.project, 1)
        self.assertIsNotNone(stamp)
        self.assertIn(blk.key, stamp)

    def test_clean_stamp_omits_kept_untranslated_blocks(self):
        blk = self._block(original_text="こんにちは")

        self._run(include_empty=False)

        stamp = services._read_clean_stamp(self.project, 1)
        self.assertIsNotNone(stamp)
        self.assertNotIn(blk.key, stamp)

    def test_blocks_pass_carries_no_padding_beyond_the_visible_mask(self):
        # Mask mode shows the text_boxes polygons + the block bbox exactly;
        # Clean must not erase a padded area beyond that.
        self._block(original_text="こんにちは", translation="سلام")

        self._run(include_empty=False)

        self.assertTrue(self.captured_kwargs)
        self.assertTrue(all(kw.get("pad_x") == 0 and kw.get("pad_y") == 0
                            for kw in self.captured_kwargs),
                        self.captured_kwargs)

    def test_clean_bumps_the_project_timestamp_for_cache_busting(self):
        # The frontend cache-busts page images with project.updated_at; a clean
        # that does not bump it keeps showing the previous image until reload.
        self._block(original_text="こんにちは", translation="سلام")
        before = self.project.updated_at

        self._run(include_empty=False)

        self.project.refresh_from_db()
        self.assertGreater(self.project.updated_at, before)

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
        # Untranslated-only project: the user declined the untranslated
        # blocks and the run has nothing to erase — it must still write
        # cleaned=original (block kept) so the Render step unlocks.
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


class CleanAllPagesTests(TestCase):
    """Project-wide Clean marks every page cleaned, even no-op pages."""

    def setUp(self):
        self._media = tempfile.TemporaryDirectory()
        self._override = override_settings(MEDIA_ROOT=self._media.name)
        self._override.enable()
        self.addCleanup(self._override.disable)
        self.addCleanup(self._media.cleanup)

        self.project = Project.objects.create(
            name="P", inpaint_config={"method": "color"})
        pages_dir = (Path(self._media.name) / "projects"
                     / str(self.project.id) / "pages")
        pages_dir.mkdir(parents=True)
        for number in (1, 2):
            Page.objects.create(project=self.project, page_number=number,
                                width=64, height=64)
            Image.new("RGB", (64, 64), (250, 250, 250)).save(
                pages_dir / f"page-{number}.jpg", format="JPEG")

    def _cleaned_path(self, number):
        return (Path(self._media.name) / "projects" / str(self.project.id)
                / "cleaned" / f"page-{number}.jpg")

    def test_pages_without_masks_are_marked_cleaned_too(self):
        page = self.project.pages.get(page_number=1)
        TextBlock.objects.create(
            project=self.project, page=page, key="p1_dialog",
            original_text="こんにちは", translation="سلام",
            block_type="dialog", x1=5, y1=5, x2=45, y2=35, order=0)
        job = Job.objects.create(project=self.project, kind=Job.Kind.CLEAN,
                                 params={})
        with patch("comic_translator.inpaint.inpaint_batch",
                   side_effect=lambda image, regions, **kw: image):
            result = services.run_clean(JobContext(job))

        self.assertEqual(result["cleaned"], [1, 2])
        self.assertTrue(self._cleaned_path(1).exists())
        self.assertTrue(self._cleaned_path(2).exists())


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

    def test_region_bbox_matches_the_painted_polygon(self):
        from . import services

        self._square_mark()
        regions = services._mask_regions_by_page(self.project)
        region = regions[1][0]
        # What you paint is what Clean erases: the stored polygon already
        # carries the full brush width and nothing is inflated on top of it.
        self.assertEqual(services.BRUSH_EXTRA_PAD_PX, 0)
        self.assertEqual(
            (region["x1"], region["y1"], region["x2"], region["y2"]),
            (10, 10, 50, 50))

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


class CleanStampPageShiftTests(TestCase):
    """The Clean stamp travels with cleaned/page-N.jpg when pages shift."""

    def setUp(self):
        self._media = tempfile.TemporaryDirectory()
        self._override = override_settings(MEDIA_ROOT=self._media.name)
        self._override.enable()
        self.addCleanup(self._override.disable)
        self.addCleanup(self._media.cleanup)
        self.project = Project.objects.create(name="P")
        for number in (1, 2):
            Page.objects.create(project=self.project, page_number=number,
                                width=10, height=10)
        self.cleaned = (Path(self._media.name) / "projects"
                        / str(self.project.id) / "cleaned")
        self.cleaned.mkdir(parents=True)
        for number in (1, 2):
            (self.cleaned / f"page-{number}.jpg").write_bytes(b"jpg")
            (self.cleaned / f"page-{number}.json").write_text(
                f"stamp-{number}", encoding="utf-8")

    def test_shift_moves_each_stamp_with_its_cleaned_image(self):
        from .page_sources import _shift_pages

        _shift_pages(self.project, pos=1, count=1)

        self.assertFalse((self.cleaned / "page-1.jpg").exists())
        self.assertFalse((self.cleaned / "page-1.json").exists())
        self.assertEqual((self.cleaned / "page-2.json").read_text("utf-8"),
                         "stamp-1")
        self.assertEqual((self.cleaned / "page-3.json").read_text("utf-8"),
                         "stamp-2")


class RenderErasesKeptOriginalsTests(TestCase):
    """Render erases originals kept by a declined Clean before drawing.

    Scenario: Clean with "No, only translated" keeps an untranslated
    text block's original glyphs in the cleaned image. When the block
    is later translated and Render runs (``use_batch_inpaint=True`` —
    the engine does NOT erase), services must erase every non-SFX
    block region first, so Persian never lands on original text and
    still-untranslated blocks end up empty in the output.
    """

    T = (10, 10, 50, 40)    # translated
    U = (90, 70, 130, 100)  # untranslated, text-carrying
    S = (90, 10, 130, 40)   # sfx

    def setUp(self):
        self._media = tempfile.TemporaryDirectory()
        self._override = override_settings(MEDIA_ROOT=self._media.name)
        self._override.enable()
        self.addCleanup(self._override.disable)
        self.addCleanup(self._media.cleanup)

        self.project = Project.objects.create(
            name="P", inpaint_config={"method": "color"})
        self.page = Page.objects.create(project=self.project, page_number=1,
                                        width=160, height=120)
        self._dir = (Path(self._media.name) / "projects"
                     / str(self.project.id))
        for sub in ("pages", "cleaned"):
            (self._dir / sub).mkdir(parents=True, exist_ok=True)
        art = self._art()
        art.save(self._dir / "pages" / "page-1.jpg", format="JPEG")
        art.save(self._dir / "cleaned" / "page-1.jpg", format="JPEG")
        self._block("p1_t", self.T, "こんにちは", "سلام", order=0)
        self._block("p1_u", self.U, "ありがとう", "", order=1)
        self._block("p1_s", self.S, "ドン", "", block_type="sfx", order=2)

    def _art(self):
        from PIL import ImageDraw

        img = Image.new("RGB", (160, 120), (255, 255, 255))
        draw = ImageDraw.Draw(img)
        for x1, y1, x2, y2 in (self.T, self.U, self.S):
            draw.rectangle([x1, y1, x2, y2], fill=(0, 0, 0))
        return img

    def _block(self, key, coords, original, translation,
               block_type="dialog", order=0):
        x1, y1, x2, y2 = coords
        return TextBlock.objects.create(
            project=self.project, page=self.page, key=key,
            original_text=original, translation=translation,
            block_type=block_type, x1=x1, y1=y1, x2=x2, y2=y2, order=order)

    def _run_render(self):
        calls: list[tuple] = []

        def fake_erase(draw, x1, y1, x2, y2, **kwargs):
            calls.append((x1, y1, x2, y2))
            draw.rectangle([x1, y1, x2, y2], fill=(255, 255, 255))
            return "#FFFFFF"

        job = Job.objects.create(project=self.project, kind=Job.Kind.RENDER,
                                 params={})
        with patch("comic_translator.renderer.erase_region",
                   side_effect=fake_erase):
            services.run_render_text(JobContext(job))
        return calls

    def _rendered_pixel(self, xy):
        path = self._dir / "rendered" / "page-1.jpg"
        with Image.open(path) as im:
            return im.convert("RGB").getpixel(xy)

    def _stamp_translated(self, translation="سلام"):
        eb = self.project.blocks.get(key="p1_t").to_engine_block()
        cfg = services._get_config(self.project)
        fp = services._clean_stamp_fingerprint(eb, translation, cfg)
        services._write_clean_stamp(self.project, 1, {"p1_t": fp})

    def test_render_skips_blocks_clean_already_erased(self):
        # The stamp proves this exact block is gone from the cleaned image;
        # re-inpainting it was the 1.0.4 render slowdown (LaMa per region).
        self._stamp_translated()

        calls = self._run_render()

        self.assertNotIn(self.T, calls)  # already erased by Clean
        self.assertIn(self.U, calls)     # kept original: still erased

    def test_render_re_erases_when_translation_changed_after_clean(self):
        # Translated after Clean: the cleaned image still has the original
        # glyphs, so the stale stamp must not skip the erase.
        self._stamp_translated(translation="ترجمهٔ قدیمی")

        calls = self._run_render()

        self.assertIn(self.T, calls)

    def test_render_without_stamp_keeps_the_safe_full_erase(self):
        # Old cleaned images (pre-stamp) behave exactly as before.
        calls = self._run_render()

        self.assertIn(self.T, calls)
        self.assertIn(self.U, calls)

    def test_render_ignores_a_corrupt_stamp(self):
        services._clean_stamp_path(self.project, 1).write_text(
            "{not json", encoding="utf-8")

        calls = self._run_render()

        self.assertIn(self.T, calls)
        self.assertIn(self.U, calls)

    def test_render_re_erases_when_box_moved_after_clean(self):
        self._stamp_translated()
        blk = self.project.blocks.get(key="p1_t")
        blk.x1 += 5
        blk.save(update_fields=["x1"])

        calls = self._run_render()

        self.assertTrue(any(c[0] == self.T[0] + 5 for c in calls), calls)

    def test_render_after_a_real_clean_skips_the_erase(self):
        # End-to-end: Clean writes the stamp for the translated block; the
        # Render right after it must not inpaint that block again.
        job = Job.objects.create(project=self.project, kind=Job.Kind.CLEAN,
                                 params={})
        with patch("comic_translator.inpaint.inpaint_batch",
                   side_effect=lambda image, regions, **kw: image):
            services.run_clean(JobContext(job))

        calls = self._run_render()

        self.assertNotIn(self.T, calls)
        self.assertIn(self.U, calls)

    def test_render_erases_kept_originals_before_drawing(self):
        calls = self._run_render()

        self.assertIn(self.T, calls)     # translated: erased under Persian
        self.assertIn(self.U, calls)     # kept original: erased, left empty
        self.assertNotIn(self.S, calls)  # sfx: never erased
        # Center of U: was black glyphs, nothing drawn (no translation).
        self.assertGreater(sum(self._rendered_pixel((110, 85))), 600)
        # Center of SFX: untouched original art.
        self.assertLess(sum(self._rendered_pixel((110, 25))), 150)

    def test_render_without_cleaned_file_also_erases_untranslated(self):
        (self._dir / "cleaned" / "page-1.jpg").unlink()

        calls = self._run_render()

        self.assertIn(self.T, calls)
        self.assertIn(self.U, calls)
        self.assertNotIn(self.S, calls)
        self.assertGreater(sum(self._rendered_pixel((110, 85))), 600)

    def test_render_bumps_the_project_timestamp_for_cache_busting(self):
        before = self.project.updated_at

        self._run_render()

        self.project.refresh_from_db()
        self.assertGreater(self.project.updated_at, before)


class ExportErasesUntranslatedTests(TestCase):
    """Export is final output: untranslated originals are emptied too.

    Pins the final-output mode of ``_inpaint_pages`` — a Clean-only fix
    must not regress export into shipping original text.
    """

    T = (10, 10, 50, 40)
    U = (90, 70, 130, 100)

    def setUp(self):
        self._media = tempfile.TemporaryDirectory()
        self._override = override_settings(MEDIA_ROOT=self._media.name)
        self._override.enable()
        self.addCleanup(self._override.disable)
        self.addCleanup(self._media.cleanup)

        self.project = Project.objects.create(
            name="P", inpaint_config={"method": "color"})
        self.page = Page.objects.create(project=self.project, page_number=1,
                                        width=160, height=120)
        directory = (Path(self._media.name) / "projects"
                     / str(self.project.id) / "pages")
        directory.mkdir(parents=True, exist_ok=True)
        from PIL import ImageDraw

        art = Image.new("RGB", (160, 120), (255, 255, 255))
        draw = ImageDraw.Draw(art)
        for x1, y1, x2, y2 in (self.T, self.U):
            draw.rectangle([x1, y1, x2, y2], fill=(0, 0, 0))
        art.save(directory / "page-1.jpg", format="JPEG")

        TextBlock.objects.create(
            project=self.project, page=self.page, key="p1_t",
            original_text="こんにちは", translation="سلام",
            block_type="dialog", x1=self.T[0], y1=self.T[1],
            x2=self.T[2], y2=self.T[3], order=0)
        TextBlock.objects.create(
            project=self.project, page=self.page, key="p1_u",
            original_text="ありがとう", translation="",
            block_type="dialog", x1=self.U[0], y1=self.U[1],
            x2=self.U[2], y2=self.U[3], order=1)

    def test_untranslated_block_inpainted_on_export(self):
        captured: list[dict] = []

        def fake_inpaint(image, regions, **kwargs):
            captured.extend(regions)
            return image

        job = Job.objects.create(project=self.project, kind=Job.Kind.APPLY,
                                 params={})
        with patch("comic_translator.inpaint.inpaint_batch",
                   side_effect=fake_inpaint):
            result = services.run_apply(JobContext(job))

        regions = {(r["x1"], r["y1"], r["x2"], r["y2"]) for r in captured}
        self.assertIn(self.T, regions)
        self.assertIn(self.U, regions)
        self.assertTrue(any(f["name"].endswith(".pdf")
                            for f in result["files"]))
