# PP-OCRv6 Install & Verify Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Install AI prepares the PP-OCRv6 model set automatically, PP-OCRv6 is the only OCR model the app can use, and every install-time failure is reported to the user with a specific reason instead of a false success.

**Architecture:** The launcher's AI install pipeline gains a fourth phase that runs a new Django-free script `backend/ai_warmup.py` in a child process. The script imports the engine, constructs `PaddleOCR(ocr_version="PP-OCRv6")` and runs one prediction on a tiny generated image (which makes PaddleX download the det/rec/textline-orientation models), then verifies the model files on disk. The AI marker is written only after this phase passes; failures are classified into user-facing headlines and persisted to `ocr-health.json`. A `force` repair mode makes retrying a failed install actually re-run instead of no-op-ing on an existing marker.

**Tech Stack:** Rust (Tauri v2 launcher), Python 3.10 (PaddleOCR 3.7 / PaddlePaddle 3.2 / PaddleX), Django 5.2 + DRF, Next.js 15 + React 19 + TypeScript, Windows batch.

**Spec:** `docs/superpowers/specs/2026-12-06-ocr-health-and-safe-extract-design.md` (§6.3, §6.7). The rest of that design (studio health banner/preflight, backend supervision, bundled C++ runtime, launcher AVX gating) is **not** part of this plan.

## Global Constraints

- PP-OCRv6 only. No code path may download or use PP-OCRv3/v4/v5 model sets. The required model directories are exactly `PP-OCRv6_medium_det`, `PP-OCRv6_medium_rec`, and `PP-LCNet_x1_0_textline_ori` (textline orientation is enabled by default in `OCRConfig`).
- The PaddleX model cache is `%PADDLE_PDX_CACHE_HOME%` when set, else `~/.paddlex`; models live under `official_models/`.
- The AI marker `.vira-ai-ok` is written **only** after the prepare-and-verify phase passes.
- `ai_warmup.py` keeps a one-line AVX probe so an unsupported CPU is reported as `avx_missing` instead of a native crash. No launcher-side AVX gating (owner decision: AVX is not a concern).
- Launcher UI copy stays English; studio copy stays Persian (studio changes are out of scope).
- No UAC prompt, no system-wide installation, no registry writes.
- Health JSON path: `%LOCALAPPDATA%\Vira\ocr-health.json`. Reason codes: `ok`, `not_installed`, `avx_missing`, `paddle_import_failed`, `models_missing`.
- Source mode and the desktop app run the **same** `backend/ai_warmup.py`; `install-ai.bat` invokes it with the venv Python.

## Review Focus

- **Interrupted model download:** the connection drops while PaddleX fetches the models → re-running must resume (PaddleX caches per model) and the error must name the models, not show a bare traceback. (Tasks 2, 3)
- **Legacy saved config:** an old install has `"ocr_version": "PP-OCRv3"` in `config.json` → Extract must still run PP-OCRv6 and must never fetch the v3 models. (Task 1)
- **`paddle` import crashes the warmup child:** the DLL failure kills only the child; the launcher must not write the AI marker and must show a specific engine error. (Task 3)
- **Repair after a failed install:** the marker from an earlier "success" still exists → pressing Retry must re-run the pipeline (`force`) instead of returning immediately. (Task 4)
- **CPU without AVX:** the warmup child must report `avx_missing` before importing paddle, so the user gets a sentence instead of a crash. (Task 2)

---

### Task 1: PP-OCRv6 is the only OCR model

**Files:**
- Modify: `backend/studio_engine/config.json:7`
- Modify: `backend/studio_engine/comic_translator/config.py:205`
- Modify: `backend/studio/services.py:551-555`
- Modify: `backend/studio/views.py:227-232`
- Modify: `backend/studio/serializers.py:406-408`
- Modify: `frontend/app/projects/[id]/page.tsx:45-50,112,1279-1298`
- Modify: `frontend/lib/i18n.tsx:355`
- Test: `backend/studio/tests.py` (append a class)

**Interfaces:**
- Consumes: `comic_translator.config.load_config(path) -> AppConfig` (existing).
- Produces: `AppConfig.ocr.ocr_version` is always `"PP-OCRv6"` regardless of the JSON file or a legacy request parameter.

