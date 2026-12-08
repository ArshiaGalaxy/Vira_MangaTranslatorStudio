# Studio Usability Round — design

- **Date:** 2026-12-08
- **Status:** final — all open questions answered by the owner in the 2026-12-08 follow-up (see "Resolved decisions" at the end); builder-check reviewed (8 questions, 6 answered in-doc, 2 by the owner).
- **Spec source:** conversation decisions with the owner (quoted/paraphrased per feature).
- **Release:** ships **bundled with 1.0.4** (owner answer 1) — the implementation plan appends to `docs/superpowers/plans/2026-12-06-ocr-health-and-supervision.md` as additional parts; Persian release notes for feature 4 and 9 join the 1.0.4 notes.

## Intent

Nine usability fixes/features for the studio workspace, requested by the owner in
one batch. The common thread: the editing surface must give space and certainty —
the page list must not squeeze the canvas, export must say exactly what it
exports, Clean must not silently leave original text behind, and the canvas
interactions (zoom, block creation, watermark picker, mask visibility) must
behave the way they look.

## Goals

1. The workspace has **one** vertical scrollbar in the canvas area on desktop, at any zoom; the page list is a modal opened from a toolbar button.
2. Export asks **scope** (all pages / current page) in the dropdown and **variant + format** in a modal at export time.
3. Clean erases every non-SFX block that carries text (original **or** translated); blocks with no text at all are erased only after the user confirms in a dialog at Clean time.
4. Zoom never silently dies and never jumps the view; visible zoom controls exist.
5. A new text block is created with one double-click and can then be moved/resized normally.
6. The watermark picker cell you click is the corner you get, in both locales.
7. The automatic per-block inpaint masks are visible (and thus adjustable) on the original page before Clean runs.
8. The transfer modal contains a copyable, ready-made translation prompt for external LLMs.
9. The Finish button is removed — the pipeline is driven step by step (Clean → Render → Export).

## Non-goals / anti-goals

- No redesign of the right block panel; its own scroll (`page.tsx:1749`) stays.
- No changes to the OCR/AI/launcher scope of the 1.0.4 round itself (this round only appends its own parts to the shared 1.0.4 plan).
- No new npm dependencies; no introduction of a frontend test runner (verification = `npm run typecheck` + `npm run lint` + manual).
- No simulated/dry-run inpaint ("clean preview render") in this round — feature 8 is visibility only.
- No automatic LLM calls from the app; the prompt is copy-paste only.
- The owner's uncommitted WIP (`desktop/scripts/ai_fetch.py`, `test_ai_fetch.py`, `desktop/src-tauri/src/ai.rs`, `runtime.rs`, `ui/index.html`, `ui/style.css`, `backend/requirements-ai-bundle.txt`, `desktop/scripts/make-ai-bundle.ps1`, `reset-ai-marker.bat`) is untouched by this round — no task below edits those files.

## Constraints

- All new user-facing strings go through `frontend/lib/i18n.tsx` (fa + en), except the LLM prompt body (English by design, see feature 2).
- Everything positional must be correct in **both** `dir="rtl"` (fa, default) and `dir="ltr"` (en) — feature 7 exists because of a violation of this rule.
- Backend verification: `cd backend && .venv\Scripts\python.exe manage.py test studio -v 1`.
- `REST_FRAMEWORK` default auth is `AllowAny` (`backend/backend/settings.py:196-198`), so view-level tests stay database-free (`SimpleTestCase` + `APIRequestFactory`).

---

## Feature 1 — Page-list modal, single canvas scrollbar

**Owner decisions:** rail removed (it "تنگ کرده" the editing area); thumbnails at fixed size in a modal opened from a toolbar button; page counter moves to the toolbar; the `+` (add pages) button lives inside the modal; clicking a thumbnail closes the modal and switches page; only one vertical scrollbar remains (owner confirmed the annoying pair was "ریل صفحات + بوم وسط").

**Decisions:**

- **Remove the rail.** Delete the rail `<aside>` (`frontend/app/projects/[id]/page.tsx:1411` up to immediately before the `<section>` at `1514`), including the jump controls (`1413-1426`), the `railRef` scroll effect (`page.tsx:99, 370-372, 1428`) and the `max-lg:order-first` filmstrip. Grid at `1409` loses column one:
  `lg:grid-cols-[minmax(0,1fr)_minmax(320px,360px)] xl:grid-cols-[minmax(0,1fr)_380px]`.
