# AI install UX, legacy cleanup and hardware support matrix

**Date:** 2026-12-10 · **Owner:** Arshia · **Status:** draft for review

## Why

Three problems hit the same surface at once:

1. Users who installed AI on an older (paddle-era) build carry obsolete packages
   (`paddlepaddle`, `paddlex`, `torch`, …) that waste gigabytes and can
   conflict with the ONNX engine. The install marker has no generation, so a
   new `ai-tools` bundle is never picked up: `skip_install` treats the old
   install as current.
2. The setup page still advertises the old numbers ("about 640 MB",
   "paddlepaddle, onnxruntime"), which no longer match what is downloaded.
3. Downloads and installs show only a thin per-file bar; phases without byte
   counts look frozen, and nothing tells the user at the end whether the
   engine really works. The README also lacks a precise statement of which
   machines get all features.

## Measured facts (2026-12-10, this machine)

| Item | Size |
|---|---|
| `Vira_1.0.4_x64-setup.exe` | 140,046,807 B (133.6 MiB) |
| `vira-ai-wheels.zip` (97 wheels) | 207,961,189 B compressed / 211,145,892 B installed |
| LaMa inpainting model | 197.9 MB |
| PP-OCRv6 det / rec / textline-ori | 59.2 / 73.2 / 6.5 MB (336.6 MB total) |
| `get-pip.py` + pip tooling wheels | 2.3 MB + 2.9 MB |
| **Total AI download** | **≈ 540 MB (566,356,481 B)** |
| **Total AI installed** | **≈ 541 MB** |

## Goals

1. One-time cleanup of obsolete AI files for existing users, without a full
   site-packages wipe.
2. Incremental AI updates: a generation in the marker so a new bundle is
   detected, and only changed models/wheels are fetched.
3. Honest, simple setup-page copy in English with a plain-language size
   breakdown.
4. Every AI step visibly alive: animated step chips, per-file and aggregate
   progress bars, indeterminate phases, an install counter, and a final real
   OCR test.
5. A README support matrix (OS, architecture, CPU, AVX, GPU, RAM, disk).

## Non-goals

- Splitting the wheel bundle into per-wheel assets (explicitly rejected by the
  owner, 2026-12-10). The 198 MB zip stays one resumable download.
- Changing which models are used or how OCR itself runs.
- GPU acceleration.
- Redesigning the launcher UI.

## Owner decisions (2026-12-10)

- Targeted cleanup + automatic repair (not a full wipe, not warning-only, no
  extra confirmation dialog).
- New setup-page copy in English.
- Final verify = a real OCR test (load the models, run the test image),
  visible in the UI.
- README: verified facts + suggested numbers (8 GB RAM, ~2 GB free disk).
- The wheels bundle stays a single zip.
- The agent performs the commits.

## Design

### 1. Marker generation (incremental updates)

- `.vira-ai-ok` currently contains `ok` and carries no version. Write a small
  generation payload instead (format is the builder's call, e.g. `gen=2`).
- At startup, a marker without the current generation means "AI files are from
  an older version": enable Install AI and show a one-line notice. The health
  probe (`models_missing`) stays as the second safety net.
- After a successful install + verify, write the current generation.
- With the generation in place, a new `ai-tools` bundle is detected; pip skips
  unchanged wheels and `ai_fetch.py` skips unchanged models (per-file SHA-256),
  so an update only transfers what changed (the 198 MB zip only when the
  bundle itself changed).

### 2. Legacy cleanup inside repair

- Compute a cleanup plan as a pure function (unit-tested): obsolete
  distributions present among `paddlepaddle`, `paddlepaddle-gpu`, `paddlex`,
  `torch`, `torchvision`, `torchaudio`; plus the cache dirs
  `%USERPROFILE%\.paddlex` and `%USERPROFILE%\.paddle`.
- During Install/repair, before the download phase: `pip uninstall -y` those
  distributions, delete the cache dirs, log each removal and the freed bytes.
  The UI shows one line ("Removing old AI files… → freed X MB").
- `paddleocr` and `onnxruntime` are kept.
- After cleanup, run the health probe. If it still fails, fall back to the
  existing full-wipe path (the `reset-ai-marker.bat` semantics) only on an
  explicit retry.

### 3. Setup-page copy (English, plain)

- Description: “Optional. One-time download of about 540 MB. Vira works fine
  without it.”
- Breakdown summary: “What is in those 540 MB”
  - AI libraries — about 200 MB
  - Image-cleanup model — about 198 MB
  - Text-reading models — about 140 MB
  - Setup helpers — about 5 MB
- Note: “Internet is needed only for this step. Already-downloaded files are
  verified and reused.”
- Model wording everywhere in the UI (progress lines, verify): “finding the
  text”, “reading the text”, “checking text direction”, “cleaning old text from
  the image”. Technical names (`PP-OCRv6_medium_det`, …) stay in the logs only.

### 4. Progress and animation

- Aggregate download progress: sum the known sizes of the file set and drive
  the overall AI bar with bytes done / total, so it moves smoothly instead of
  jumping between phase percentages.
- Keep the per-file bar (name, %, MB done / MB total).
- Indeterminate shimmer bar for phases without byte counts (cleanup, pip
  install, final test).
- Step chips: spinner on the active step, check on done (the pulse already
  exists).
- During install: “Installing package i of n” parsed from pip output
  (display-only, never used for correctness).
- Keep the elapsed timer.

### 5. Final verify (real OCR test)

- A visible step “Testing the OCR engine…” while `ai_warmup.py` loads the
  models and predicts on the synthetic image (this already happens today;
  the change is surfacing it as its own animated step).
- Success → green “OCR engine verified”; failure → the error box with the
  reason and a Try again button.
- On success refresh the OCR health cache.

### 6. README support matrix

Add to `README.md` (fa) and `README.en.md` (en):

| | Works? | Notes |
|---|---|---|
| Windows 10/11 64-bit (x64) | ✅ all features | recommended platform |
| Windows ARM64 | ✅ via x64 emulation | slower; native build on the roadmap |
| Windows 32-bit | ⛔ | not supported |
| Linux / macOS | 🔄 source only | desktop installer not available |

- CPU: any x64 processor; AVX is not required (faster when present); no GPU is
  used or needed.
- RAM: 8 GB recommended.
- Disk: installer 140 MB; AI adds ~540 MB of download and ~541 MB installed;
  allow ~2 GB free for work files and temp space.

## Risks

- Uninstalling packages can break the venv if a kept package depends on a
  removed one. Mitigation: run the health probe after cleanup; offer the
  full-wipe retry on failure.
- Parsing pip output is brittle; it only feeds a counter, never decisions.
- Deleting `~/.paddlex` could surprise users who use Paddle outside Vira.
  Mitigation: only inside Vira's repair flow, and log exactly what was deleted.

## Testing / verification

- Rust unit tests: marker generation, cleanup-plan pure function, progress
  aggregation.
- `ai_warmup.py` / health probe tests stay as they are.
- Gates: `manage.py test studio`, `npm run typecheck`, `npm run lint`,
  `cargo test`.
- Manual: fresh install, legacy-install repair, offline bundle fallback,
  failed verify path (corrupt model), README matrix check on a non-AVX CPU if
  available.

## Builder freedom

- Marker payload format and file name.
- Exact pip-output parsing and the shimmer implementation.
- Exact copy wording within the sizes above.