- [ ] **Step 1: Write the failing test**

Append to `backend/studio/tests.py` (add `import json`, `import os`, `import tempfile` to its imports):

```python
class OcrVersionNormalizationTests(SimpleTestCase):
    def test_legacy_ocr_version_in_config_is_ignored(self):
        from comic_translator.config import load_config

        with tempfile.NamedTemporaryFile(
            "w", suffix=".json", delete=False, encoding="utf-8"
        ) as f:
            json.dump({"ocr": {"ocr_version": "PP-OCRv3"}}, f)
            path = f.name
        try:
            self.assertEqual(load_config(path).ocr.ocr_version, "PP-OCRv6")
        finally:
            os.unlink(path)
```

- [ ] **Step 2: Run the test to verify it fails**

Run (workdir `backend`): `& ".venv\Scripts\python.exe" manage.py test studio.tests.OcrVersionNormalizationTests -v 1`
Expected: FAIL — `'PP-OCRv3' != 'PP-OCRv6'`.

- [ ] **Step 3: Normalize the config read**

In `backend/studio_engine/comic_translator/config.py`, replace line 205 with:

```python
            # PP-OCRv6 is the only supported model set. Ignore a legacy
            # saved value so an old install can never trigger a v3/v4/v5
            # model download during Extract.
            ocr_version="PP-OCRv6",
```

Also change `backend/studio_engine/config.json` line 7 to `"ocr_version": "PP-OCRv6",`.

- [ ] **Step 4: Drop the request-level override**

- `backend/studio/services.py`: delete the `ocr_version = params.get("ocr_version")` block (lines 551-555).
- `backend/studio/views.py`: remove `("ocr_version", "ocr_version")` from the tuple in `extract` (lines 227-232).
- `backend/studio/serializers.py`: keep the field but document it as legacy:

```python
    # Legacy clients may still send this; it is accepted and ignored.
    ocr_version = serializers.ChoiceField(
        choices=["PP-OCRv6", "PP-OCRv5", "PP-OCRv4", "PP-OCRv3"], required=False
    )
```

- [ ] **Step 5: Run the test to verify it passes**

Run (workdir `backend`): `& ".venv\Scripts\python.exe" manage.py test studio.tests.OcrVersionNormalizationTests -v 1`
Expected: PASS.

- [ ] **Step 6: Remove the OCR version picker from the workspace**

In `frontend/app/projects/[id]/page.tsx`:
- Delete the `OCR_VERSIONS` constant (lines 45-50) and the `ocrVersion` state (line 112).
- Replace the Extract `SplitButton` (lines 1279-1298) with a plain button (import `Btn` from `@/components/ui` in the existing import line):

```tsx
          <Btn
            variant="ghost"
            className="h-9"
            disabled={running}
            onClick={() =>
              void startAction(`/api/projects/${id}/extract/`, {
                pdf_type: project.pdf_type,
              }, true)
            }
          >
            <ScanText size={14} />
            {t("ws.extractPages")}
          </Btn>
```

- Remove the now-unused `"ws.ocrEngine"` entry from `frontend/lib/i18n.tsx` (line 355).

- [ ] **Step 7: Verify the frontend**

Run (workdir `frontend`): `npm run typecheck` then `npm run lint`
Expected: both exit 0.

- [ ] **Step 8: Commit**

```bash
git add backend/studio_engine/config.json backend/studio_engine/comic_translator/config.py backend/studio/services.py backend/studio/views.py backend/studio/serializers.py backend/studio/tests.py "frontend/app/projects/[id]/page.tsx" frontend/lib/i18n.tsx
git commit -m "feat(ocr): PP-OCRv6 is the only OCR model set"
```

---

### Task 2: `ai_warmup.py` prepares and verifies the PP-OCRv6 models

**Files:**
- Create: `backend/ai_warmup.py`
- Test: `backend/studio/tests_ai_warmup.py`