- **Toolbar additions** (toolbar row `page.tsx:1269-1385`, already `flex-wrap` so it survives mobile):
  - page counter, same expression as `page.tsx:1415` (`{t("ws.page")} {i}/{n}`);
  - a «فهرست صفحات» / "Pages" button (grid-style icon) opening the modal.
- **The modal** uses the existing `Modal` (`frontend/components/ui.tsx`, cf. usages at `page.tsx:1846, 1886`):
  - title «فهرست صفحات»; the `+` add-pages button (`page.tsx:1417-1425`, `setAppendOpen(true)`) moves into the modal header;
  - body scrolls **inside** the modal (reuse the `max-h-[65vh] overflow-y-auto` idiom of `page.tsx:1887`);
  - builder note: opening `AppendPagesModal` on top of this modal must render above it — verify z-index/stacking of `Modal`.
- **Thumbnails:** fixed cell **112 × 160 px** (owner approved "سایز ثابت"; size is a builder knob within ±20%), image `object-contain` on a dark background (no cropping of manga pages), grid `repeat(auto-fill, 112px)` + gap. Each cell keeps everything the rail thumbnail had (`page.tsx:1431-1500`): page-number badge, `translated/blocks` badge, pipeline state dots, selected ring, `bust(p.image_url)`, lazy loading.
- **Click = close + navigate** (owner decision): `onClick` → `setSelectedPage(p.page_number)` + `onClose()`.
- **On open**, scroll the selected thumbnail into view (this replaces the deleted `railRef` effect; keep `block: "nearest"` behavior).
- **Single desktop scrollbar:** two nested scrollers exist today — outer `page.tsx:1701` (`overflow-auto`) and inner `CanvasEditor.tsx:593` (`max-h-[75vh] overflow-auto`). Decision: **the inner image scroller is the only scroller at lg+**:
  - `page.tsx:1701` → `overflow-hidden` (keep the flex-column layout);
  - `CanvasEditor.tsx:593` → `lg:max-h-none lg:flex-1 lg:min-h-0` so it fills the column exactly;
  - `CanvasEditor` root must fill its parent (`h-full` chain) — builder verifies the flex/min-h-0 chain end to end;
  - below lg keep today's `max-h-[75vh]` (mobile keeps natural page scroll).
- **Verification:** typecheck + lint; manual — at Fit and at 8× zoom the canvas column shows exactly one scrollbar; page switching, brush strokes and block drags still land on the right pixels; mobile stacks canvas/panel with the modal reachable from the toolbar.

## Feature 2 — Copyable translation prompt in the transfer modal

**Owner request:** "یه پرامپت خوب برای ترجمه متن … به صورت قابل کپی تو همون قسمت خروجی json".

**Decisions:**

- **Location:** the transfer modal (`page.tsx:1886`, «متن OCR / ترجمه‌ها»), as a block directly under the export button (`1915-1918`).
- **UI:** label + read-only `<pre>`/`<textarea>` showing the prompt + a «کپی» / "Copy" button using `navigator.clipboard.writeText` with a `document.execCommand("copy")` fallback and a success toast («کپی شد» / "Copied").
- **Prompt body** (initial version; English on purpose — better LLM compliance; stored as a constant in a new `frontend/lib/translation-prompt.ts`, not in the i18n dict, since it is data the user pastes into an LLM, not UI copy):

  ```text
  You are translating manga text into natural Persian.

  Rules:
  - Output ONLY the JSON — no commentary, no code fences.
  - Keep the structure exactly: same "project_id", same "[[block-id]]" keys, same "original" values.
  - Fill every "translated" with the Persian translation of the matching "original".
  - Preserve line breaks as \n inside the JSON strings.
  - Make sound effects and onomatopoeia feel natural for Persian manga readers; transliterate character names.
  - Never leave "translated" empty unless "original" is empty.
  - Never change "original".

  JSON:
  ```
- The user flow stays manual: export JSON → copy prompt → paste both into any chatbot → paste the answer back into the modal's textarea → preview → apply.
- **Non-goal:** no in-app LLM request, no provider settings, no change to `serializeOcrText` (`frontend/lib/text-transfer.ts:8-16`).

## Feature 3 — Export: scope in the dropdown, variant + format in a modal

**Owner-approved structure (paraphrased from the conversation):** the dropdown gains current-page scope; at export time a modal asks rendered / cleaned / original; formats move from the dropdown into the modal.

**Decisions:**

