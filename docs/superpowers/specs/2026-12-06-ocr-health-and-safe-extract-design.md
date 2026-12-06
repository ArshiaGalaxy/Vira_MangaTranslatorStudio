# Design: OCR health checks, bundled runtimes, and a failure-proof Extract

- Date: 2026-12-06
- Status: design approved by owner; ready for implementation planning
- Scope: desktop app (Tauri/Rust), backend (Django), studio frontend (Next.js), build scripts
- Related evidence: `vira-diagnostics-20261206-1338.zip` from a user whose install "succeeded" but whose OCR engine could never start

## 1. The problem (why this exists)

A user installed the optional AI packages through the in-app **Install AI**
button. The installer finished and reported `AI libraries installed`. Every
attempt to run **Extract** then failed, and the studio showed a bare
`500 Internal Server Error`.

The diagnostics bundle shows what actually happened, repeated identically in
every one of the eight app sessions in the log:

```
POST /api/projects/<id>/extract           -> 202   (job accepted)
ImportError: DLL load failed while importing libpaddle:
  A dynamic link library (DLL) initialization routine failed.
Job ... failed
<seconds later> Failed to proxy http://127.0.0.1:8642/... -> ECONNREFUSED
```

Two independent defects:

1. **The install never verifies anything.** `desktop/src-tauri/src/ai.rs`
   runs three phases (fetch wheels, `pip download`, offline `pip install`),
   then writes a marker file. Nothing ever imports the engine, so a broken
   engine is reported as a successful install. The user only finds out at the
   worst possible moment — after clicking Extract.
2. **The failure kills the backend.** The paddle DLL import failure takes the
   Django dev server down with it; every later request gets `ECONNREFUSED`,
   which Next.js surfaces to the user as an unexplained `500`.

Two secondary defects visible in the same logs:

3. **Models are fetched during Extract.** PaddleOCR downloads its detection /
   recognition models lazily on first use — the log shows
   `Creating model: PP-LCNet_x1_0_textline_ori` while a job was running. The
   affected project was configured with `ocr_version: PP-OCRv3`, i.e. an
   *older* model set than the default, which is not the set a fresh install
   has warmed. So the first Extract is also a large download that can fail,
   stall, or produce a long silent wait.
4. **The `500` itself is opaque.** `frontend/lib/api.ts` renders
   `${res.status} ${res.statusText}` with no recovery advice, and network
   failures are not mapped to a friendly message at all.

Environment facts from the same bundle (all local, unrelated to the user's
internet connection, which was up):

- `paddleocr 3.7.0`, `paddlepaddle 3.2.2`, `onnxruntime 1.23.2` present
- `C:\...\site-packages\paddle\base\libpaddle.pyd` present
- Paddle model cache `~\.paddlex\official_models\...` already populated
- Windows 10 19045, AMD64, 4 logical CPUs — AVX status unknown at the time

## 2. Intent

Make it structurally impossible for a user to reach the Extract button with a
broken OCR engine, and when something *is* wrong (damaged install, CPU
without AVX, missing runtime), tell them **in Persian, specifically, and with
a Fix button** — instead of an English `500`.

The product promise stays: *install and use*. The app must never ask the user
to install system components, accept a UAC prompt, or wait for a download in
the middle of Extract.

## 3. Goals

- G1. **Core ships everything needed for the bundled Python to load native
  DLLs.** The three Microsoft C++ runtime DLLs ship with the product; no
  system modification, no UAC, no download at the user's machine.
- G2. **AVX is detected before Install AI is offered.** Machines without AVX
  never download AI packages and never see an Extract failure.
- G3. **Install AI verifies itself.** A new final phase warms the OCR models
  and proves the engine imports, in a child process. The success marker is
  only written when verification passes.
- G4. **Startup runs every check that can run.** The launcher checklist
  reports OCR health in English while the studio loads; results are cached.
- G5. **Extract never fails with a bare 500.** A preflight returns a
  structured `400` with a Persian message and a machine-readable reason code;
  client/network errors map to Persian text too.
- G6. **Studio shows an obvious Persian warning banner with a Fix action** for
  any unhealthy state, and explains what is missing instead of hiding it.
- G7. **Extract downloads nothing.** PP-OCRv6 models are prepared during
  Install AI, not on first use.

## 4. Non-goals and anti-goals

- Non-goal: translating the launcher start screen (it stays English).
- Non-goal: shipping an alternative OCR engine for non-AVX CPUs (future work;
  the honest message is enough for now).