**Interfaces:**
- Consumes: nothing (Django-free, runs under the bundled Python too).
- Produces (stdout protocol parsed by Task 3):
  - `CHECK <name> OK`
  - `CHECK <name> FAIL <one-line detail>`
  - `RESULT OK`
  - `RESULT FAIL <reason_code> <one-line detail>`
  - Exit code 0 on success, 2 on failure.
  - Reason codes: `avx_missing`, `paddle_import_failed`, `models_missing`.
- Produces (importable helpers for tests): `avx_available() -> bool`, `paddlex_models_dir() -> Path`, `missing_model_files(models_dir: Path) -> list[str]`, `main() -> int`.

- [ ] **Step 1: Write the failing tests**

Create `backend/studio/tests_ai_warmup.py`:

```python
import io
import os
import tempfile
from contextlib import redirect_stdout
from pathlib import Path
from unittest import mock

from django.test import SimpleTestCase

import ai_warmup


class ModelFileTests(SimpleTestCase):
    def test_missing_model_files_lists_every_required_part(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            missing = ai_warmup.missing_model_files(root)
            self.assertEqual(len(missing), 6)  # 3 model dirs x 2 files
            for name in ai_warmup.REQUIRED_MODELS:
                (root / name).mkdir()
                (root / name / "inference.json").write_text("{}")
                (root / name / "inference.pdiparams").write_bytes(b"x")
            self.assertEqual(ai_warmup.missing_model_files(root), [])

    def test_empty_model_file_counts_as_missing(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            for name in ai_warmup.REQUIRED_MODELS:
                (root / name).mkdir()
                (root / name / "inference.json").write_text("{}")
                (root / name / "inference.pdiparams").write_bytes(b"")
            missing = ai_warmup.missing_model_files(root)
            self.assertEqual(len(missing), 3)

    def test_cache_dir_honors_paddle_pdx_cache_home(self):
        with mock.patch.dict(os.environ, {"PADDLE_PDX_CACHE_HOME": r"C:\cache"}):
            self.assertEqual(
                ai_warmup.paddlex_models_dir(), Path(r"C:\cache") / "official_models"
            )


class AvxAndMainTests(SimpleTestCase):
    def test_force_no_avx_env_disables_avx(self):
        with mock.patch.dict(os.environ, {"VIRA_FORCE_NO_AVX": "1"}):
            self.assertFalse(ai_warmup.avx_available())

    def test_main_reports_avx_missing_before_importing_paddle(self):
        out = io.StringIO()
        with mock.patch.dict(os.environ, {"VIRA_FORCE_NO_AVX": "1"}):
            with redirect_stdout(out):
                code = ai_warmup.main()
        self.assertEqual(code, 2)
        text = out.getvalue()
        self.assertIn("CHECK avx FAIL", text)
        self.assertIn("RESULT FAIL avx_missing", text)
```

- [ ] **Step 2: Run the tests to verify they fail**

Run (workdir `backend`): `& ".venv\Scripts\python.exe" manage.py test studio.tests_ai_warmup -v 1`
Expected: FAIL/ERROR — `ModuleNotFoundError: No module named 'ai_warmup'`.

- [ ] **Step 3: Implement `backend/ai_warmup.py`**

Structure (keep every heavy import inside a function so the module imports without paddle/numpy):

