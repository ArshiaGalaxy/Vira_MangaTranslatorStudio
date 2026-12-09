# Cleanup Bug Fix — "Keep untranslated" Must Really Keep Them

**Date:** 2026-12-09
**Status:** Plan complete (systematic-debugging Phase 4). Implementation pending
Build mode — this session is in Plan mode.

## Root cause (proven in Phases 1–3)

Commit `7ce1ece` made `_page_regions` (`backend/studio/services.py:1324-1331`)
erase every non-SFX block with original text, translated or not:

```python
not b.is_sfx and (b.text.strip() or translations.get(k, "").strip() or include_empty)
```

So the modal's "خیر، فقط ترجمه‌شده‌ها" (No) button — which only omits
`include_empty` — never kept text-carrying untranslated blocks; it only kept
completely-empty ones. The modal copy promises the opposite. The same
condition is duplicated in the color-fill fallback (`services.py:1413-1416`).

## Owner decisions (via question tool, 2026-12-09)

- **Q1 → Option B:** "No, only translated" must truly keep ALL untranslated
  blocks (text-carrying AND completely empty). "Yes, all" truly erases
  everything. Modal copy fixed; project-wide counter N must exclude SFX
  blocks. This satisfies both owner requests: yesterday's "میخوام کلین کنه"
  (Yes now really erases all) and today's "نگهشان دار" (No really keeps).
- **Q2 → "خالی شوند":** Blocks still untranslated at final-output time
  (Render / Export) get their original text erased in the final output —
  never Japanese/English in exported files. Original text stays visible in
  the studio only until Render.

## New erase predicate (single source of truth)

In `_inpaint_pages`, a non-SFX block is erased when:

```
translated (translations.get(k, "").strip())  →  always
untranslated (text-carrying or empty):
    final_output mode  →  always (Render/Export: output never shows originals)
    Clean mode         →  only when include_empty=True (user chose "Yes, all")
```

SFX blocks are never erased (unchanged). Concretely:

```python
def _should_erase(k, b) -> bool:
    return (not b.is_sfx
            and (bool(translations.get(k, "").strip())
                 or final_output or include_empty))
```

### Call-site matrix for `_inpaint_pages`

| Caller | Site | Mode |
|---|---|---|
| `run_clean` | `services.py:1603-1604` | Clean mode, `include_empty` from params |
| `run_apply` pending pages | `services.py:1074-1077` | **final_output=True** |
| `run_apply` PSD missing-clean rebuild | `services.py:1159-1160` | **final_output=True** (PSD background must be text-free) |

`include_empty` param name stays (API/frontend compat); its meaning widens
to "erase untranslated blocks too" and is documented in docstrings.

## Tasks

### Task 1 — Failing backend tests first (TDD red)

Edit `backend/studio/test_clean_empty.py`:

1. Update module docstring (lines 1-9) to the new semantics.
2. Invert `test_text_but_untranslated_block_is_always_erased` (:72-78) →
   `test_text_but_untranslated_block_kept_when_declined`: run with
   `include_empty=False`, assert `self.captured == []`.
3. Add `test_text_but_untranslated_block_erased_when_confirmed`:
   `include_empty=True` → block coords in captured regions.
4. Add `test_translated_block_erased_even_when_declined`:
   block with translation + `include_empty=False` → coords captured.
   (Pins the new core predicate.)
5. Keep unchanged: complete-empty default/confirm tests (:80-93), SFX test
   (:95-102), no-op marks-cleaned test (:117-121), BrushMarkPaddingTests,
   CleanViewIncludeEmptyTests. Update the comment in
   `test_declined_clean_still_marks_page_cleaned` (:104-115) — its block is
   now kept, which is exactly why the artifact must still be written.
6. New test class `RenderErasesKeptOriginalsTests` (page 160×120, extend the
   local `_block` helper with optional coords/key — test-only):
   - Write `cleaned/page-1.jpg`: white page with a black rect over an
     untranslated text block U and over a translated block T.
   - Patch `comic_translator.renderer.erase_region` (capture coords) and run
     `run_render_text`; assert erase called for both T and U coords, and
     NOT for an added SFX block.
   - Pixel check with the real `erase_region` (color method): after render,
     open `rendered/page-1.jpg`; center of U must be near-white (erased,
     nothing drawn), not black.
   - Fallback branch: no cleaned file on disk, black rects on the source
     page → same erase-capture assertion.
7. New test class `ExportErasesUntranslatedTests`:
   - Source page + untranslated text block U + translated block T, no
     rendered cache. Patch `comic_translator.inpaint.inpaint_batch`
     (capture regions, return image), run `run_apply` with default params
     (`formats=["pdf"]`).
   - Assert captured regions include BOTH U and T coords (final mode).
   - Assert result returns files and the PDF exists under `outputs/`.
   - Feasibility confirmed: `_burn_watermark` passes images through
     untouched when the page has no watermark (`services.py:487-488`);
     `save_pdf` is called with the rendered list (`services.py:1187-1189`).

Run (expect red on the inverted/new tests only):

```
cd backend && .venv\Scripts\python.exe manage.py test studio.test_clean_empty -v 2
```

### Task 2 — Backend predicate (`services.py`)