- **Dropdown = scope only** (`SplitButton` at `page.tsx:1242-1265`):
  options `[{value:"all", label:"همه صفحات"/"All pages"}, {value:"current", label:"صفحه فعلی"/"Current page"}]`, default `all`, `menuLabel` = «محدوده»/"Scope". The main button opens the export modal. If no page is selected, `current` resolves to the first page.
- **Export modal** (replaces the clean-ZIP image-format modal `page.tsx:1846-1883` and its `cleanZipOpen` state — reuse/rename that component):
  1. **Variant** (segmented control): `rendered` «رندرشده» / `cleaned` «تمیزشده» / `original` «اصلی».
  2. **Format:** rendered → PDF | ZIP | PSD; cleaned → ZIP; original → ZIP.
  3. **Image format** (jpg | webp — the existing serializer choices) only for ZIP variants.
  4. Scope line showing the dropdown's current selection (for `current`: «صفحه ۳»).
  5. «خروجی» button with per-variant readiness gates mirroring today's `exportTitle` logic (`page.tsx:1204-1212`): rendered → `renderDone`, cleaned → `cleanDone`, original → `pages.length > 0`.
     **Gates are scope-aware** (my call — builder-check Q5): when scope is `current`, the rendered/cleaned checks use the **selected page's** `rendered_image_url` / `cleaned_image_url` instead of `pages.some(...)` — otherwise a current-page cleaned-ZIP passes the gate and then dies in `_run_clean_zip` with "No cleaned pages yet".
- **Backend:**
  - `ApplyParamsSerializer` (`backend/studio/serializers.py:420-429`): add
    `page_number = serializers.IntegerField(required=False, allow_null=True, default=None)` and extend `formats` choices with `"original_zip"`.
  - `views.apply` (`backend/studio/views.py:284-294`): pass `page_number` through into job params.
  - `run_apply` (`backend/studio/services.py:985+`): filter `pages` by `page_number` when present **before** the `clean_zip` dispatch (so scoped cleaned-ZIP works too), and dispatch `"original_zip"` to a new `_run_original_zip(ctx, project, pages, image_format)` that packages each page's source image via `_load_page_image` (`services.py:443` — works for both PDF projects and `uses_page_sources`) into `<safe_name>_original.zip`, returns the same `files` result shape as `_run_clean_zip` (`1221-1225`), sets status DONE.
    **Missing-image fallback** (my call — builder-check Q7): mirror `run_clean` (`services.py:1516-1523`) — `_load_page_image` returns `None` → re-render the page from `project.pdf_file` at `config.ocr.dpi` when a PDF exists, else raise a clear `RuntimeError` in the same style as `run_clean`. Both branches get tests.
  - **No watermark on the original export** (my call — the original is the untouched source; cleaned keeps its `watermark_on_cleaned` rule, rendered keeps always-on).
  - Rendered/PDF/PSD paths need no per-page changes beyond the `pages` filter — the writers already take lists; builder verifies the rendered-cache reuse loop (`services.py:1026-1036`) with a 1-page list.
- **Frontend call sites:** the modal posts `/apply/` with `{formats:[…], image_format, page_number: scope==="current" ? currentPage : undefined}`.
- **Finish chain (superseded by feature 9):** the Finish button and its `chaining` machinery are removed entirely, so there is no chain export to feed — `lastExportFormat` from the earlier draft is unnecessary. The `exportFormat` state is superseded by the modal's own format selection — remove it if no other consumer remains (builder verifies; it was read by the SplitButton and the chain).
- **Verification:** `manage.py test studio` green (add tests: scoped `apply` starts a job with `page_number`, `original_zip` packages only the requested page, serializer rejects bad `page_number`); manual — all 3 variants × scope all/current, fa+en.

## Feature 4 — Clean erases untranslated blocks; ask about empty ones

**Owner requests (two messages):** "اگر متن ترجمه شده خالی باشه اون قسمت رو کلین نمیکنه ولی میخوام کلین کنه" then "بلوک های کاملا خالی پاک بشن اما … اگر بلوک خالی بود موقعی که روی دکمه کلین میزنه بپرسه از کاربر که بلوک های خالی هم پاک بشن یا نه".

**Decisions:**

- **Two classes of blocks** (owner answer 3):
  1. **Carries text, no translation** (original OCR text present, `translation` empty) → **always erased**, no question. This was the original complaint.
  2. **Completely empty** (no original text **and** no translation — e.g. a fresh double-click box) → **erased only if the user confirms** in a dialog shown when they press Clean; otherwise skipped.