```python
"""Prepare and verify the PP-OCRv6 OCR model set (Install AI final phase).

Protocol (parsed by desktop/src-tauri/src/ai.rs):
    CHECK <name> OK|FAIL <detail>
    RESULT OK
    RESULT FAIL <reason_code> <detail>
Exit code 0 on success, 2 on failure.
"""

from __future__ import annotations

import ctypes
import os
import sys
from pathlib import Path

REQUIRED_MODELS = (
    "PP-OCRv6_medium_det",
    "PP-OCRv6_medium_rec",
    "PP-LCNet_x1_0_textline_ori",
)
REQUIRED_FILES = ("inference.json", "inference.pdiparams")


def _one_line(text: object, limit: int = 300) -> str:
    line = " | ".join(str(text).splitlines()).strip()
    return line if len(line) <= limit else line[: limit - 1] + "…"


def _check(name: str, ok: bool, detail: str = "") -> None:
    print(f"CHECK {name} {'OK' if ok else 'FAIL'} {_one_line(detail)}".rstrip(), flush=True)


def _result(code: str = "", detail: str = "") -> None:
    if code:
        print(f"RESULT FAIL {code} {_one_line(detail)}".rstrip(), flush=True)
    else:
        print("RESULT OK", flush=True)


def avx_available() -> bool:
    if os.environ.get("VIRA_FORCE_NO_AVX"):
        return False
    if sys.platform == "win32":
        # PF_AVX_INSTRUCTIONS_AVAILABLE = 39
        return bool(ctypes.windll.kernel32.IsProcessorFeaturePresent(39))
    return True


def paddlex_models_dir() -> Path:
    cache = os.environ.get("PADDLE_PDX_CACHE_HOME") or (Path.home() / ".paddlex")
    return Path(cache) / "official_models"


def missing_model_files(models_dir: Path) -> list[str]:
    missing: list[str] = []
    for name in REQUIRED_MODELS:
        for file in REQUIRED_FILES:
            path = models_dir / name / file
            if not path.is_file() or path.stat().st_size == 0:
                missing.append(f"{name}/{file}")
    return missing


def warm_up() -> None:
    import numpy as np
    from paddleocr import PaddleOCR

    ocr = PaddleOCR(
        lang="en",
        device="cpu",
        ocr_version="PP-OCRv6",
        use_doc_orientation_classify=False,
        use_doc_unwarping=False,
        use_textline_orientation=True,
        text_det_limit_side_len=960,
        text_det_limit_type="max",
        precision="fp16",
    )
    image = np.full((96, 320, 3), 255, dtype=np.uint8)
    image[30:60, 40:280] = 0
    list(ocr.predict(image))


def main() -> int:
    if not avx_available():
        _check("avx", False, "this CPU does not support AVX")
        _result("avx_missing", "PaddlePaddle requires a CPU with AVX support")
        return 2
    _check("avx", True)

    for module in ("paddle", "paddleocr", "onnxruntime"):
        try:
            __import__(module)
        except Exception as exc:  # noqa: BLE001 - any import failure is fatal
            _check(f"{module}_import", False, exc)
            _result("paddle_import_failed", f"{module}: {exc}")
            return 2
        _check(f"{module}_import", True)

    try:
        warm_up()
    except Exception as exc:  # noqa: BLE001
        _check("models", False, exc)
        _result("models_missing", f"{type(exc).__name__}: {exc}")
        return 2

    missing = missing_model_files(paddlex_models_dir())
    if missing:
        _check("models", False, ", ".join(missing))
        _result("models_missing", "missing: " + ", ".join(missing))
        return 2

    _check("models", True)
    _result()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
```

- [ ] **Step 4: Run the tests to verify they pass**

Run (workdir `backend`): `& ".venv\Scripts\python.exe" manage.py test studio.tests_ai_warmup -v 1`
Expected: PASS (5 tests).

- [ ] **Step 5: Run it for real on this machine**

Run (repo root): `& "backend\.venv\Scripts\python.exe" "backend\ai_warmup.py"`
Expected: `CHECK` lines for avx, paddle, paddleocr, onnxruntime, models, then `RESULT OK` (the models already exist in `~/.paddlex`).

- [ ] **Step 6: Commit**

```bash
git add backend/ai_warmup.py backend/studio/tests_ai_warmup.py
git commit -m "feat(ai): prepare and verify the PP-OCRv6 model set"
```

---

### Task 3: Launcher phase 3 — verify before writing the marker

**Files:**
- Modify: `desktop/src-tauri/src/ai.rs:63-203,288-509,645-701,795-885`
- Modify: `desktop/src-tauri/src/state.rs:43-69`
- Modify: `desktop/src-tauri/src/paths.rs:136-147`
- Modify: `desktop/src-tauri/ui/index.html:80-95,106-119`
- Test: `desktop/src-tauri/src/ai.rs` (new inline `#[cfg(test)]` module)