1. `_inpaint_pages` signature (:1285-1289): add `final_output: bool = False`
   param; update docstring.
2. `_page_regions` (:1324-1331): replace condition with the new predicate
   (translated OR final_output OR include_empty), non-SFX only. Update the
   comment above it.
3. Color-fill fallback loop (:1413-1416): same predicate.
4. `run_apply` pending call (:1074-1077): pass `final_output=True`.
5. `run_apply` PSD rebuild call (:1159-1160): pass `final_output=True`.
6. `run_clean` call (:1603-1604): unchanged (Clean mode).
   Note: `run_apply` reuses already-rendered previews as-is
   (`services.py:1038-1051`) — correct, those are already final output.

### Task 3 — Render safety (`run_render_text`, `services.py:1620-1696`)

Render currently draws Persian over whatever is in the cleaned image with
`use_batch_inpaint=True` (renderer skips erasing). Add an erase pass before
`render_page_list` (:1678-1684) for BOTH branches:

- Cleaned-file branch (:1652-1657): after loading the cleaned image, erase
  every non-SFX block region (translated and untranslated) via the existing
  `erase_region(draw, b.x1, b.y1, b.x2, b.y2, image=img,
  text_boxes=b.text_boxes, inpaint_config=config.inpaint)` pattern already
  used in the fallback (:1669-1674) — now with the final-mode condition
  `not b.is_sfx` (empty boxes included; visually a no-op, tiny cost).
- Fallback branch (:1658-1675): widen its condition from
  `text.strip() or translated` to the same final-mode `not b.is_sfx`, and
  update the stale comment at :1667-1668.

Side benefit (verify in browser, not a test): with original text still
present at render time, `_sample_original_text_color` can again derive the
translation color from the original glyphs. Double-erasing an already-clean
translated region is harmless (samples bare background; `cv_auto` solid
path is fast).

Out of scope (pre-existing, unchanged): mask marks in the no-cleaned-file
fallback are not erased today either.

### Task 4 — Frontend copy + counter

1. `frontend/lib/i18n.tsx:399-414` — rewrite `ws.cleanConfirmBody` (fa+en)
   to state the true behavior, e.g.:
   - fa: "{count} بلوک هنوز ترجمه نشده‌اند. پاکسازی فقط بلوک‌های ترجمه‌شده را پاک می‌کند؛ بلوک‌های بدون ترجمه فعلاً می‌مانند (و هنگام رندر نهایی خالی می‌شوند) مگر اینکه «همه» را انتخاب کنید."
   - en: "{count} block(s) still have no translation. Clean erases only translated blocks; untranslated blocks stay for now (and are emptied at final render) unless you choose “all”."
   Title/Yes/No strings stay — they become true now.
2. `frontend/app/projects/[id]/page.tsx:1425` — project-wide N: replace
   `project.total_blocks - project.translated_count` (wrongly includes SFX)
   with the per-page style count over in-memory blocks:
   `blocks.filter(b => b.block_type !== "sfx" && !b.translation.trim()).length`.
3. Refresh stale comments describing old semantics: `page.tsx:1290-1293`
   (`cleanHasWork`), `:1420-1422`, per-page comment ~`:1629-1631`, modal
   comment `:1977-1979`; and the backend comment at `services.py:1667-1668`
   (Task 3) + `run_clean` docstring (~:1571: "include_empty? (erase
   untranslated blocks too)").

### Task 5 — Verification

1. `cd backend && .venv\Scripts\python.exe manage.py test studio.test_clean_empty -v 2` → green.
2. Full backend suite: `cd backend && .venv\Scripts\python.exe manage.py test studio -v 1` → green (108 existing + net new tests from Task 1).
3. `cd frontend && npm run typecheck && npm run lint` → green.
4. Live browser check (both dev servers were cancelled by a restart —
   relaunch background: backend `.venv\Scripts\python.exe manage.py
   runserver 127.0.0.1:8000` from `backend/`, frontend `npm run dev` from
   `frontend/`; reopen the project tab, project
   `f9ec45cd-486c-46aa-b1cb-904f1228d471`):
   - Project with an untranslated text block → Clean → "خیر" → cleaned
     preview still shows original text; counter N excludes SFX; modal copy
     (fa and en, dir=rtl/ltr) reads correctly.
   - Translate that block → Render → Persian drawn over empty area, never
     over original glyphs (bleed check).
   - Clean → "بله، همه" → everything erased incl. empty boxes.
   - Export (PDF) without rendering first → U region empty in output.
   - Clean up any synthetic blocks/pages created for the check via API.
5. Commit on `master` (no push unless asked):
   `fix(clean): 'only translated' truly keeps untranslated blocks; render/export erase leftovers`

## Risks / notes

- Double-erase cost at Render for already-cleaned translated regions —
  accepted (correctness > one cheap pass; `cv_auto` solid-fill fast path).
- Empty boxes in final mode are included in erase passes — visually no-op.
- `include_empty` name retained for compat; semantics widened + documented.
- Migration plan (`docs/superpowers/plans/2026-12-09-ocr-onnx-migration.md`)
  execution-method choice (Native vs subagent-driven) still pending, after
  this fix.
