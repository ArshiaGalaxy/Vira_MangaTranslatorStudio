# Chapter Import Extraction Upgrade — Plan

Goal: upgrade `backend/studio/chapter_import.py` so stubborn pages work:
- **Asura Scans** (403) — fixed by browser-like request headers. Verified: 200 + 22 pages.
- **MangaPlus** (JS-only shell) — adapter calling `manga_viewer_v3` API + protobuf URL extraction.
  NOTE: MangaPlus currently IP-bans this network (even real Chrome gets "Account Banned"),
  so live verification is blocked; adapter is built from captured browser request details
  and tested with recorded/synthetic payloads.

## Tasks (TDD: write failing test → watch it fail → implement → pass)

1. [x] Tests file `backend/studio/tests.py` runs via `manage.py test studio`
2. [x] `browser_headers()` — browser-like UA/Accept/Accept-Language used by `fetch_public()`
3. [x] Embedded-data image extraction — JSON-LD `<script>` blocks + astro-island `props`
       attributes parsed for image URLs (catches SSR data beyond `<img>` tags)
4. [x] MangaPlus adapter — URL detection (`/viewer/<id>`), API call with SESSION-TOKEN,
       protobuf byte scanning for image URLs
5. [x] Honest errors — distinguish "site refused request" vs "JS-only site" vs "no images"
6. [x] Full test suite green (`manage.py test`) — 35/35, EXIT=0
7. [x] Live-verify Asura URL end-to-end through `discover_chapter()` — 24 images found
8. [x] Commit — bd75cff (feature) + 9af9371 (version bump)
9. [x] Bump version to 1.0.2 — Cargo.toml/lock, tauri.conf.json, package(-lock).json,
       settings page, update_system.py CURRENT_VERSION, READMEs
10. [x] Build exe — `Vira_1.0.2_x64-setup.exe` (138,915,372 bytes), build script exit success
11. [x] Update desktop/version-manifest.json + commit — 5acabfe

## Verification evidence

- RED: 35 tests → 33 errors + 1 failure (functions absent).
- GREEN: `manage.py test` → "Found 35 test(s)", EXIT=0.
- Live Asura: `discover_chapter(...)` → 24 images, labels + token round-trip OK.
- Live MangaPlus: honest `ValueError: MangaPlus refused the request: Invalid user: Invalid user access(11302)`
  (their IP/transport ban — real Chrome is refused too; adapter structure verified against
  the site's own protobuf definitions and captured request).

## Decisions
- No new runtime dependencies (h2/curl_cffi installed only for probing; will uninstall).
- SSRF protections unchanged (private-IP block, ports, size caps, redirects).
- Error messages become specific and honest.