**Interfaces:**
- Consumes: the `ai_warmup.py` protocol from Task 2.
- Produces:
  - `enum WarmupOutcome { Ok, Failed { code: String, detail: String } }`
  - `fn parse_warmup(lines: &[String]) -> WarmupOutcome`
  - `fn classify_warmup(code: &str, detail: &str) -> Fail`
  - `fn write_health(status: &str, avx: bool, reason: Option<&str>, detail: Option<&str>)`
  - `fn phase3_prepare_and_verify(app: &AppHandle, state: &tauri::State<'_, Mutex<SharedState>>, py: &PathBuf, payload: &PathBuf, env: &[(String, String)]) -> Result<(), Fail>`
  - `AiProgress.step` now ranges 1..=4.

- [ ] **Step 1: Write the failing tests**

Append to `desktop/src-tauri/src/ai.rs`:

```rust
#[cfg(test)]
mod tests {
    use super::*;

    fn lines(raw: &[&str]) -> Vec<String> {
        raw.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn warmup_ok_is_ok() {
        assert_eq!(
            parse_warmup(&lines(&["CHECK avx OK", "CHECK models OK", "RESULT OK"])),
            WarmupOutcome::Ok
        );
    }

    #[test]
    fn warmup_failure_carries_the_reason_code() {
        assert_eq!(
            parse_warmup(&lines(&[
                "CHECK avx OK",
                "CHECK models FAIL download interrupted",
                "RESULT FAIL models_missing download interrupted",
            ])),
            WarmupOutcome::Failed {
                code: "models_missing".into(),
                detail: "download interrupted".into(),
            }
        );
    }

    #[test]
    fn warmup_without_result_falls_back_to_the_last_failing_check() {
        assert_eq!(
            parse_warmup(&lines(&["CHECK paddle_import FAIL DLL load failed"])),
            WarmupOutcome::Failed {
                code: "paddle_import_failed".into(),
                detail: "DLL load failed".into(),
            }
        );
    }

    #[test]
    fn every_reason_code_has_a_specific_headline() {
        assert_eq!(classify_warmup("avx_missing", "").0, "This CPU cannot run the OCR engine");
        assert_eq!(
            classify_warmup("paddle_import_failed", "DLL load failed").0,
            "The OCR engine could not start on this computer"
        );
        assert_eq!(
            classify_warmup("models_missing", "missing: PP-OCRv6_medium_rec/inference.pdiparams").0,
            "The PP-OCRv6 OCR models could not be prepared"
        );
        assert_eq!(classify_warmup("something_else", "boom").0, "AI verification failed");
    }
}
```

- [ ] **Step 2: Run the tests to verify they fail**

Run (workdir `desktop/src-tauri`): `cargo test ai::tests`
Expected: compile error — types/functions not defined.

- [ ] **Step 3: Implement parsing and classification**

Add to `desktop/src-tauri/src/ai.rs` (near the failure-classification section):

```rust
#[derive(Debug, Clone, PartialEq, Eq)]
enum WarmupOutcome {
    Ok,
    Failed { code: String, detail: String },
}

fn parse_warmup(lines: &[String]) -> WarmupOutcome {
    for line in lines {
        let Some(rest) = line.trim().strip_prefix("RESULT ") else { continue };
        if rest.trim() == "OK" {
            return WarmupOutcome::Ok;
        }
        if let Some(fail) = rest.trim().strip_prefix("FAIL ") {
            let mut parts = fail.splitn(2, char::is_whitespace);
            let code = parts.next().unwrap_or("unknown").to_string();
            let detail = parts.next().unwrap_or("").trim().to_string();
            return WarmupOutcome::Failed { code, detail };
        }
    }
    // The child died before printing RESULT (e.g. a native DLL crash):
    // fall back to the last failing CHECK line.
    for line in lines.iter().rev() {
        let Some(rest) = line.trim().strip_prefix("CHECK ") else { continue };
        let mut parts = rest.splitn(2, char::is_whitespace);
        let name = parts.next().unwrap_or("check");
        let tail = parts.next().unwrap_or("");
        if let Some(detail) = tail.strip_prefix("FAIL ") {
            return WarmupOutcome::Failed {
                code: format!("{name}_failed"),
                detail: detail.trim().to_string(),
            };
        }
    }
    WarmupOutcome::Failed {
        code: "unknown".into(),
        detail: lines.iter().rev().take(6).rev().cloned().collect::<Vec<_>>().join("\n"),
    }
}

fn classify_warmup(code: &str, detail: &str) -> Fail {
    let retry = "Press \"Retry install\" to try again.";
    match code {
        "avx_missing" | "avx_failed" => (
            "This CPU cannot run the OCR engine".into(),
            "PaddlePaddle requires a CPU with AVX support. Automatic text extraction cannot run on this computer.".into(),
        ),
        "paddle_import_failed" => (
            "The OCR engine could not start on this computer".into(),
            format!("{detail}\n\n{retry}"),
        ),
        "models_missing" | "models_failed" => (
            "The PP-OCRv6 OCR models could not be prepared".into(),
            format!("{detail}\n\n{retry}"),
        ),
        _ => ("AI verification failed".into(), format!("{detail}\n\n{retry}")),
    }
}
```