- **Backend gate** in the three places (`backend/studio/services.py:1271` `_page_regions`, `:1347` color-fill fallback, `:1590` `run_render_text` fallback erase):

  ```python
  not b.is_sfx and (b.text.strip() or translations.get(k, "").strip() or include_empty)
  ```

  `include_empty` is a new parameter (default `False`) threaded from a new clean-job param.
- **Keep the `is_sfx` skip everywhere** (my call): sound-effect blocks are never erased and never drawn over — consistent with the renderer (`backend/studio_engine/comic_translator/renderer.py:1186, 1201, 1216`).
- **New API param:** `views.clean` (`backend/studio/views.py:247-252`) accepts `include_empty` (bool, default false, via the existing `_opt_*` helper style) → job params → `run_clean` → `_inpaint_pages` → `_page_regions(p, include_empty)`. The `run_render_text` fallback keeps `include_empty=False` (empty boxes are erased only through an explicitly confirmed Clean).
- **The confirm dialog** (frontend):
  - Trigger: pressing **Clean** (toolbar `page.tsx:1306-1315`) or **per-page re-clean** (`page.tsx:1626-1639`) while untranslated blocks exist. Project-wide trigger: `project.translated_count < project.total_blocks` (both already on `project`); per-page trigger: exact count of current-page blocks with empty translation (blocks are in memory). If everything is translated → no dialog, normal clean.
  - Copy (i18n, fa+en): a `Modal` asking «N بلوک ترجمه ندارند. آن‌ها هم پاک شوند؟» with two explicit actions — **«بله، همه»** (`include_empty: true`) / **«خیر، فقط ترجمه‌شده‌ها»** (`include_empty: false`) — plus cancel via the modal's X. Per-page shows the exact `N`; project-wide uses `total_blocks - translated_count`.
  - The answer is **not persisted** — the owner asked for the question at every Clean press (their words). A "don't ask again this session" nicety is optional for the builder, not required.
- **No-op Clean must still mark pages cleaned** (my call — closes a deadlock the builder-check exposed): if the user declines and a run ends with `todo` empty (`services.py:1275-1277`), the run must still write the cleaned artifact as **cleaned = original** for the in-scope pages, otherwise `cleanDone` never becomes true and Render stays locked for untranslated-only projects. Log «nothing to erase — marking cleaned as original». Test required.
- **Frontend gate follows:** `cleanHasWork` (`frontend/app/projects/[id]/page.tsx:1189-1191`) becomes
  `blocks.some((b) => b.block_type !== "sfx") || maskMarks.length > 0`
  — any non-SFX block counts as potential clean work (with confirmation even empty boxes are erasable). Consequence (behavior change, note in release notes): a project whose blocks are all untranslated now requires a Clean pass before Render, instead of unlocking Render immediately.
- **Accepted consequences (put in release notes):** untranslated bubbles come out **empty** in rendered output; pages already cleaned/rendered keep their cached images until the owner re-runs Clean (and Render) — mention «پاکسازی دوباره» in the notes.
- **Tests:** backend — text-but-untranslated non-SFX block is in `_page_regions` with `include_empty=False`; empty block excluded with `False`, included with `True`; SFX never included; declined clean (`todo` empty) still assigns cleaned = original; `views.clean` passes `include_empty` through.

## Feature 5 — Zoom

**Owner report:** "زوم تو صفحات درست کار نمیکنه … یهو کلا معلوم نیست چی میشه" (zoom sometimes just dies).

**Decisions (two real bugs found in recon):**

- **Bug A — listener dies after remount.** `CanvasEditor.tsx:236-260` attaches the native non-passive `wheel` listener to `canvasScrollRef.current` inside an effect keyed only on `[imageWidth]`; when the subtree unmounts/remounts (early return at `557-563` on missing `imageUrl`) and the new page has the same `imageWidth`, the effect never re-runs → the new element gets no listener → Ctrl/⌘+wheel is silently dead.
  **Fix:** hold the scroll element in state (`ref={setScrollEl}`) and key the effect on `[scrollEl, imageWidth]`.
- **Bug B — view jumps on first zoom.** The anchor math (`CanvasEditor.tsx:249-255`, restored at `262-269`) scales `scrollLeft`-derived offsets by the zoom ratio but ignores the `mx-auto` centering at `614` — wrong while content is narrower than the viewport (exactly the Fit → zoomed transition).
  **Fix:** measure the image's `getBoundingClientRect()` before the zoom, then after layout shift `scrollLeft`/`scrollTop` by `(oldRect.left - newRect.left)` / `(oldRect.top - newRect.top)` — a delta correct regardless of centering.