- Non-goal: automatically installing anything system-wide.
- **Anti-goal: any UAC prompt or silent system installer.** If a fix requires
  it, we do not do it — we bundle instead (that is what G1 is for).
- **Anti-goal: blocking the app from starting.** An unhealthy engine always
  still allows Start; the studio is usable for manual translation, rendering
  and export without AI (this is an explicit product decision).
- **Anti-goal: network activity during Extract.**

## 5. Constraints

- **Scope (owner decision): install, verification, and startup checks ship
  for the desktop app** (NSIS install, bundled Python under
  `payload/runtimes/python`). Running from source (`start.bat`, venv at
  `backend/.venv`) stays developer-only — `install-ai.bat` is not extended
  with a verify phase and `start.bat` gains **only** the mechanical DLL copy
  from 6.1 (nothing else changes). Consequence: health detection must be
  **probe-first** (`importlib.util.find_spec("paddle")` before any import),
  marker-file presence alone is insufficient, otherwise a working source-mode
  install would report `not_installed` forever.
- The bundled C++ runtime DLLs (6.1) are placed beside **both** Python
  interpreters — bundled (desktop) and venv (source) — as originally agreed;
  only the *verification flow* is desktop-only.
- Model files are large (~hundreds of MB); preparation belongs in Install AI,
  which already requires the internet and has resumable, SHA-verified
  transfers (`desktop/scripts/ai_fetch.py`, staged into the payload as
  `backend/ai_fetch.py`, + `backend/requirements-ai-assets.txt`).
- Health checks that may hard-crash must run **out of process**: the observed
  paddle failure took Django down with it.
- Microsoft's C++ runtime DLLs are redistributable; their redistribution is
  subject to Microsoft's redistribution terms. We keep them unmodified and
  record them in a third-party notice file.

## 6. Design

### 6.1 Core: bundled C++ runtime (G1)

Ship `msvcp140.dll`, `vcruntime140.dll`, `vcruntime140_1.dll` (x64) — the
dependency set to confirm against a real `libpaddle.pyd` during
implementation (add `msvcp140_1.dll` / `msvcp140_2.dll` only if the probe
shows they are needed).

Placement (Windows resolves an extension module's dependencies from the
application directory first):

- Desktop: `payload/runtimes/python/` — beside `python.exe`.
- Source: `backend/.venv/Scripts/` — beside the venv's `python.exe`, copied
  by `start.bat` on bootstrap **if missing** (one `if not exist … copy`
  block; no other `start.bat` change).

Acquisition: the three DLLs are **checked into the repo** under
`backend/_vcruntime/` (x64, unmodified, ~1.5 MB total). This removes all
build-time downloading for this step and gives source mode a source too:
`build-app.ps1` copies them into the payload (asserting the file list so a
payload regression fails the build); `start.bat` copies them into the venv
`Scripts/` dir. A `THIRD-PARTY-NOTICES.md` entry records the Microsoft
redistributable license notice.

Because these files are present from a plain core install, the `vcrt_missing`
reason code should be unreachable in practice — it remains as a detection for
damaged installations.

### 6.2 AVX detection and gating Install AI (G2)

Two equivalent probes, both without AI packages:

- **Launcher (Rust, zero dependencies):**
  `std::arch::x86_64::is_x86_feature_detected!("avx")` (plus `"avx2"` for
  information only). Gated by `cfg(target_arch = "x86_64")`.
- **Backend (Python):**
  `ctypes.windll.kernel32.IsProcessorFeaturePresent(39)` (AVX) and `40`
  (AVX2).

Behaviour:

- The launcher computes this during the bootstrap checklist and stores it in
  `SharedState` (new field, e.g. `ai_support: AiSupport { avx, avx2 }`).
- When AVX is absent the **Install AI button is disabled** with the English
  line: `Automatic text extraction is not supported on this CPU`.
  The launcher must also reject `install_ai` at the Rust command level, not
  just hide the button.
- The start screen remains English (product decision).
- Non-x86_64 builds (Windows on ARM, which the roadmap says runs via
  emulation): treated exactly like missing AVX — same "not supported"
  message (owner decision; no separate ARM copy).

### 6.3 Install AI: new final "prepare & verify" phase (G3, G7)

Insert a phase after `phase2_offline_install` and **before** `MARKER_AI` is
written:

```
phase0_fetch → phase1_pip_download → phase2_offline_install
            → phase3_prepare_and_verify
            → marker + snapshot + progress(100)
```

(Correction from review: the fetch helper `ai_fetch.py` lives in
`desktop/scripts/` and is staged into the payload as `backend/ai_fetch.py`;
files placed in the repo's `backend/` directory are auto-copied into the
payload by `build-app.ps1` — so the new `ai_warmup.py` belongs in the repo's
`backend/` directory and needs no staging changes.)

`phase3` runs the new `ai_warmup.py` (run by the bundled Python, in a child
process) that:

1. imports `paddle`, `paddleocr`, `onnxruntime` and prints one machine
   readable line per check, e.g. `CHECK paddle_import OK` /
   `CHECK paddle_import FAIL <tail of stderr>`;
2. probes AVX via `IsProcessorFeaturePresent(39)`;
3. constructs `PaddleOCR(lang="en", ocr_version="PP-OCRv6", ...)` with the
   same parameters `comic_translator/ocr.py` uses and runs `predict()` on a
   tiny generated image. This forces PaddleX to download PP-OCRv6 detection,
   recognition and (if enabled) textline-orientation models into
   `~/.paddlex/official_models/...`, which is where PaddleOCR looks for them;
4. verifies the expected model files exist on disk afterwards;
5. exits non-zero with a reason code if anything failed.

On success the launcher writes the AI marker **and** persists
`%LOCALAPPDATA%\Vira\ocr-health.json`:

```json
{ "status": "ok", "avx": true, "engine": "PP-OCRv6",
  "checks": { "paddle_import": "ok", "models": "ok" },
  "ai_packages": "installed", "updated_at": "..." }
```

On failure: the AI panel shows a specific English reason (not
`AI libraries installed`), no marker is written, and the same health JSON is
written with `status: "error"` plus the reason code. The existing resumable
download cache means re-running Install AI is cheap.

**Repair mode (fixes a defect found in review):** today `run_install`
returns immediately when `AiState::Installed`, which would make the studio's
Fix button a dead no-op in exactly the two states it exists for
(`paddle_import_failed`, `models_missing`). The `install_ai` command
therefore gains `force: Option<bool>` — **optional**, so the existing
`invoke("install_ai")` call in `ui/app.js:194` (no arguments) keeps working;
when `Some(true)` the command clears `MARKER_AI`, sets state
`NotInstalled`, and re-runs phases 0–3 (the wheel cache makes this fast;
phase 3 alone repairs `models_missing`). The launcher's AI panel gains a
"Repair" button that passes `force: true`, used whenever its stored health
state is `error`.

Model warm-up is the only network step in this phase; it is resumable
(PaddleX caches per model) and reports progress by echoing the child process's
`Creating model: ...` lines into the existing AI progress panel.

### 6.4 Startup health check (G4)

The launcher already drives a bootstrap checklist. Add an OCR health step that
runs `python backend/ocr_health.py --json` (a thin, Django-free wrapper around
the same checks as 6.3, skipping model download) right after the Python
environment is prepared:

- runs in a child process with a timeout (a crash there cannot take the
  launcher or Django down);
- result goes to the checklist as an English line —
  `OCR engine: ready` / `OCR engine: not installed` /
  `OCR engine: unavailable — CPU lacks AVX` / `OCR engine: broken (details in log)`;
- result is persisted to `ocr-health.json` for the backend and the studio;
- a check that fails **warns, never blocks Start** (explicit product
  decision).

The studio independently re-probes AVX (6.2) so its Persian message is correct
even if the launcher cache is stale or absent.

### 6.5 Backend API (G5)

New `backend/studio/ocr_health.py`:

- `get_health(force=False) -> dict` — reads `ocr-health.json`, re-runs the
  child-process probe if the file is missing/stale (stale = older than 24h, or
  older than the AI marker / site-packages `mtime`), with a bounded timeout and
  a cached in-process result.
- **Single source of checks:** the child-process probe *is* the CLI wrapper
  `backend/ocr_health.py` from 6.4, spawned with `sys.executable`, a bounded
  timeout and `--json` — the same file the launcher runs at startup. All
  check logic lives in that one file; `get_health()` only orchestrates
  caching/staleness. Never re-implement the checks in-process (§5 rule).
- Reason codes shared by backend, frontend and launcher:

| code | detected by | meaning |
|---|---|---|
| `ok` | — | engine healthy |
| `not_installed` | probe-first: `find_spec("paddle")` absent (marker is a hint, not the source of truth — see scope note in §5) | Install AI has not been run |
| `avx_missing` | AVX probe | CPU cannot run paddle; permanent |
| `paddle_import_failed` | import probe | engine broken; `detail` = stderr tail |
| `models_missing` | model files probe | models not prepared; repair = re-run Install AI |
| `python_runtime_missing` | probe cannot start Python | payload damaged |

- `GET /api/ocr-health` returns that JSON.
- The preflight guards **both** OCR-triggering endpoints: `POST
  /api/projects/:id/extract` and the `reocr` action (found during review) —
  same 400 payload on both.
- `POST /api/projects/:id/extract` gains a preflight **before** the job is
  submitted: if health is not `ok`, return
  `400 { "error": "<Persian message>", "code": "<reason>", "fix": "<action>" }`
  and never start a job. This is the belt to 6.4's braces: even with a stale
  cache, the request that used to produce `500` now produces an actionable 400.
- The preflight must be cheap when the cache is fresh (a file read); only a
  stale/absent cache triggers the child-process probe, and the endpoint shows a
  loading state for it (see 6.7).

### 6.6 Studio UX (G6)

**Warning banner** in the workspace (above the toolbar, obvious, not a toast)
shown whenever `/api/ocr-health` returns anything but `ok`:

| code | Persian copy (starting point, to be polished) | Fix button |
|---|---|---|
| `not_installed` | «تشخیص خودکار متن هنوز نصب نیست. با نصب ابزار AI فعال می‌شود.» | `Install AI` |
| `avx_missing` | «پردازندهٔ این رایانه از AVX پشتیبانی نمی‌کند و استخراج خودکار متن در دسترس نیست. می‌توانید متن حباب‌ها را دستی وارد و ترجمه کنید.» | none — explain instead |
| `paddle_import_failed` | «موتور تشخیص متن (OCR) روی این سیستم اجرا نمی‌شود.» + `detail` (short, truncated) | `تلاش دوباره` (re-run install/repair) |
| `models_missing` | «مدل‌های زبانی OCR دانلود نشده‌اند.» | `تلاش دوباره` |
| `python_runtime_missing` | «فایل‌های برنامه آسیب دیده‌اند — برنامه را دوباره نصب کنید.» | reinstall hint |

- The **Fix** action in desktop mode invokes the Tauri command
  `install_ai` with `force: true` and shows an in-studio progress modal fed
  by the existing AI progress events; on success it re-fetches
  `/api/ocr-health` and clears the banner. See 6.3 for why `force` is
  required (without it the command no-ops while the marker exists).

  **IPC permission (found in review — without this the button is
  ACL-denied):** the studio page runs from origin `http://127.0.0.1:<port>`
  (the webview does `location.replace` into the Next server), which Tauri v2
  treats as a *remote* origin. `withGlobalTauri` only injects the glue
  script; it does not grant invoke rights. The `core:default` capability in
  `desktop/src-tauri/capabilities/default.json` must add
  `"remote": { "urls": ["http://127.0.0.1:*"] }` (LAN origins are
  deliberately **not** listed — a remote LAN browser has no Tauri anyway).
  The frontend must guard every invoke with
  `typeof window.__TAURI__ !== "undefined"` **and** treat a rejected invoke
  as "desktop integration unavailable" → fall back to the LAN-style message,
  so a misconfigured capability degrades to a hint, never a dead button.
  A packaged-run verification item (§8) exercises this path — it has never
  been run in production today.
- **Non-Tauri clients get no Fix button** (owner decision): in LAN mode
  (plain browser, another device — `lan-gate.js` proxies `/api/ocr-health`
  transparently) and in plain source-mode web sessions, show the Persian
  explanation plus the hint «برای تعمیر، روی رایانه‌ای که ویرا روی آن نصب
  است، Install AI را دوباره بزنید» — never a dead button, never a shell
  command aimed at the wrong machine. Detect via
  `typeof window.__TAURI__`.
- The **Extract** button is still clickable (no blocking), but the preflight's
  400 lands in the banner + toast with the Persian text instead of a 500.

**Error text and loading states** (`frontend/lib/api.ts` and the workspace):

- `fetch` rejection (backend down / proxy `ECONNREFUSED`) → Persian
  «اتصال به سرور برقرار نشد. چند لحظه بعد دوباره تلاش کنید.» instead of an
  unhandled rejection.