- [ ] **Step 4: Run the tests to verify they pass**

Run (workdir `desktop/src-tauri`): `cargo test ai::tests`
Expected: PASS (4 tests).

- [ ] **Step 5: Add the health file writer**

Make `humantime_now` in `desktop/src-tauri/src/paths.rs` public (`pub fn humantime_now()`), then add to `ai.rs`:

```rust
/// Persist the OCR health snapshot the studio and diagnostics read.
fn write_health(status: &str, avx: bool, reason: Option<&str>, detail: Option<&str>) {
    let path = crate::paths::vira_home_dir().join("ocr-health.json");
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let value = serde_json::json!({
        "status": status,
        "avx": avx,
        "engine": "PP-OCRv6",
        "reason": reason,
        "detail": detail,
        "ai_packages": "installed",
        "updated_at": crate::paths::humantime_now(),
    });
    let _ = std::fs::write(path, value.to_string());
}
```

- [ ] **Step 6: Implement the phase**

Add `fn phase3_prepare_and_verify(...)` with this behaviour:

```rust
fn phase3_prepare_and_verify(
    app: &AppHandle,
    state: &tauri::State<'_, Mutex<SharedState>>,
    py: &PathBuf,
    payload: &PathBuf,
    env: &[(String, String)],
) -> Result<(), Fail> {
    ai_update(app, |a| {
        a.step = 4;
        clear_file(a);
        a.comment = Some(
            "Preparing the PP-OCRv6 models and checking that the OCR engine starts…".into(),
        );
    });
    emit_ai(app, "Preparing PP-OCRv6 models…", Some(96));

    let script = payload.join("backend").join("ai_warmup.py");
    if !script.is_file() {
        return Err((
            "Installation setup problem".into(),
            "ai_warmup.py missing from the application payload.".into(),
        ));
    }
    let spec = proc::SpawnSpec {
        program: py.clone(),
        args: vec![script.to_string_lossy().into_owned()],
        cwd: payload.clone(),
        env: env.to_vec(),
        label: "ai-warmup".into(),
    };
    let run = run_proc(app, state, &spec, |app, line| {
        if line.contains("Creating model:") {
            ai_update(app, |a| {
                a.comment = Some("Downloading and verifying the PP-OCRv6 model set…".into());
            });
            emit_ai(app, line, Some(97));
        } else if line.starts_with("CHECK ") {
            emit_ai(app, line, Some(98));
        }
    })?;

    match parse_warmup(&run.lines) {
        WarmupOutcome::Ok if run.ok => {
            write_health("ok", true, None, None);
            ai_update(app, |a| {
                a.comment = Some("The OCR engine is verified and the PP-OCRv6 models are ready.".into());
            });
            emit_ai(app, "OCR engine verified", Some(99));
            Ok(())
        }
        WarmupOutcome::Failed { code, detail } => {
            write_health("error", code != "avx_missing", Some(&code), Some(&detail));
            Err(classify_warmup(&code, &detail))
        }
        WarmupOutcome::Ok => {
            write_health("error", true, Some("unknown"), Some("warmup exited with an error"));
            Err(classify_warmup("unknown", "The verification process exited with an error."))
        }
    }
}
```