- **Zoom UI (my call — proposed in chat, not objected):** in the toolbar (`CanvasEditor.tsx:570-589`) add `−` / `+` buttons (same 1.15 factor and 0.1–8 clamp as `245-247`) and a percentage readout; keep the existing Fit ↔ 100% toggle. **Fit-mode behavior** (my call — builder-check Q8): the buttons are always active — they operate on the *effective* scale `zoom ?? fitScale` (with `fitScale = displayedWidth / imageWidth` measured live), so `+` from Fit enters a zoomed level exactly like Ctrl+wheel up does, and `−` from Fit zooms below fit the same way the wheel does; the readout always shows `Math.round(effectiveScale * 100)%` (in Fit mode that is the current fit percentage).
- **Verification:** typecheck + lint; manual — wheel and button zoom at Fit↔8×, cursor stays anchored over the same image point, page switching keeps zoom alive, brush/drag coordinates correct at every zoom.

## Feature 6 — Double-click creates a block instantly

**Owner decision:** "با دوبار زدن کلیک به وجود بیاد و بعدش بشه جاش رو تغییر داد" — and explicitly **no** auto-opening text editor after creation.

**Decisions:**

- `CanvasEditor.tsx:654-664` `onDoubleClick` → immediately call `onAddBlock(x, y, x+120, y+50)` (the existing `DRAFT_START_W/H`), clamped so the box fits inside the image. One double-click = one created, selected block.
- **Delete the draft machinery:** `draftRect` state, the mouse-follow sizing branch (`465-470`), the commit branch (`514-519`), the dashed draft overlay (`886-896`), and the right-click/Shift-to-confirm path (the `e.button !== 0` early return at `623` loses its draft role). No Escape-cancel state remains because no draft remains.
- **Unchanged:** marquee selection (drag on empty area, `619-630` + `475-487`), block move/resize (`411-456`, `774-802`), double-click-a-block = edit text (`803-807`), selection of the new block (`page.tsx:708-709`), history/undo (`page.tsx:712-726`).
- **Copy check:** the hints already say "double-click empty area = new box" (`frontend/lib/i18n.tsx:481-482`, `guide.editAdd` at `569-571`) — verify they remain accurate; no right-click copy exists to fix.

## Feature 7 — Watermark picker RTL fix

**Owner report:** picking bottom-right places bottom-left.

**Decisions:**

- **Root cause (verified):** the 3×3 picker (`frontend/components/workspace/WatermarkModal.tsx:199-227`) auto-flows right-to-left under `dir="rtl"` (`frontend/app/layout.tsx:43`), and `dotAlign` (`WatermarkModal.tsx:32-40`) uses logical `justifySelf: start/end` — so the cell that *looks* bottom-right stores `bottom-left`. The backend burn math (`backend/studio/services.py:508-524`) and the canvas preview (`CanvasEditor.tsx:90-120`, physical CSS) are correct and **stay untouched**.
- **Fix:** place the nine cells **explicitly** — every value knows its row/column (`WATERMARK_POSITIONS`, `frontend/lib/types.ts:60-67`); set `gridRow`/`gridColumn` inline per button and align the dot with physical CSS (no logical `start/end`). Visual cell == stored value in both fa and en.
- **Verification:** backend `backend/studio/test_watermark.py` already pins the burn math — must stay green untouched; manual — click every cell in fa and en, preview and exported file must match the clicked corner.

## Feature 8 — Show the automatic per-block masks on the original page

**Owner request:** "الان برای هر متن یه ماسک می‌سازه … من می‌خوام اون رو هم ببینم؛ الان فقط ماسک‌هایی رو می‌بینم که خودم با براش اضافه می‌کنم" — plus "تغییر داد با همون ابزار موجود".

**Facts this feature is built on:**

- The API already returns `text_boxes` per block (`backend/studio/serializers.py:37`); the frontend `TextBlock` type does not declare it (`frontend/lib/types.ts:93-115`).
- `text_boxes` already **follow** move/resize: `backend/studio/views.py:554-585` shifts every polygon by the bbox delta on PATCH. So "change it with the existing tools" = move/resize the block (its mask follows), add extra erase area with the brush, delete manual marks with the eraser — **no backend change needed in v1**.
- Manual marks render today only in the original view (`page.tsx:1727`) through the SVG overlay (`CanvasEditor.tsx:707-741`, `viewBox="0 0 imageWidth imageHeight"` — zoom-safe).