- `500` with no parseable body → «خطای داخلی سرور — لاگ برنامه را ببینید»
  instead of `500 Internal Server Error`.
- While `/api/ocr-health` is being probed → a visible `checking…` state on the
  banner/Extract control (never a silent button).
- The existing Extract progress bar gains an explicit
  «در حال آماده‌سازی مدل‌ها…» stage label if the engine reports warm-up work.

### 6.7 Single OCR model (G7 + simplification)

Today the workspace exposes `OCR_VERSIONS = [PP-OCRv6, v5, v4, v3]` and the
global config default on the affected machine was `PP-OCRv3` — which is what
caused the extra model download during Extract.

Decision (my call, flagged for the owner to veto): **PP-OCRv6 only.**

- Remove the version dropdown from the workspace toolbar (it is replaced by
  the health status from 6.4/6.5).
- The backend accepts but ignores a legacy `ocr_version` param, and normalizes
  `config.ocr.ocr_version` to `PP-OCRv6` at read time so existing installs
  with `PP-OCRv3`/`v4`/`v5` in their config stop triggering model fetches.
- Install AI prepares exactly the PP-OCRv6 model set.
- *(Owner confirmed this decision on 2026-12-06.)*

### 6.8 Backend supervision — keep the studio alive (owner decision: 2-الف)

Preflight makes the *known* trigger unreachable, but any other native crash
(OOM, corrupt image, probe passing yet the in-thread import failing anyway)
still leaves the original incident's worst state: Django dead, every request
`ECONNREFUSED`, studio showing 500s until the user restarts the whole app.

Design (mechanism corrected after review — none of this exists today):

- **Retain the child.** `start_flow` (`services.rs`) currently drops the
  Django `Child` handle in a local when it returns, and nothing ever waits on
  it. Refactor the inline spawn into a reusable `spawn_backend(state) ->
  Child` used by both `start_flow` and the supervisor, and store the `Child`
  in `SharedState` (behind the existing mutex) instead of letting it drop.
- **A dedicated supervisor thread** owns the `Child`: it calls
  `child.wait()` (blocking) — no polling loop, no busy wait. When `wait()`
  returns while the app is supposed to be running, the backend has died.
  (Fallback for handle-loss cases: keep `proc::Tracked` pid and use
  `WaitForSingleObject` on an `OpenProcess` handle; `proc::Tracked`'s
  `handle: 0` field exists but is never populated today.)
- **Restart with bounded budget:** re-run `spawn_backend` + the existing
  `wait_health` gate, up to **3 restarts within a rolling 10 minutes**. A
  crash loop beyond that stops retrying and surfaces `Stage::Failed` with
  `Backend keeps stopping — see logs` (so a genuinely broken install does
  not spin forever).
- **Event emission must not clobber the stage.** `SharedState::emit`
  unconditionally overwrites `stage`/`stage_message` and `error: Some(true)`
  sticks permanently; the codebase already has `emit_update` with a comment
  warning about this hazard (`state.rs`). The restart signal therefore goes
  through a **stage-neutral dispatch** (a new non-stage event kind, or
  `emit_update` with `stage: None`) — never through plain `emit`.
- The studio listens for the restart signal and shows a transient notice:
  «سرور دوباره راه‌اندازی شد — اگر مشکل ادامه داشت، صفحه را تازه کنید.»
  During the restart window `/api` calls fail; `api.ts`'s network-error
  mapping (6.6) covers them with the Persian retry message, so no raw 500 is
  ever shown even mid-restart. The listener uses the same Tauri IPC path as
  6.6's Fix button and inherits its capability + guard rules.
- Restarts increment a counter surfaced in the diagnostics bundle so a
  recurring crash is visible in the next report.

Out of scope: supervision of the Next.js static serving (it is a built-in
static file server in the launcher, far less crash-prone than the Python
process loading native AI libraries).

## 7. What the user experiences, end to end

Healthy machine: install → Start → checklist shows `OCR engine: ready` →
studio opens with no banner → Extract runs entirely offline and locally.

Machine without AVX: Install AI is visibly unavailable from the start screen
with one English line; the studio shows the Persian explanation and the manual
workflow is unaffected. No wasted 400 MB download, no failure.

Broken/damaged engine: Install AI ends with a specific failure instead of a
false success; if it slips through, the studio banner says exactly what is
wrong in Persian with a working Fix button, and Extract returns a 400 with
that message — never a bare 500.