- [ ] **Step 7: Wire it into `run_install` before the marker**

In `run_install`, after `phase2_offline_install(...)?` add `phase3_prepare_and_verify(app, &state, &py, &payload, &env)?;`.
Change phase 2's final event from `Some(99)` to `Some(95)` so phase 3 has progress room.
Update the `AiProgress.step` doc comment in `state.rs` from `1..=3` to `1..=4`.

- [ ] **Step 8: Add the fourth step chip to the launcher UI**

In `desktop/src-tauri/ui/index.html`, inside `#ai-steps`:

```html
          <li data-step="4"><span class="ai-num">4</span><span>Prepare &amp; verify</span></li>
```

`app.js` already renders any number of `li[data-step]` generically. Also append one sentence to `#ai-desc`: `The PP-OCRv6 text-extraction models are prepared automatically during this install.`

- [ ] **Step 9: Run all Rust tests**

Run (workdir `desktop/src-tauri`): `cargo test`
Expected: PASS (existing runtime tests + the new ai tests).

- [ ] **Step 10: Manual end-to-end check**

Delete `%USERPROFILE%\.paddlex\official_models\PP-OCRv6_medium_rec`, run the launcher, press Install AI, and confirm: step 4 appears, the recognition model is re-downloaded, `RESULT OK` is verified, `.vira-ai-ok` exists in `%LOCALAPPDATA%\Vira\site-packages`, and `%LOCALAPPDATA%\Vira\ocr-health.json` contains `"status": "ok"`.

- [ ] **Step 11: Commit**

```bash
git add desktop/src-tauri/src/ai.rs desktop/src-tauri/src/state.rs desktop/src-tauri/src/paths.rs desktop/src-tauri/ui/index.html
git commit -m "feat(launcher): verify PP-OCRv6 models before marking AI installed"
```

---

### Task 4: Force repair mode

**Files:**
- Modify: `desktop/src-tauri/src/ai.rs:47-69,90-110,175-182`
- Modify: `desktop/src-tauri/src/commands.rs:32-35`
- Modify: `desktop/src-tauri/ui/app.js:190-195,310-333`
- Test: `desktop/src-tauri/src/ai.rs` (extend the Task 3 test module)

**Interfaces:**
- Consumes: `phase3_prepare_and_verify` from Task 3.
- Produces:
  - `pub fn install_async(app: AppHandle, force: bool)`
  - `fn run_install(app: &AppHandle, force: bool) -> Result<(), Fail>`
  - `fn skip_install(installed: bool, force: bool) -> bool`
  - Tauri command `install_ai(app, force: Option<bool>)`.

- [ ] **Step 1: Write the failing tests**

Add to the `ai.rs` test module:

```rust
    #[test]
    fn installed_without_force_is_a_no_op() {
        assert!(skip_install(true, false));
    }

    #[test]
    fn force_repairs_even_when_marked_installed() {
        // The bug: a marker from an earlier "success" made Retry do nothing.
        assert!(!skip_install(true, true));
        assert!(!skip_install(false, false));
    }
```

- [ ] **Step 2: Run the tests to verify they fail**

Run (workdir `desktop/src-tauri`): `cargo test ai::tests`
Expected: compile error — `cannot find function skip_install`.

- [ ] **Step 3: Implement force**

- Add `fn skip_install(installed: bool, force: bool) -> bool { installed && !force }`.
- `install_async(app: AppHandle, force: bool)` passes `force` to `run_install`.
- In `run_install`, replace the installed check with `if skip_install(*guard.ai_state.lock().unwrap() == AiState::Installed, force) { return Ok(()); }`.
- After `site_packages` is resolved and before `phase0_fetch`, add:

```rust
    if force {
        let _ = std::fs::remove_file(sp.join(MARKER_AI));
        append_log_line("AI repair requested — marker cleared");
    }
```

- [ ] **Step 4: Expose `force` on the command**

`commands.rs`:

```rust
#[tauri::command]
pub fn install_ai(app: tauri::AppHandle, force: Option<bool>) {
    ai::install_async(app, force.unwrap_or(false));
}
```