**Decisions:**

- Add `text_boxes: number[][][]` to `TextBlock` (`frontend/lib/types.ts:93-115`).
- New overlay layer in the same SVG, original view only, gated like manual marks:
  for every block draw its `text_boxes` polygons (semi-transparent fill — my call: amber/amber-ish so it reads as "will be erased" and never collides with the brush blue or eraser red) plus a dashed outline of the block bbox; blocks with no polygons show bbox only.
- Toggle button in the tool row next to brush/eraser (`page.tsx:1569-1591`): «ماسک‌های خودکار» / "Auto masks", state persisted in `localStorage` (`vira.showAutoMasks`), default **on** (my call — the owner asked to see them).
- **Non-goal (v1):** simulating the actual inpaint result (a "clean preview" render) — separate feature if wanted later.
- **Eraser semantics (owner answer 2 — الف):** the eraser deletes **manual marks only**; automatic masks follow the block (move/resize via `text_boxes`, `views.py:554-585`) and extra erase area comes from the brush. No backend persistence of removed auto-masks — feature 8 stays frontend-only.

---

## Feature 9 — Remove the Finish button

**Owner decision (answer 4):** «دکمه finish رو حذف کن کاربردی نداره» — the Finish button is useless; remove it.

**Decisions:**

- Delete the Finish button UI (`frontend/app/projects/[id]/page.tsx:1342-1370`) and the chain machinery it owns: `chaining` state (`:139`), the Finish-chain section of the job-finish effect (`:313-337` — `if (!chaining) return;` through the `toast.chainDone` push), and its effect-deps entry (`:337`).
- **Keep** everything else in that effect: success/error toasts and the `autoViewRef` tab auto-switch (`:296-303`). All `chaining` references go together (builder verifies the exact set).
- Remove now-dead i18n keys: `ws.finish`, `ws.finishing`, `ws.finishHint` (`frontend/lib/i18n.tsx:393-395`) and `toast.chainDone` (`:804`) — verify no other usage first.
- **No replacement UI** (owner's call): the toolbar keeps its individual Clean / Render / Export buttons; the pipeline stays step-by-step.
- Interaction with feature 3: with the chain gone, `exportFormat`'s only remaining consumer is the export path — the modal owns format state (see feature 3).

---

## Resolved decisions (owner follow-up, 2026-12-08)

1. **Ordering:** this round ships **bundled with 1.0.4** — implementation appends to `docs/superpowers/plans/2026-12-06-ocr-health-and-supervision.md` as new parts; Persian release notes merge.
2. **Feature 8 eraser:** option **الف** — eraser affects manual marks only; auto masks follow block geometry (Feature 8).
3. **Empty blocks:** they **are** cleaned, but the Clean button **asks first** (Feature 4 — the dialog gates only the completely-empty class; text-but-untranslated blocks are always erased).
4. **Finish button:** removed entirely (Feature 9).
5. **Zoom Fit-mode buttons:** approved as specified in Feature 5 (buttons act on the effective scale `zoom ?? fitScale`).

## Notes for the planner (suggested slicing)

- **T1** page-list modal + rail removal + single desktop scrollbar (frontend only: `page.tsx`, `CanvasEditor.tsx`, `i18n.tsx`).
- **T2** export scope + variant modal **+ Finish removal** (frontend `page.tsx` + `i18n.tsx`; backend `serializers.py`, `views.py`, `services.py` + tests). Finish removal shares `page.tsx` with the export rework — one task avoids merge churn.
- **T3** clean: `include_empty` param + gates + confirm dialog + no-op-clean marks-cleaned + frontend `cleanHasWork` gate (backend `services.py`, `views.py` + tests; frontend `page.tsx`, `i18n.tsx`).
- **T4** zoom fixes + zoom UI (`CanvasEditor.tsx`).
- **T5** double-click creation (`CanvasEditor.tsx`).
- **T6** watermark picker fix (`WatermarkModal.tsx`).
- **T7** auto-mask overlay (`types.ts`, `CanvasEditor.tsx`, `page.tsx`, `i18n.tsx`).
- **T8** translation prompt block (`new frontend/lib/translation-prompt.ts`, `page.tsx`, `i18n.tsx`).
- Order above minimizes conflicts (T1/T4/T5 all touch `CanvasEditor.tsx` — do them consecutively).
- Per-task verification: `npm run typecheck` && `npm run lint` (frontend), `manage.py test studio` (T2/T3), manual smoke per feature.