Backend dies anyway (any other native crash): the launcher supervisor
restarts it within seconds, the studio shows «سرور دوباره راه‌اندازی شد»,
and any calls made during the gap get the Persian retry message — not a 500,
not a dead session.

## 8. Verification plan

- Unit: health JSON parsing/staleness; `/extract` **and `reocr`** preflight
  each return 400 with every reason code (Django `SimpleTestCase`);
  reason-code → Persian string table has no gaps; `api.ts` error mapping
  tests.
- Python CLI: `ocr_health.py --json` returns each reason code under forced
  conditions (env hook, e.g. `VIRA_FORCE_NO_AVX=1`).
- Rust: `AiSupport` gating rejects `install_ai` when AVX is absent; phase3
  marker semantics (marker written only on success); `force` repair clears
  marker and re-runs phases. **`ai.rs` has no test module today — these are
  new tests** (`runtime.rs` has one to extend alongside).
- Rust: backend supervisor — spawn a deliberately short-lived stub child via
  `spawn_backend`, assert the supervisor restarts it ≤3× and then gives up
  inside the budget window; assert restart events go through stage-neutral
  dispatch and do **not** mutate `Snapshot.stage`.
- **Packaged-run (manual, first time ever exercising this path):** in the
  installed app, press Fix in the studio (Tauri IPC from origin
  `http://127.0.0.1:<port>`), receive AI progress events, and see the
  restart notice after killing `python.exe` — confirms the capability's
  `remote.urls` grant works in production, not just dev.
- Build: `build-app.ps1` asserts the three DLLs (from `backend/_vcruntime/`)
  landed in the payload.
- Manual matrix: (a) healthy, (b) `VIRA_FORCE_NO_AVX=1` test hook to simulate
  a non-AVX CPU, (c) rename `libpaddle.pyd` to force
  `paddle_import_failed`, (d) delete `~/.paddlex` to force `models_missing`,
  (e) run from source without Install AI (`not_installed`),
  (f) kill `python.exe` mid-session → supervisor restarts + studio notice,
  (g) open studio from a LAN client → banner shows no Fix button.

## 9. Rollout

**Everything ships together as desktop version 1.0.4** (owner decision):
payload gains the runtime DLLs and `ai_warmup.py`, launcher gains AVX gating,
phase-3 verify, repair mode and backend supervision, backend gains
`/api/ocr-health` + preflight, studio gains the Persian banner/Fix/error
mapping and loses the OCR version dropdown. Updater manifest + Persian
release notes; README troubleshooting rows replaced by the new
self-diagnosing flow.

Note: the reference machine from the incident has a pending one-click
diagnostic report (`vira-fix-paddle.bat`); its AVX result is still unknown.
Both fixes ship regardless — if that CPU lacks AVX, the user gets the honest
"not supported" path instead of a repair that could never work.

## 10. Decisions (resolved 2026-12-06 with the product owner)

- **Q1 — Windows on ARM:** same "not supported" message as missing AVX; no
  distinct ARM copy.
- **Q2 — OCR version dropdown:** removed; PP-OCRv6 is the only model set
  (6.7 confirmed).
- **Q3 — Versioning:** everything in **1.0.4**, one release.
- **Scope:** install + verify + startup checks are **desktop-app only**;
  source mode stays as-is (health detection is probe-first so source users
  are not misreported — see §5).
- **Backend death:** handled by launcher-side supervision with bounded
  restart (option 2-الف, 6.8) — not just friendlier wording.
- **Builder-resolved (owner may veto):**
  - Fix button needs a `force` repair mode because `install_ai` no-ops when
    the marker exists (6.3) — parameter is `Option<bool>` so the existing
    no-arg launcher call keeps working.
  - Tauri v2 capability must grant `remote.urls = http://127.0.0.1:*`, or
    the studio's Fix button and restart listener are ACL-denied at runtime
    (6.6/6.8) — verified in the packaged app (§8).
  - Supervisor mechanism: `Child` must be retained + a dedicated wait
    thread; stage signals go through stage-neutral dispatch so `Snapshot.stage`
    is not clobbered (6.8).
  - Runtime DLLs are checked into the repo under `backend/_vcruntime/` and
    copied by both `build-app.ps1` (payload) and `start.bat` (venv) (6.1).
  - LAN / non-Tauri clients show no Fix button — explanation + host hint
    only (6.6).
  - Preflight also guards the `reocr` endpoint (6.5).