- [ ] **Step 5: Run the tests**

Run (workdir `desktop/src-tauri`): `cargo test ai::tests`
Expected: PASS.

- [ ] **Step 6: Wire the launcher button**

In `desktop/src-tauri/ui/app.js`:

```js
  els.installAi.addEventListener("click", () => {
    els.installAi.disabled = true;
    els.installAi.textContent = "Installing…";
    clearError();
    // force: a failed install may still have a marker from an earlier run;
    // without force the command would no-op instead of repairing.
    invoke("install_ai", { force: true }).catch((e) => {
      setAiState("not_installed");
      setError("Install AI could not start", String(e));
    });
  });
```

- [ ] **Step 7: Manual repair check**

With a valid install present, rename `libpaddle.pyd` in site-packages, press Install AI in the launcher, and confirm it does **not** immediately say "installed": it runs the phases, fails in phase 4 with `The OCR engine could not start on this computer`, and writes `"status": "error"` with `"reason": "paddle_import_failed"` to `ocr-health.json`. Restore the file, press Retry, and confirm success.

- [ ] **Step 8: Commit**

```bash
git add desktop/src-tauri/src/ai.rs desktop/src-tauri/src/commands.rs desktop/src-tauri/ui/app.js
git commit -m "feat(launcher): add force repair mode to Install AI"
```

---

### Task 5: Source-mode installer prepares the same models

**Files:**
- Modify: `install-ai.bat:23-36`

**Interfaces:**
- Consumes: `backend/ai_warmup.py` from Task 2.
- Produces: `install-ai.bat` exits non-zero with a readable message when preparation or verification fails.

- [ ] **Step 1: Extend the batch file**

After the successful `pip install` block and before the `[OK]` message:

```bat
echo.
echo Preparing the PP-OCRv6 OCR models and verifying the engine...
"backend\.venv\Scripts\python.exe" "backend\ai_warmup.py"
if errorlevel 1 (
    echo.
    echo [X] The OCR engine could not be prepared.
    echo Review the CHECK lines above, fix the problem, then run install-ai.bat again.
    echo Already-downloaded models and packages are kept.
    pause
    exit /b 1
)
```

Also change the header line `This installs PaddleOCR, PaddlePaddle and ONNX Runtime (LaMa inpainting).` to mention `and prepares the PP-OCRv6 OCR models.`

- [ ] **Step 2: Manual verification**

Run `install-ai.bat` from the repo root.
Expected: pip lines, then `CHECK avx OK` … `CHECK models OK`, `RESULT OK`, and `[OK] Optional AI dependencies installed.`
Then rename `backend\.venv\Lib\site-packages\paddle\base\libpaddle.pyd` and run it again.
Expected: `[X] The OCR engine could not be prepared.` and exit code 1 (not a success message).

- [ ] **Step 3: Commit**

```bash
git add install-ai.bat
git commit -m "feat(installer): prepare PP-OCRv6 models in install-ai.bat"
```

---

## Self-review notes

- **Spec coverage:** §6.3 prepare-and-verify phase, failure reporting, health JSON, repair mode → Tasks 2, 3, 4; §6.7 PP-OCRv6 only → Task 1. Source-mode parity for the two user requirements → Task 5. Launcher AVX gating is explicitly dropped by owner decision; the warmup AVX probe remains as an error report. The remaining design sections are out of scope (see Spec line above).
- **Review Focus tests:** interrupted download → Task 2 `missing_model_files...` + Task 3 `warmup_failure_carries_the_reason_code`; legacy config → Task 1 test; engine import crash → Task 3 `warmup_without_result_falls_back_to_the_last_failing_check` + `every_reason_code_has_a_specific_headline`; repair → Task 4 `force_repairs_even_when_marked_installed`; AVX → Task 2 `test_main_reports_avx_missing_before_importing_paddle`.
- **Type consistency:** `WarmupOutcome`/`parse_warmup`/`classify_warmup` defined in Task 3 and used only there; `skip_install` defined and used in Task 4; `missing_model_files`/`REQUIRED_MODELS` defined in Task 2 and used by its tests.
