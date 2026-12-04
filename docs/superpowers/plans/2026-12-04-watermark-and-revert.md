# Plan — Watermark feature + mask revert + badge fix (v1.0.2 rebuild)

Date: 2026-12-04 · Status: approved (design confirmed by user: preview yes, per-page, 9-position grid, cleaned-zip toggle, fixed ~20% scale)

## Scope

1. **Mask revert** (done): `cv_auto.py` restored to committed polygon algorithm; `comic_text_mask.onnx` removed from `requirements-ai-assets.txt` and deleted from disk (repo + AppData models dir). `textmask.py`/`test_textmask.py` stay untracked & unwired (real-model tests auto-skip now).
2. **Launcher badge fix**: `Stage` serializes snake_case (`ai_install`, `python_env`) but `app.js` switches on `aiinstall`/`pythonenv` → success branch never fired → badge stayed yellow. Fix: alias-map incoming stage once in `handleMessage`.
3. **Watermark feature** (below).
4. **Rebuild** installer as **v1.0.2** (user corrected 1.2.0 → 1.0.2).

## Watermark design decisions (approved)

- Per-page: `watermark_image` (media URL string) + `watermark_position` (9-grid: top/left/center/right × top/mid/bottom).
- Project-level toggle: `watermark_on_cleaned` → governs cleaned preview + clean ZIP.
- Fixed scale: watermark width = 20% of page width, margin = 2% (no slider).
- Rendered exports (PDF/ZIP/PSD) always burn; clean ZIP burns only when toggle on.
- Preview: overlay `<img>` in CanvasEditor — rendered view always, cleaned view only with toggle, original never.
- Modal: file picker (png/jpg/webp/…), 3×3 position grid, "Apply to this page" / "Apply to all pages" / "Remove", toggle for cleaned.

## Tasks

### T1 · Badge fix (launcher)
- `desktop/src-tauri/ui/app.js` → in `handleMessage`, map `payload.stage`: `python_env→pythonenv`, `ai_install→aiinstall` before destructuring use. No HTML/stageOrder changes.
- Verify: `node --check app.js`.

### T2 · Backend model fields + migration
- `backend/studio/models.py`:
  - `Page.watermark_image = CharField(max_length=500, blank=True, default="")` (stores `/media/projects/<id>/watermarks/<file>` URL)
  - `Page.watermark_position = CharField(max_length=16, default="bottom-right", choices=9 POSITIONS)`
  - `Project.watermark_on_cleaned = BooleanField(default=False)`
- `makemigrations studio` → `0010_…`.

### T3 · Backend endpoints
- `PageSerializer` (serializers.py:151): expose `watermark_image_url` (source `watermark_image`), `watermark_position`.
- `ProjectDetailSerializer` (serializers.py:217): expose `watermark_on_cleaned`.
- `ProjectViewSet` actions (views.py, near `apply` :283):
  - `POST /api/projects/<id>/watermarks/` — multipart `image`; validate type (png/jpg/jpeg/webp/gif/bmp) + ≤5 MB; save to `_project_media(project)/watermarks/<stem>-<uuid8><ext>`; return `{"url": "/media/…"}`.
  - `POST /api/projects/<id>/watermark/` — JSON, any subset: `pages` (`"all"` | list of page UUIDs), `image` (URL or `""` to clear), `position`, `on_cleaned` (project-level). Returns `{"updated": n, "on_cleaned": bool}`.

### T4 · Burn helper + export wiring (`backend/studio/services.py`)
- `_burn_watermark(image, page) -> Image`: no url/missing file → return image unchanged; else open RGBA, resize to 20% page width (LANCZOS), paste with alpha at position, 2% margin, return RGB.
- `_run_clean_zip` (:1118): burn each entry **iff** `project.watermark_on_cleaned`.
- `run_apply` (:1023): burn `output_images` per page (aligned with `pages`) **before** webtoon combine / zip / pdf.
- PSD loop (:1084): burn the background image passed to `create_page_psd` (translated export → always).

### T5 · Backend tests (RED → GREEN)
- New `backend/studio/test_watermark.py`:
  - burn places pixels in chosen corner (synthetic page + red wm; assert corner red, opposite unchanged); position variants; no-wm passthrough; missing file passthrough.
  - API: upload saves file + returns url; apply sets single page vs `"all"`; `on_cleaned` toggles project; invalid file rejected.
  - clean-zip honors toggle (mirror `test_export.py` setup).
- Run: full backend suite (existing 43 + new).

### T6 · Frontend types + i18n
- `frontend/lib/types.ts`: Page + `watermark_image_url`, `watermark_position`; Project + `watermark_on_cleaned`.
- `frontend/lib/i18n.tsx`: `ws.watermark*` en+fa keys (button, title, file, position, applyPage, applyAll, remove, cleanedToggle, hint).

### T7 · WatermarkModal + toolbar button
- New `frontend/components/workspace/WatermarkModal.tsx` (uses `Modal` from `@/components/ui`): file input → `api.uploadForm` → url; 3×3 position grid; apply-all/apply-this/remove; cleaned toggle (saves immediately, `on_cleaned` only).
- `page.tsx` toolbar (next to Guide :1235): `IconBtn` (lucide `Stamp`) → `setWatermarkOpen(true)`; render modal; refetch project after save (existing load fn) so `bust()` refreshes preview.

### T8 · Preview overlay
- `CanvasEditor.tsx`: optional prop `watermark?: { url: string; position: string } | null`; render absolutely-positioned `<img>` (width 20%, margin 2%, pointer-events-none) sibling after the main `<img>` (mirror mask-svg overlay :652).
- `page.tsx` passes: rendered → always; cleaned → iff `project.watermark_on_cleaned`; original → null.

### T9 · Verification
- Backend: full test suite green.
- Frontend: `tsc`/`next build` (or project's lint/build script) green.
- Launcher: `node --check` on app.js; UI id check unchanged.
- Rust: unchanged this round → `cargo test` quick confirm (17 tests).

### T10 · Rebuild v1.0.2
- `desktop/scripts/build-app.ps1` → new `Vira_1.0.2_x64-setup.exe`.
- Confirm payload: `requirements-ai-assets.txt` without comic_text_mask; UI contains badge fix.
