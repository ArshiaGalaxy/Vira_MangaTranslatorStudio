# OCR Health, Safe Extract, Backend Supervision → desktop 1.0.4

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** every OCR failure becomes a specific, actionable message instead of a
bare `500`; the launcher proves the engine at startup; the studio shows a
Persian banner with a working Fix button; a dead Django process is restarted
instead of killing the session; everything ships as **desktop 1.0.4**.

**Architecture:** one Django-free probe script (`backend/ocr_health.py`) is the
single source of check logic. The launcher runs it at startup and writes
`%LOCALAPPDATA%\Vira\ocr-health.json`; the backend reads that file (re-running
the same script in a child process only when the cache is stale) and serves it
at `GET /api/ocr-health`; `extract`/`reocr` preflight on it and return a Persian
`400` instead of starting a job; the studio polls it into a warning banner. The
launcher additionally supervises the Django child with a bounded restart budget.

**Spec:** `docs/superpowers/specs/2026-12-06-ocr-health-and-safe-extract-design.md`
(§6.1, §6.4, §6.5, §6.6, §6.8, §9). §6.3 and §6.7 already shipped (see
`git log`).

**Superseded by owner decision (do NOT implement):**
- **§6.2 AVX gating** — commit `8fd136e` *"fix(ai): do not gate install on AVX
  (paddle runs without it)"* removed the AVX probe from `ai_warmup.py` and its
  tests. So: no `AiSupport`/`ai_support` snapshot field, no disabled Install AI
  button, no `avx_missing` failure path. `ocr_health.py` still records the
  `avx` boolean as **information only** (keeps the JSON schema that
  `ai.rs::write_health` already writes) and never fails on it. The
  `avx_missing` row in the Persian banner table stays as a defensive mapping
  for a stale health file, never produced by the new probe.

**Already shipped before this plan (do not redo):** phase-3 warmup + force
repair + health JSON (`ai.rs`), PP-OCRv6-only (`6.7`), `--upgrade` on both pip
`--target` installs.

**Out of scope:** the workspace page-list modal / single-scroll UI task; the
owner's uncommitted `ai_fetch.py` / wheel-bundle WIP.

## Conventions

- Work in the current worktree on `master`. Do **not** commit the owner's WIP
  files: `desktop/scripts/ai_fetch.py`, `desktop/scripts/test_ai_fetch.py`,
  `desktop/src-tauri/src/ai.rs`, `desktop/src-tauri/src/runtime.rs`,
  `desktop/src-tauri/ui/index.html`, `desktop/src-tauri/ui/style.css`,
  `backend/requirements-ai-bundle.txt`, `desktop/scripts/make-ai-bundle.ps1`,
  `desktop/scripts/reset-ai-marker.bat` (except where a task below explicitly
  edits `index.html` — keep the owner's existing changes intact and commit only
  if the owner says so; prefer leaving those two UI files uncommitted).
- Python tests: workdir `backend`, run
  `& ".venv\Scripts\python.exe" manage.py test <label> -v 1`.
- Rust tests: workdir `desktop\src-tauri`, run `cargo test`.
- Frontend: workdir `frontend`, `npm run typecheck` then `npm run lint`.
- Each task ends with a commit; one task = one commit.

---

## Part I — Bundled C++ runtime (spec §6.1)

**Why (measured, 2026-12-06, on the installed payload):** `objdump -p` over all
417 `.dll`/`.pyd` files in `%LOCALAPPDATA%\Vira\site-packages` shows the
extension modules depend on five Microsoft runtime DLLs that the embeddable
Python distribution does **not** ship:

| dependency | required by |
|---|---|
| `msvcp140.dll` | `onnxruntime\capi\onnxruntime.dll`, `functorch\_C*.pyd` |
| `msvcp140_1.dll` | `onnxruntime\capi\onnxruntime.dll` |
| `vcruntime140.dll` | `onnxruntime.dll`, `aiohttp\_websocket\mask*.pyd` |
| `vcruntime140_1.dll` | `onnxruntime.dll`, `functorch\_C*.pyd` |
| `vcomp140.dll` | `paddle\libs\mkldnn.dll` (OpenMP) |

`api-ms-win-crt-*.dll` (UCRT) are part of Windows 10/11 and are not shipped.
`api-ms-win-core-path-l1-1-0.dll` is only needed on Windows 7 (unsupported).

### Task 1: check the runtime DLLs into the repo

**Files:**
- Create: `backend/_vcruntime/{msvcp140,msvcp140_1,vcruntime140,vcruntime140_1,vcomp140}.dll`
- Create: `backend/_vcruntime/README.md`
- Create: `THIRD-PARTY-NOTICES.md` (repo root)

- [ ] **Step 1: copy the five DLLs (x64, unmodified) from the build machine's System32**

```powershell
$dst = "backend\_vcruntime"; New-Item -ItemType Directory -Force -Path $dst | Out-Null
foreach ($n in @("msvcp140.dll","msvcp140_1.dll","vcruntime140.dll","vcruntime140_1.dll","vcomp140.dll")) {
  Copy-Item "$env:WINDIR\System32\$n" "$dst\$n" -Force
}
```

Expected sizes on this machine (VC++ redist **14.51.36247.0**): 643512, 35768,
178616, 50112, 212920 bytes. Verify each file is a 64-bit PE before committing:

```powershell
Get-ChildItem backend\_vcruntime\*.dll | ForEach-Object {
  $b = [System.IO.File]::ReadAllBytes($_.FullName)
  $pe = [BitConverter]::ToInt32($b, 0x3C); $machine = [BitConverter]::ToUInt16($b, $pe + 4)
  "{0}: machine=0x{1:X4} (0x8664 = x64) size={2}" -f $_.Name, $machine, $b.Length
}
```

- [ ] **Step 2: write `backend/_vcruntime/README.md`**

Document: what each DLL is, where they came from (`C:\Windows\System32`, VC++
Redistributable 14.51.36247.0, x64, unmodified), why each one is needed (the
table above), how to refresh them after a redist update (re-copy, re-run the
objdump probe over `site-packages`), and that `build-app.ps1` copies them into
`payload/runtimes/python` while `start.bat` copies them into `backend\.venv\Scripts`.

- [ ] **Step 3: create `THIRD-PARTY-NOTICES.md` at the repo root**

Short notice: *Microsoft Visual C++ Redistributable runtime libraries
(`msvcp140.dll`, `msvcp140_1.dll`, `vcruntime140.dll`, `vcruntime140_1.dll`,
`vcomp140.dll`) — © Microsoft Corporation, redistributed unmodified under the
Microsoft Visual Studio license terms for redistributable files.* List the file
versions. No other third-party code is covered by this file.

- [ ] **Step 4: commit**

```bash
git add backend/_vcruntime THIRD-PARTY-NOTICES.md
git commit -m "feat(payload): bundle the Microsoft C++ runtime DLLs paddle/onnxruntime need"
```

### Task 2: `build-app.ps1` copies them into the payload and asserts the list

**Files:**
- Edit: `desktop/scripts/build-app.ps1`

- [ ] **Step 1: stop staging `_vcruntime` into `payload\backend`**

At `desktop/scripts/build-app.ps1:80-84` the backend source is staged with an
exclusion list (`-notin @(".venv", "media", ...)`). Add `"_vcruntime"` to that
array — the DLLs belong beside `python.exe`, not inside `payload\backend`
(~1.4 MB duplicated).

- [ ] **Step 2: copy + assert right after the Python expand**

Immediately after the `if (-not (Test-Path "$payload\runtimes\python\python310._pth"))`
assert (line ~140), add:

```powershell
    # Microsoft C++ runtime (see backend/_vcruntime/README.md): paddle's
    # mkldnn needs vcomp140, onnxruntime needs msvcp140(+_1); the embeddable
    # zip ships only vcruntime140(_1).
    Stage "Payload: Microsoft C++ runtime DLLs"
    $vcrt = Join-Path $root "backend\_vcruntime"
    foreach ($n in @("msvcp140.dll","msvcp140_1.dll","vcruntime140.dll","vcruntime140_1.dll","vcomp140.dll")) {
        $src = Join-Path $vcrt $n
        if (-not (Test-Path $src)) { throw "backend\_vcruntime\$n missing — see backend\_vcruntime\README.md" }
        Copy-Item $src (Join-Path "$payload\runtimes\python" $n) -Force
    }
    foreach ($n in @("msvcp140.dll","msvcp140_1.dll","vcruntime140.dll","vcruntime140_1.dll","vcomp140.dll")) {
        if (-not (Test-Path "$payload\runtimes\python\$n")) { throw "payload runtime DLL $n did not land" }
    }
```

- [ ] **Step 3: verify the script parses and the copy block runs**

```powershell
powershell -NoProfile -Command "$null = [System.Management.Automation.PSParser]::Tokenize((Get-Content -Raw desktop\scripts\build-app.ps1), [ref]$null); 'parse-ok'"
```
Full payload verification happens in Part VI (clean build). Do **not** run a
full build now.

- [ ] **Step 4: commit**

```bash
git add desktop/scripts/build-app.ps1
git commit -m "feat(build): stage the C++ runtime DLLs beside the bundled python.exe"
```

### Task 3: `start.bat` copies them into the source-mode venv

**Files:**
- Edit: `start.bat`

- [ ] **Step 1: add one copy block**

Spec §6.1: *"copied by `start.bat` on bootstrap **if missing** (one
`if not exist … copy` block; no other `start.bat` change)"*. Insert after the
venv is known to exist and before `call :retry_core_requirements` (after line
96, `set "VENV_PY=..."`):

```bat
REM Microsoft C++ runtime for paddle/onnxruntime (see backend\_vcruntime\README.md)
if not exist "%~dp0backend\.venv\Scripts\vcomp140.dll" (
    copy /y "%~dp0backend\_vcruntime\*.dll" "%~dp0backend\.venv\Scripts\" >nul
)
```

- [ ] **Step 2: verify by running it**

```powershell
cmd /c start.bat   # let it reach the "Preparing Django backend" stage, then Ctrl+C
Test-Path backend\.venv\Scripts\vcomp140.dll   # must be True afterwards
```
(If the venv already has the DLLs the block is skipped — delete one to test.)

- [ ] **Step 3: commit**

```bash
git add start.bat
git commit -m "feat(source): copy the C++ runtime DLLs into the venv on bootstrap"
```

---

## Part II — the probe script + the launcher checklist step (spec §6.4)

### Task 4: `backend/ocr_health.py` — single source of checks (TDD)

**Files:**
- Create: `backend/ocr_health.py`
- Test: `backend/studio/tests_ocr_health.py`

**Interfaces:**
- Django-free (stdlib only at import time; imports `ai_warmup` for the model
  file list — `backend/ai_warmup.py` already imports nothing heavy at module
  level, so this stays importable without paddle).
- `health_file_path(env=os.environ) -> Path | None` — `VIRA_HEALTH_OUT` if set,
  else `%LOCALAPPDATA%\Vira\ocr-health.json`, else `None`.
- `check(env=os.environ) -> dict` — pure check logic, no file I/O.
- `main(argv) -> int` — computes `check()`, writes the health file, prints one
  JSON line when `--json` is given, returns `0` (status `ok`) or `2`.
- Reason codes (shared by launcher/backend/frontend — spec §6.5 table, minus
  the superseded `avx_missing` production path): `ok`, `not_installed`,
  `paddle_import_failed`, `models_missing`, `python_runtime_missing`.
- Health JSON schema — **exactly the shape `ai.rs::write_health` already
  writes** (`desktop/src-tauri/src/ai.rs:961-976`):

```json
{ "status": "ok" | "error", "avx": true, "engine": "PP-OCRv6",
  "reason": "ok" | null, "detail": null | "<one line>",
  "ai_packages": "installed" | "not_installed",
  "updated_at": "2026-12-06T13:38:00Z" }
```
For `status:"error"`, `reason` is one of the non-`ok` codes above and `detail`
is a single line (use the `" | ".join(text.splitlines())` + 300-char truncation
pattern already used by `ai_warmup._one_line`).
- **Test hook (documented in the module docstring):**
  `VIRA_HEALTH_FORCE = ok | not_installed | paddle_import_failed | models_missing`
  short-circuits `check()` to that reason — this is how the CLI is tested under
  forced conditions (spec §8) without breaking a real install.
- Fast path: when the health file exists, is **younger than 24 h**, and its
  `ai_packages` field still matches whether the AI marker
  (`%LOCALAPPDATA%\Vira\site-packages\.vira-ai-ok`) exists, `main()` prints
  that file unchanged and exits — so a healthy launch costs no paddle import.

- [ ] **Step 1: write the failing tests**

Create `backend/studio/tests_ocr_health.py`:

```python
import json
import os
import subprocess
import sys
import tempfile
from pathlib import Path
from unittest import mock

from django.test import SimpleTestCase

import ocr_health

CODES = ("ok", "not_installed", "paddle_import_failed", "models_missing",
         "python_runtime_missing")


class CheckTests(SimpleTestCase):
    def test_force_hook_sets_every_reason_code(self):
        for code in ("not_installed", "paddle_import_failed", "models_missing"):
            with mock.patch.dict(os.environ, {"VIRA_HEALTH_FORCE": code}):
                h = ocr_health.check()
            self.assertEqual(h["status"], "error")
            self.assertEqual(h["reason"], code)

    def test_force_ok_reports_ok(self):
        with mock.patch.dict(os.environ, {"VIRA_HEALTH_FORCE": "ok"}):
            h = ocr_health.check()
        self.assertEqual(h["status"], "ok")
        self.assertEqual(h["reason"], "ok")
        self.assertEqual(h["engine"], "PP-OCRv6")
        self.assertIn(h["ai_packages"], ("installed", "not_installed"))

    def test_real_environment_returns_a_known_reason_and_valid_schema(self):
        h = ocr_health.check()
        self.assertIn(h["reason"], CODES)
        self.assertIn(h["status"], ("ok", "error"))
        self.assertIsInstance(h["avx"], bool)
        self.assertRegex(h["updated_at"], r"^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}Z$")

    def test_error_carries_a_single_line_detail(self):
        with mock.patch.dict(os.environ, {"VIRA_HEALTH_FORCE": "paddle_import_failed"}):
            h = ocr_health.check()
        self.assertTrue(h["detail"])
        self.assertNotIn("\n", h["detail"])


class PathAndMainTests(SimpleTestCase):
    def test_health_file_path_honours_the_override(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = str(Path(tmp) / "h.json")
            with mock.patch.dict(os.environ, {"VIRA_HEALTH_OUT": out}):
                self.assertEqual(ocr_health.health_file_path(), Path(out))

    def test_main_prints_one_json_line_and_writes_the_file(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = str(Path(tmp) / "h.json")
            env = dict(os.environ, VIRA_HEALTH_OUT=out, VIRA_HEALTH_FORCE="models_missing")
            p = subprocess.run(
                [sys.executable, str(Path(ocr_health.__file__)), "--json"],
                capture_output=True, text=True, env=env, timeout=60,
            )
            self.assertEqual(p.returncode, 2, p.stderr)
            lines = [l for l in p.stdout.splitlines() if l.strip()]
            self.assertEqual(len(lines), 1)
            self.assertEqual(json.loads(lines[0])["reason"], "models_missing")
            self.assertEqual(json.loads(Path(out).read_text(encoding="utf-8"))["reason"],
                             "models_missing")

    def test_main_exits_zero_when_healthy(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = str(Path(tmp) / "h.json")
            env = dict(os.environ, VIRA_HEALTH_OUT=out, VIRA_HEALTH_FORCE="ok")
            p = subprocess.run(
                [sys.executable, str(Path(ocr_health.__file__)), "--json"],
                capture_output=True, text=True, env=env, timeout=60,
            )
            self.assertEqual(p.returncode, 0, p.stderr)
            self.assertEqual(json.loads(p.stdout.strip())["status"], "ok")
```

Run: `& ".venv\Scripts\python.exe" manage.py test studio.tests_ocr_health -v 1`
Expected: FAIL (`ModuleNotFoundError: ocr_health`).

- [ ] **Step 2: implement `backend/ocr_health.py`**

```python
"""OCR engine health probe — the single source of OCR checks (spec 6.4/6.5).

Django-free on purpose: the launcher runs it in a child process during the
bootstrap checklist, the backend runs it in a child process when its cached
health is stale, and a native paddle crash must not take either down.

Protocol:
    python ocr_health.py --json     -> one JSON line on stdout, always writes
                                       the health file, exit 0 = healthy / 2 = not.
    The health file path is `%LOCALAPPDATA%\\Vira\\ocr-health.json` (override
    with VIRA_HEALTH_OUT) — the exact file `ai.rs::write_health` writes after
    Install AI, so both writers share one schema.

Test hook: VIRA_HEALTH_FORCE = ok | not_installed | paddle_import_failed |
models_missing short-circuits check() so the CLI can be tested under forced
conditions (spec section 8) without damaging a real install.

Note: AVX is recorded as information only — the owner removed AVX gating in
commit 8fd136e ("paddle runs without it"); it never fails a check here.
"""
from __future__ import annotations

import ctypes
import importlib.util
import json
import os
import sys
from datetime import datetime, timezone
from pathlib import Path

from ai_warmup import missing_model_files, paddlex_models_dir

FRESH_SECONDS = 24 * 3600
REASON_OK = "ok"


def _one_line(text: object, limit: int = 300) -> str:
    line = " | ".join(str(text).splitlines()).strip()
    return line if len(line) <= limit else line[: limit - 1] + "…"


def avx_present() -> bool:
    """Informational only (see module docstring) — never gates a check."""
    if sys.platform == "win32":
        try:
            return bool(ctypes.windll.kernel32.IsProcessorFeaturePresent(39))
        except Exception:  # noqa: BLE001
            return True
    return True


def health_file_path(env: dict | None = None) -> Path | None:
    env = os.environ if env is None else env
    override = env.get("VIRA_HEALTH_OUT")
    if override:
        return Path(override)
    local = env.get("LOCALAPPDATA")
    return Path(local) / "Vira" / "ocr-health.json" if local else None


def marker_path(env: dict | None = None) -> Path | None:
    local = (os.environ if env is None else env).get("LOCALAPPDATA")
    return Path(local) / "Vira" / "site-packages" / ".vira-ai-ok" if local else None


def _result(status: str, reason: str, detail: str = "", env: dict | None = None) -> dict:
    installed = "not_installed" if reason == "not_installed" else "installed"
    return {
        "status": status,
        "avx": avx_present(),
        "engine": "PP-OCRv6",
        "reason": reason,
        "detail": detail or None,
        "ai_packages": installed,
        "updated_at": datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
    }


def check(env: dict | None = None) -> dict:
    env = os.environ if env is None else env
    forced = (env.get("VIRA_HEALTH_FORCE") or "").strip().lower()
    if forced == "ok":
        return _result("ok", "ok", "", env)
    if forced in ("not_installed", "paddle_import_failed", "models_missing"):
        detail = {"not_installed": "",
                  "paddle_import_failed": "forced by VIRA_HEALTH_FORCE",
                  "models_missing": "forced by VIRA_HEALTH_FORCE"}[forced]
        return _result("error", forced, detail, env)

    if importlib.util.find_spec("paddle") is None:
        return _result("error", "not_installed", "", env)

    for module in ("paddle", "paddleocr", "onnxruntime"):
        try:
            __import__(module)
        except Exception as exc:  # noqa: BLE001 - any import failure is fatal
            return _result("error", "paddle_import_failed", f"{module}: {_one_line(exc)}", env)

    missing = missing_model_files(paddlex_models_dir())
    if missing:
        return _result("error", "models_missing", "missing: " + ", ".join(missing), env)
    return _result("ok", "ok", "", env)


def is_fresh(data: dict, now: datetime | None = None, env: dict | None = None) -> bool:
    """Fast path: a recent file whose AI-package state still matches the marker."""
    env = os.environ if env is None else env
    try:
        ts = datetime.strptime(data["updated_at"], "%Y-%m-%dT%H:%M:%SZ") \
            .replace(tzinfo=timezone.utc)
    except (KeyError, TypeError, ValueError):
        return False
    now = now or datetime.now(timezone.utc)
    if (now - ts).total_seconds() > FRESH_SECONDS:
        return False
    marker = marker_path(env)
    if marker is None:
        return True
    says_installed = data.get("ai_packages") == "installed"
    return says_installed == marker.is_file()


def main(argv: list[str] | None = None) -> int:
    argv = sys.argv[1:] if argv is None else argv
    for stream in (sys.stdout, sys.stderr):
        try:
            stream.reconfigure(encoding="utf-8", errors="replace")
        except (AttributeError, OSError):
            pass

    path = health_file_path()
    if "--fast" in argv and path is not None and path.is_file():
        try:
            cached = json.loads(path.read_text(encoding="utf-8"))
        except (OSError, ValueError):
            cached = None
        if cached and is_fresh(cached):
            if "--json" in argv:
                print(json.dumps(cached, ensure_ascii=False), flush=True)
            return 0 if cached.get("status") == "ok" else 2

    data = check()
    if path is not None:
        try:
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(json.dumps(data, ensure_ascii=False), encoding="utf-8")
        except OSError:
            pass
    if "--json" in argv:
        print(json.dumps(data, ensure_ascii=False), flush=True)
    return 0 if data["status"] == "ok" else 2


if __name__ == "__main__":
    raise SystemExit(main())
```

- [ ] **Step 3: run the tests**

Run: `& ".venv\Scripts\python.exe" manage.py test studio.tests_ocr_health -v 1`
Expected: PASS (5 tests).

- [ ] **Step 4: run it by hand against the real install**

```powershell
backend\.venv\Scripts\python.exe backend\ocr_health.py --json
# and through the bundled interpreter, exactly as the launcher will:
& "$env:LOCALAPPDATA\Vira\payload\runtimes\python\python.exe" ocr_health.py --json
```
Expected: one JSON line, `reason` = `ok` (paddle is installed on this machine)
or `not_installed`; exit code matches; the file under
`%LOCALAPPDATA%\Vira\ocr-health.json` is rewritten.

- [ ] **Step 5: commit**

```bash
git add backend/ocr_health.py backend/studio/tests_ocr_health.py
git commit -m "feat(backend): Django-free OCR health probe with a shared JSON schema"
```

### Task 5: `proc::run_oneshot_timeout` — a bounded child-process runner (TDD)

**Files:**
- Edit: `desktop/src-tauri/src/proc.rs`

**Interfaces:**
- `pub fn run_oneshot_timeout(program: &Path, args: &[&str], cwd: &Path,
  env: &[(String, String)], label: &str, timeout_secs: u64)
  -> std::io::Result<Option<std::process::Output>>`
- `Ok(None)` = timed out; the child was killed and reaped. `Ok(Some(out))` =
  finished within the budget. Stdout/stderr are drained on reader threads so a
  chatty child can never fill a pipe and deadlock (the reason this is not just
  `run_oneshot` + a timer).

- [ ] **Step 1: write the failing test**

Append to the existing `mod tests` in `desktop/src-tauri/src/proc.rs`:

```rust
    #[test]
    fn oneshot_timeout_kills_and_reports_none() {
        let start = std::time::Instant::now();
        let out = run_oneshot_timeout(
            std::path::Path::new("cmd"),
            &["/c", "ping -n 30 127.0.0.1 >nul"],
            std::path::Path::new("."),
            &[],
            "timeout-test",
            2,
        )
        .expect("spawn must work");
        assert!(out.is_none(), "a 30s child must be reported as timed out");
        assert!(start.elapsed().as_secs() < 10, "the child must be killed promptly");
    }

    #[test]
    fn oneshot_timeout_returns_output_for_a_fast_child() {
        let out = run_oneshot_timeout(
            std::path::Path::new("cmd"),
            &["/c", "echo hello"],
            std::path::Path::new("."),
            &[],
            "fast-test",
            30,
        )
        .expect("spawn must work")
        .expect("a fast child must not time out");
        assert!(out.status.success());
        assert!(String::from_utf8_lossy(&out.stdout).contains("hello"));
    }
```

Run: `cargo test` (workdir `desktop\src-tauri`) → Expected: FAIL (no such fn).

- [ ] **Step 2: implement it in `desktop/src-tauri/src/proc.rs`**

Place it right after `run_oneshot` (line ~229). Signature and body as
specified above: build the same `Command` as `run_oneshot` (piped stdio,
`CREATE_NO_WINDOW`), `spawn()`, move two reader threads onto the pipes into
`Arc<Mutex<Vec<u8>>>`, then poll `child.try_wait()` every 200 ms until the
deadline; on timeout `child.kill()` + `child.wait()` and return `Ok(None)`;
otherwise join the readers, rebuild `std::process::Output { status, stdout,
stderr }` and return `Ok(Some(out))`. Reuse the existing `drain_lines`-style
reading already in this file (it must tolerate non-UTF-8: build the `Output`
from raw bytes with `String::from_utf8_lossy` at the call site, so keep the
collectors as `Vec<u8>`).

- [ ] **Step 3: run the tests**

Run: `cargo test` → Expected: all PASS (existing 36 + 2 new).

- [ ] **Step 4: commit**

```bash
git add desktop/src-tauri/src/proc.rs
git commit -m "feat(launcher): bounded one-shot child runner for the health probe"
```

### Task 6: launcher runs the probe during the bootstrap checklist

**Files:**
- Create: `desktop/src-tauri/src/ocr.rs`
- Edit: `desktop/src-tauri/src/main.rs` (add `mod ocr;` next to `mod jobobj;`, line ~13)
- Edit: `desktop/src-tauri/src/state.rs` (new `Stage` variant + `Event.reason`)
- Edit: `desktop/src-tauri/src/setup.rs` (the new step)
- Edit: `desktop/src-tauri/ui/index.html`, `desktop/src-tauri/ui/app.js`

**Interfaces:**
- `state.rs` — `Stage` (lines 10-26): add `OcrHealth,` after `PythonEnv` (it
  serializes as `ocr_health`). `Event` (lines 105-119): add
  `#[serde(skip_serializing_if = "Option::is_none")] pub reason: Option<String>,`
  initialize to `None` in `Event::new` (lines 121-132) and add a builder
  `pub fn reason(mut self, r: impl Into<String>) -> Self`. `reason` is a
  **stage-neutral** payload field: `SharedState::emit` never reads it, so a
  health verdict cannot mutate `Snapshot.stage` or set `failed`.
- `ocr.rs`:

```rust
/// One verdict from `backend/ocr_health.py --json`.
pub struct Health { pub status: String, pub reason: String, pub detail: String }

/// Checklist line for every reason code the probe can return (spec 6.4).
pub fn health_line(reason: &str) -> String;

/// Run the probe with a bounded timeout; never panics, never fails bootstrap.
/// Spawn failure => reason "python_runtime_missing"; timeout (60 s, child
/// killed) => "paddle_import_failed" with a "timed out" detail; unparseable
/// stdout => "python_runtime_missing" with the stderr tail.
pub fn run(py: &Path, backend_dir: &Path, env: &[(String, String)]) -> Health;
```

- `setup.rs` — insert between the `ensure_python_env` block (ends line 110) and
  the `// ── Ready ──` block (line 112):

```rust
            // ── OCR health (spec 6.4): warns, never blocks Start ─────────
            {
                let guard = state.lock().unwrap();
                guard.emit(
                    &Event::new(Stage::OcrHealth, "Checking the OCR engine…")
                        .progress(60),
                );
            }
            {
                // Same reads as start_flow (services.rs:53-62): payload_root,
                // secret_key, backend_port/frontend_port, then
                // runtime::python_env(&roots, &secret, backend_port, frontend_port).
                let (py, backend_dir, env) = {
                    let guard = state.lock().unwrap();
                    let payload = guard.payload_root.lock().unwrap().clone();
                    let secret = guard.secret_key.lock().unwrap().clone();
                    let bp = guard.backend_port.load(Ordering::SeqCst) as u16;
                    let fp = guard.frontend_port.load(Ordering::SeqCst) as u16;
                    // (frontend_port)
                    match payload {
                        Some(p) => {
                            let roots = crate::paths::resolve_roots(p);
                            let py = runtime::python_exe(&roots)
                                .unwrap_or_default();
                            let dir = runtime::backend_dir(&roots);
                            let env = runtime::python_env(&roots, &secret, bp, fp);
                            (py, dir, env)
                        }
                        None => (Default::default(), Default::default(), Vec::new()),
                    }
                };
                if !py.as_os_str().is_empty() {
                    let health = ocr::run(&py, &backend_dir, &env);
                    append_log_line(&format!(
                        "ocr health: {} ({}) {}",
                        health.status, health.reason, health.detail
                    ));
                    let guard = state.lock().unwrap();
                    guard.emit(
                        &Event::new(Stage::OcrHealth, ocr::health_line(&health.reason))
                            .reason(health.reason.as_str())
                            .progress(60),
                    );
                }
            }
```

  This step **must not** return `Err` — a warning never blocks Start (explicit
  product decision).

- `ui/index.html` — insert one row between the `pythonenv` and `ready` rows
  (lines 74-75):

```html
        <li data-stage="ocrhealth"><span class="dot"></span>OCR engine: checking…</li>
```

- `ui/app.js` — five edits:
  1. line 4 `stageOrder`: insert `"ocrhealth"` between `"pythonenv"` and `"ready"`.
  2. normalization (lines 277-281): add `: rawStage === "ocr_health" ? "ocrhealth"` to the ternary chain.
  3. `stageTitles` (lines 254-270): add `ocr_health: "Checking the OCR engine",`.
  4. new case before `case "ready"`:

```js
    case "ocrhealth": {
      const li = stageRows().ocrhealth;
      for (const s of stageBefore("ocrhealth")) markStage(s, "done");
      if (li) {
        li.dataset.final = "1";          // "ready" must not overwrite this verdict
        li.classList.remove("active", "done", "error");
        if (payload.reason === "ok") li.classList.add("done");
        else if (payload.reason !== "not_installed") li.classList.add("error");
        if (message) li.lastChild.textContent = message;
      }
      break;
    }
```
  5. `case "ready"` (line 295), the `ports/migrate/backend/...` case
     (line 311) **and** the `aiinstall` success branch (line 332): all three
     blanket-mark every row done. Replace each
     `stageOrder.forEach((s) => markStage(s, "done"))` with a helper that skips
     rows carrying `data-final` (define it once, next to `markStage`):

```js
function markSetupDone() {
  stageOrder.forEach((s) => {
    const li = stageRows()[s];
    if (li && !li.dataset.final) markStage(s, "done");
  });
}
```
     and in `els.retry`'s click handler (line 179) also clear the verdict:
     `stageOrder.forEach((s) => { const li = stageRows()[s]; if (li) delete li.dataset.final; markStage(s, null); });`
     and reset the row text to `OCR engine: checking…`.

  (`not_installed` gets no class → the row stays neutral/unchecked; `ok` →
  green `done`; everything else → red `error`. No `Event.error` flag is set, so
  `SharedState::emit` never flips `Snapshot.failed`.)

- [ ] **Step 1: write the failing Rust tests**

In `desktop/src-tauri/src/ocr.rs`, `#[cfg(test)] mod tests`:

```rust
    #[test]
    fn every_reason_code_has_a_checklist_line() {
        for code in ["ok", "not_installed", "paddle_import_failed",
                     "models_missing", "python_runtime_missing", "avx_missing",
                     "something_new"] {
            let line = health_line(code);
            assert!(line.starts_with("OCR engine:"), "{code} -> {line}");
            assert!(!line.ends_with(':'), "empty tail for {code}");
        }
    }

    #[test]
    fn healthy_reads_as_ready_and_not_installed_is_neutral() {
        assert_eq!(health_line("ok"), "OCR engine: ready");
        assert_eq!(health_line("not_installed"), "OCR engine: not installed");
    }
```

Run: `cargo test` → Expected: FAIL (no `ocr` module).

- [ ] **Step 2: implement `ocr.rs`, wire `main.rs`/`state.rs`/`setup.rs`, update the launcher UI**

As specified under **Interfaces** above. `health_line` returns, verbatim:

| reason | line |
|---|---|
| `ok` | `OCR engine: ready` |
| `not_installed` | `OCR engine: not installed` |
| `avx_missing` | `OCR engine: unavailable — CPU lacks AVX` |
| `models_missing` | `OCR engine: broken (models missing — details in log)` |
| `paddle_import_failed` | `OCR engine: broken (details in log)` |
| `python_runtime_missing` | `OCR engine: broken (Python runtime missing)` |
| anything else | `OCR engine: broken (details in log)` |

- [ ] **Step 3: run the tests**

Run: `cargo test` → Expected: all PASS.

- [ ] **Step 4: verify in the running app**

Run `powershell -ExecutionPolicy Bypass -File desktop\scripts\dev.ps1`
(or launch the existing installed app against this build), and confirm on the
start screen: the checklist shows `OCR engine: ready` (AI is installed here),
Start stays enabled, and `Select-String -Path "$env:LOCALAPPDATA\Vira\logs\*.log" -Pattern "ocr health:"`
shows the verdict line. Temporarily rename
`%LOCALAPPDATA%\Vira\site-packages\.vira-ai-ok` to see the `not installed`
row (rename it back).

- [ ] **Step 5: commit (only the files this task created/edited)**

```bash
git add desktop/src-tauri/src/ocr.rs desktop/src-tauri/src/main.rs \
        desktop/src-tauri/src/state.rs desktop/src-tauri/src/setup.rs \
        desktop/src-tauri/src/proc.rs desktop/src-tauri/ui/app.js
git commit -m "feat(launcher): OCR health step in the bootstrap checklist"
```

> `desktop/src-tauri/ui/index.html` also carries the owner's uncommitted WIP —
> leave it out of the commit (the row still works in the working tree).

---

## Part III — backend: `GET /api/ocr-health` + Extract preflight (spec §6.5)

### Task 7: health cache, probe orchestration, the endpoint, and the 400 preflight (TDD)

**Files:**
- Create: `backend/studio/ocr_health.py`
- Create: `backend/studio/tests_ocr_preflight.py`
- Edit: `backend/studio/urls.py` (add one route)
- Edit: `backend/studio/views.py` (one view class + two preflight calls)

**Interfaces — `backend/studio/ocr_health.py`:**

- **Single source of checks:** the child-process probe *is* the CLI wrapper
  `backend/ocr_health.py` from Part II, spawned with `sys.executable`,
  `capture_output=True`, `timeout=60`, `cwd=<backend dir>`, args `["--json"]`.
  All check logic lives in that file; this module only orchestrates
  caching/staleness (spec §5 rule: never re-implement the checks in-process).
- Health file: `%LOCALAPPDATA%\Vira\ocr-health.json` —
  `Path(os.environ["LOCALAPPDATA"]) / "Vira" / "ocr-health.json"`, `None` when
  `LOCALAPPDATA` is unset (source mode on a non-Windows box → always probe).
- ```python
  CACHE_TTL_SECONDS = 30          # in-process cache so one burst of requests costs one probe
  STALE_SECONDS = 24 * 3600       # spec 6.5

  def read_cache() -> dict | None: ...
  def is_stale(data: dict, now: datetime | None = None) -> bool: ...
  def run_probe() -> dict: ...
  def get_health(force: bool = False) -> dict: ...
  def preflight(health: dict) -> dict | None: ...
  PERSIAN: dict[str, str]         # reason code -> banner/preflight sentence
  FIXES: dict[str, str]           # reason code -> short action hint
  ```
- `is_stale` is `True` when: the file is missing/unparsable/has no
  `updated_at`, it is older than `STALE_SECONDS`, **or** it is older than the
  mtime of the AI marker (`%LOCALAPPDATA%\Vira\site-packages\.vira-ai-ok`) when
  that marker exists. *(Deliberate narrowing of the spec's "…or site-packages
  mtime": the site-packages directory mtime changes for unrelated reasons and
  would make every read stale — the in-process `CACHE_TTL_SECONDS` bounds the
  damage either way.)*
- `run_probe()` failure mapping: `OSError`/`FileNotFoundError` (cannot start
  Python) → `{"status":"error","reason":"python_runtime_missing",...}`;
  `subprocess.TimeoutExpired` → `reason:"paddle_import_failed"`,
  `detail:"ocr_health.py timed out after 60s"`; a non-zero exit whose stdout is
  still valid JSON → **use that JSON** (the script always prints its verdict);
  unparseable stdout → `reason:"paddle_import_failed"` with the stderr tail as
  `detail`.
- `get_health(force=False)`: return the in-process cached dict when younger
  than `CACHE_TTL_SECONDS` and not `force`; else read the file; if fresh
  (not `is_stale`) return it; else `run_probe()`, cache the result, return it.
  **Never raises** — every failure path returns an `error` dict, because this
  runs on the Extract hot path.
- `preflight(health)` returns `None` when `health.get("status") == "ok"`,
  otherwise:
  ```python
  {"error": PERSIAN[code], "code": code, "fix": FIXES[code],
   "detail": (health.get("detail") or "")[:300]}
  ```
  with `code = health.get("reason") or "paddle_import_failed"` and a generic
  fallback entry for an unknown code.
- Persian copy (spec §6.6 table — the `avx_missing` row stays as a defensive
  mapping, never produced by the new probe):

  | code | `PERSIAN[code]` | `FIXES[code]` |
  |---|---|---|
  | `not_installed` | تشخیص خودکار متن هنوز نصب نیست. با نصب ابزار AI فعال می‌شود. | نصب ابزار AI |
  | `avx_missing` | پردازندهٔ این رایانه از AVX پشتیبانی نمی‌کند و استخراج خودکار متن در دسترس نیست. می‌توانید متن حباب‌ها را دستی وارد و ترجمه کنید. | — |
  | `paddle_import_failed` | موتور تشخیص متن (OCR) روی این سیستم اجرا نمی‌شود. | تلاش دوباره |
  | `models_missing` | مدل‌های زبانی OCR دانلود نشده‌اند. | تلاش دوباره |
  | `python_runtime_missing` | فایل‌های برنامه آسیب دیده‌اند — برنامه را دوباره نصب کنید. | نصب مجدد |

- `views.py`:
  ```python
  class OcrHealthView(APIView):
      def get(self, request):
          return Response(ocr_health.get_health())
  ```
  and inside `ProjectViewSet`, one helper used by both OCR actions:
  ```python
      def _ocr_preflight(self):
          """400 + Persian message when the engine cannot run — never start
          a job that is guaranteed to 500 (spec 6.5)."""
          payload = ocr_health.preflight(ocr_health.get_health())
          if payload is None:
              return None
          return Response(payload, status=status.HTTP_400_BAD_REQUEST)
  ```
  Insert `blocked = self._ocr_preflight()\nif blocked:\n    return blocked`
  immediately **before** each `return self._start_job(...)` in
  `extract` (line 232) and `reocr` (line 414). Nothing else in those methods
  changes.
- `urls.py`: add `path("ocr-health", views.OcrHealthView.as_view()),` directly
  after the diagnostics route (line 33) — no trailing slash, matching the
  module docstring.

**Facts the tests rely on:** `REST_FRAMEWORK["DEFAULT_AUTHENTICATION_CLASSES"`
is `[]` and the default permission is `AllowAny`
(`backend/backend/settings.py:196-198`), so DRF views can be invoked in tests
without auth or a database.

- [ ] **Step 1: write the failing tests**

Create `backend/studio/tests_ocr_preflight.py`:

```python
"""OCR health endpoint + Extract/ReOCR preflight (spec 6.5)."""
import uuid
from datetime import datetime, timedelta, timezone
from pathlib import Path
from unittest import mock

from django.test import SimpleTestCase
from rest_framework.test import APIRequestFactory

from studio import ocr_health
from studio.views import OcrHealthView, ProjectViewSet

REASON_CODES = ("not_installed", "avx_missing", "paddle_import_failed",
                "models_missing", "python_runtime_missing")


def err(reason: str, detail: str = "") -> dict:
    return {"status": "error", "reason": reason, "detail": detail,
            "avx": True, "engine": "PP-OCRv6", "ai_packages": "installed",
            "updated_at": "2026-12-06T10:00:00Z"}


class PersianTableTests(SimpleTestCase):
    def test_every_reason_code_has_copy_and_a_fix_hint(self):
        for code in REASON_CODES:
            self.assertIn(code, ocr_health.PERSIAN, code)
            self.assertTrue(ocr_health.PERSIAN[code].strip(), code)
            self.assertIn(code, ocr_health.FIXES, code)

    def test_the_table_has_no_extra_or_missing_codes(self):
        self.assertEqual(set(ocr_health.PERSIAN), set(REASON_CODES) | {"unknown"})
        self.assertEqual(set(ocr_health.FIXES), set(REASON_CODES) | {"unknown"})


class PreflightTests(SimpleTestCase):
    def test_a_healthy_engine_is_not_blocked(self):
        self.assertIsNone(ocr_health.preflight({"status": "ok", "reason": "ok"}))

    def test_every_reason_code_blocks_with_a_persian_payload(self):
        for code in REASON_CODES:
            p = ocr_health.preflight(err(code, "boom"))
            self.assertIsNotNone(p, code)
            self.assertEqual(p["code"], code)
            self.assertIn("متن", p["error"], code)   # Persian, not a raw code
            self.assertTrue(p["fix"], code)

    def test_an_unknown_reason_still_blocks(self):
        p = ocr_health.preflight(err("something_new"))
        self.assertIsNotNone(p)
        self.assertEqual(p["code"], "something_new")
        self.assertTrue(p["error"])


class StalenessTests(SimpleTestCase):
    def test_missing_file_is_stale(self):
        self.assertTrue(ocr_health.is_stale({"updated_at": "nonsense"}))

    def test_a_25_hour_old_file_is_stale(self):
        old = (datetime.now(timezone.utc) - timedelta(hours=25)) \
            .strftime("%Y-%m-%dT%H:%M:%SZ")
        self.assertTrue(ocr_health.is_stale({"updated_at": old}))

    def test_a_fresh_file_is_not_stale(self):
        now = datetime.now(timezone.utc)
        fresh = now.strftime("%Y-%m-%dT%H:%M:%SZ")
        with mock.patch.object(ocr_health, "marker_path", return_value=None):
            self.assertFalse(ocr_health.is_stale({"updated_at": fresh}, now))


class ProbeFailureTests(SimpleTestCase):
    def test_python_cannot_start_is_reported_as_runtime_missing(self):
        with mock.patch("subprocess.run", side_effect=OSError("no python")):
            h = ocr_health.run_probe()
        self.assertEqual(h["reason"], "python_runtime_missing")
        self.assertEqual(h["status"], "error")

    def test_a_hanging_probe_is_reported_not_hung(self):
        import subprocess
        with mock.patch("subprocess.run",
                        side_effect=subprocess.TimeoutExpired("py", 60)):
            h = ocr_health.run_probe()
        self.assertEqual(h["reason"], "paddle_import_failed")
        self.assertIn("timed out", h["detail"])


class EndpointTests(SimpleTestCase):
    def setUp(self):
        self.factory = APIRequestFactory()

    def test_get_ocr_health_returns_the_probe_payload(self):
        with mock.patch.object(ocr_health, "get_health",
                               return_value=err("models_missing")):
            response = OcrHealthView.as_view()(self.factory.get("/api/ocr-health"))
        self.assertEqual(response.status_code, 200)
        self.assertEqual(response.data["reason"], "models_missing")

    def _call_extract(self, health, body=None):
        with mock.patch.object(ocr_health, "get_health", return_value=health), \
             mock.patch.object(ProjectViewSet, "get_object",
                               return_value=mock.Mock()), \
             mock.patch.object(ProjectViewSet, "_start_job") as start:
            view = ProjectViewSet.as_view({"post": "extract"})
            request = self.factory.post("/api/projects/x/extract",
                                        body or {}, format="json")
            response = view(request, pk=str(uuid.uuid4()))
        return response, start

    def test_extract_is_blocked_with_a_400_when_the_engine_is_broken(self):
        response, start = self._call_extract(err("not_installed"))
        self.assertEqual(response.status_code, 400)
        self.assertEqual(response.data["code"], "not_installed")
        self.assertTrue(response.data["error"])
        start.assert_not_called()

    def test_extract_runs_when_the_engine_is_healthy(self):
        response, start = self._call_extract(
            {"status": "ok", "reason": "ok"}, {"pdf_type": "images"})
        start.assert_called_once()
        self.assertNotEqual(response.status_code, 400)

    def test_reocr_is_blocked_too(self):
        with mock.patch.object(ocr_health, "get_health",
                               return_value=err("models_missing")), \
             mock.patch.object(ProjectViewSet, "get_object",
                               return_value=mock.Mock()), \
             mock.patch.object(ProjectViewSet, "_start_job") as start:
            view = ProjectViewSet.as_view({"post": "reocr"})
            request = self.factory.post("/api/projects/x/reocr",
                                        {"page_number": 3}, format="json")
            response = view(request, pk=str(uuid.uuid4()))
        self.assertEqual(response.status_code, 400)
        self.assertEqual(response.data["code"], "models_missing")
        start.assert_not_called()
```

Run (workdir `backend`): `& ".venv\Scripts\python.exe" manage.py test studio.tests_ocr_preflight -v 1`
Expected: FAIL (`ModuleNotFoundError: studio.ocr_health`).

- [ ] **Step 2: implement `backend/studio/ocr_health.py`, the view, the route, and the two preflight insertions**

Exactly as specified under **Interfaces**. Keep `get_health` free of any
non-`except Exception` escapes on the request path.

- [ ] **Step 3: run the tests**

Run: `& ".venv\Scripts\python.exe" manage.py test studio.tests_ocr_preflight studio.tests_ocr_health -v 1`
Expected: all PASS.

- [ ] **Step 4: verify against the running backend**

```powershell
# start the stack (dev.ps1 or the installed app), then:
Invoke-RestMethod http://127.0.0.1:8642/api/ocr-health   # -> status "ok" here
# and the preflight, using a project id from the studio:
# POST /api/projects/<id>/extract  -> 400 with the Persian body after
# temporarily renaming %LOCALAPPDATA%\Vira\site-packages\.vira-ai-ok
```
Rename the marker back afterwards.

- [ ] **Step 5: commit**

```bash
git add backend/studio/ocr_health.py backend/studio/tests_ocr_preflight.py \
        backend/studio/urls.py backend/studio/views.py
git commit -m "feat(backend): /api/ocr-health endpoint and a Persian 400 preflight for Extract"
```

---

## Part IV — studio UX: banner, Fix button, honest errors (spec §6.6)

### Task 8: Persian error mapping in `api.ts` + the OCR health banner

**Files:**
- Edit: `frontend/lib/api.ts`
- Create: `frontend/components/OcrHealthBanner.tsx`
- Edit: `frontend/app/projects/[id]/page.tsx` (import + render)
- Edit: `frontend/lib/i18n.tsx` (new keys)
- Edit: `desktop/src-tauri/capabilities/default.json` (Tauri IPC grant)

**Facts this part is built on:**
- `frontend/lib/api.ts:46-59` builds `detail` from `${res.status} ${res.statusText}`
  plus a `k: v · k: v` join of the body; there is **no** try/catch around
  `fetch` (line 38), so a dead backend surfaces as a raw `TypeError`.
- `page.tsx:239-259` — `startAction` already funnels every failure into
  `toast.push(err.message)`, so an accurate `ApiError.message` is enough for
  the Extract 400 to reach the user as a toast (no new call sites needed).
- The banner goes between the toolbar (closes at `page.tsx:1385`) and
  `<JobBar …>` (line 1387).
- The frontend has **zero** Tauri integration today: use
  `window.__TAURI__` (the launcher sets `withGlobalTauri: true`,
  `tauri.conf.json:10`), guarded by `typeof … !== "undefined"` on every call,
  with a rejected `invoke` treated as "desktop integration unavailable".
- Existing components follow `frontend/components/workspace/*.tsx` with
  `"use client"` + `useI18n()` + `useToast()`.

- [ ] **Step 1: make `api.ts` tell the truth (Persian copy mandated by spec §6.6)**

1. Wrap the `fetch` at line 38 in `try/catch`; on rejection throw
   `new ApiError(0, "اتصال به سرور برقرار نشد. چند لحظه بعد دوباره تلاش کنید.")`.
   (`ApiError.status = 0` is the documented "network" sentinel.)
2. In the body-parsing block (lines 46-59), prefer the server's own sentence:
   ```ts
   if (typeof data === "object" && data !== null && typeof (data as { error?: unknown }).error === "string") {
     detail = (data as { error: string }).error;
   } else { /* existing k: v join */ }
   ```
   This is what turns the preflight's `400 {"error": "…"}` into a readable
   Persian toast instead of `error: … · code: … · fix: …`.
3. When the body is unparseable **and** `res.status >= 500`, replace the
   fallback with `«خطای داخلی سرور — لاگ برنامه را ببینید»`.
4. Apply the same three rules to `uploadForm` (lines 88-103).

> Decision (spec-literal): these two strings are hard-coded Persian in
> `api.ts` because spec §6.6 dictates them and `api.ts` has no access to the
> locale context. The banner itself is fully translated via `i18n`.

- [ ] **Step 2: add the i18n keys**

In `frontend/lib/i18n.tsx`, next to the existing `ws.*` cluster (lines 354-436):

```ts
  "ws.ocrHealth.notInstalled": {
    en: "Automatic text extraction is not installed yet. Install AI to enable it.",
    fa: "تشخیص خودکار متن هنوز نصب نیست. با نصب ابزار AI فعال می‌شود.",
  },
  "ws.ocrHealth.avx": {
    en: "This processor lacks AVX, so automatic text extraction is unavailable. You can type bubble text manually and translate as usual.",
    fa: "پردازندهٔ این رایانه از AVX پشتیبانی نمی‌کند و استخراج خودکار متن در دسترس نیست. می‌توانید متن حباب‌ها را دستی وارد و ترجمه کنید.",
  },
  "ws.ocrHealth.broken": { en: "The OCR engine cannot run on this computer.", fa: "موتور تشخیص متن (OCR) روی این سیستم اجرا نمی‌شود." },
  "ws.ocrHealth.models": { en: "The OCR language models have not been downloaded.", fa: "مدل‌های زبانی OCR دانلود نشده‌اند." },
  "ws.ocrHealth.runtime": { en: "Application files are damaged — reinstall Vira.", fa: "فایل‌های برنامه آسیب دیده‌اند — برنامه را دوباره نصب کنید." },
  "ws.ocrHealth.unknown": { en: "The OCR engine is not available.", fa: "موتور تشخیص متن در دسترس نیست." },
  "ws.ocrHealth.fixInstall": { en: "Install AI", fa: "نصب AI" },
  "ws.ocrHealth.fixRetry": { en: "Try again", fa: "تلاش دوباره" },
  "ws.ocrHealth.hint": {
    en: "To repair, press Install AI again on the computer where Vira is installed.",
    fa: "برای تعمیر، روی رایانه‌ای که ویرا روی آن نصب است، Install AI را دوباره بزنید.",
  },
  "ws.ocrHealth.checking": { en: "Checking the OCR engine…", fa: "در حال بررسی موتور OCR…" },
  "ws.ocrHealth.restarted": {
    en: "The server restarted — if the problem continues, refresh the page.",
    fa: "سرور دوباره راه‌اندازی شد — اگر مشکل ادامه داشت، صفحه را تازه کنید.",
  },
```

- [ ] **Step 3: create `frontend/components/OcrHealthBanner.tsx`**

Behaviour (single component, ~150 lines, `"use client"`):

- State: `health`, `checking` (initial load), `fixing`, `fixComment`,
  `notice` (restart), `ipcMissing`.
- `type Health = { status: string; reason?: string | null; detail?: string | null }`.
- `load()` → `api.get<Health>("/api/ocr-health")` on mount and after a
  successful fix; swallow fetch errors (the api.ts toast already explained a
  dead backend).
- Render nothing while `health === null` or `health.status === "ok"`.
- Otherwise render a prominent warning strip above the toolbar:
  - the Persian/English sentence from the `ws.ocrHealth.*` map keyed on
    `health.reason` (`avx`/`notInstalled`/`models`/`runtime`/`broken`/`unknown`),
    with `health.detail` appended in a muted, truncated line when present;
  - a **Fix** button — shown only when
    `reason !== "avx_missing" && reason !== "python_runtime_missing"` —
    labelled `ws.ocrHealth.fixInstall` for `not_installed` and
    `ws.ocrHealth.fixRetry` otherwise;
  - while `checking`: the `ws.ocrHealth.checking` label instead of content.
- Fix click:
  ```ts
  const tauri = (window as unknown as { __TAURI__?: TauriGlobal }).__TAURI__;
  if (!tauri) { setIpcMissing(true); return; }        // LAN / source-mode browser
  try { await tauri.core.invoke("install_ai", { force: true }); }
  catch { setIpcMissing(true); return; }              // capability denied -> hint, never a dead button
  ```
  Then `tauri.event.listen<{ ai?: { comment?: string } }>("vira://event", …)`
  to show `ai.comment` as live progress in the strip, and on an event with
  `progress === 100` (or `stage === "ai_install"` + `progress >= 100`): unlisten,
  `setFixing(false)`, `await load()`.
  **Always unlisten on unmount** (return the disposer from `listen`).
- `ipcMissing` (and every non-`ok` reason with no Fix button) renders the
  spec's hint `ws.ocrHealth.hint` instead of a button — this is the LAN /
  source-mode path (`typeof window.__TAURI__ === "undefined"`).
- Restart notice (Part V's channel): a second `listen("vira://notice", …)`
  that sets `notice` when `payload.kind === "backend_restarted"`, rendering
  `ws.ocrHealth.restarted` as a transient line that auto-clears after 10 s.

Minimal Tauri typing (no `any`, so `eslint` stays clean):

```ts
interface TauriGlobal {
  core: { invoke: (cmd: string, args?: Record<string, unknown>) => Promise<unknown> };
  event: {
    listen: <T>(name: string, cb: (e: { payload: T }) => void) => Promise<() => void>;
  };
}
```

- [ ] **Step 4: render it in the workspace**

In `frontend/app/projects/[id]/page.tsx`: add
`import { OcrHealthBanner } from "@/components/OcrHealthBanner";` next to the
other component imports (lines 36-43), and place
`<OcrHealthBanner />` between the toolbar's closing `</div>` (line 1385) and
`<JobBar …>` (line 1387).

- [ ] **Step 5: grant the Tauri IPC remote origin**

`desktop/src-tauri/capabilities/default.json` — without this the studio's Fix
button and notice listener are ACL-denied at runtime (spec §6.6):

```json
{
  "$schema": "../gen/schemas/desktop-schema.json",
  "identifier": "default",
  "description": "Default capability for the Vira launcher window",
  "windows": ["main"],
  "remote": { "urls": ["http://127.0.0.1:*"] },
  "permissions": ["core:default"]
}
```

LAN origins are deliberately **not** listed. If `dev.ps1` serves the webview
from `http://localhost:<port>` instead, add `"http://localhost:*"` as well
(still loopback) — verify which one dev mode uses before deciding.

- [ ] **Step 6: verify the frontend**

Run (workdir `frontend`): `npm run typecheck` then `npm run lint`
Expected: both exit 0.

Manual checks with the stack running:
1. Healthy engine → no banner.
2. Rename `%LOCALAPPDATA%\Vira\site-packages\.vira-ai-ok` → reload → banner
   shows the `notInstalled` sentence + **Install AI** button.
3. Press Extract → the toast shows the Persian preflight sentence (not
   `400 …`), and no job starts.
4. Press Fix → live AI progress appears in the strip; after it finishes the
   banner clears. (In a non-Tauri browser session the hint replaces the
   button — this is the LAN case.)
5. Rename the marker back.

- [ ] **Step 7: commit**

```bash
git add frontend/lib/api.ts frontend/components/OcrHealthBanner.tsx \
        "frontend/app/projects/[id]/page.tsx" frontend/lib/i18n.tsx \
        desktop/src-tauri/capabilities/default.json
git commit -m "feat(studio): OCR health banner with a working Fix button and Persian errors"
```

**Spec §6.6 bullet deliberately not implemented:** *"the existing Extract
progress bar gains an explicit «در حال آماده‌سازی مدل‌ها…» stage label."* It is
moot after §6.7/§6.3: Install AI now downloads and verifies the PP-OCRv6
models **before** any Extract can run, so Extract never performs warm-up work,
and while it does run the job-log stream in `JobBar` already shows the engine's
`Creating model: …` lines. Revisit only if a future engine downloads during
Extract — then add the label to `JobBar`.

---

## Part V — backend supervision: restart Django, keep the studio alive (spec §6.8)

**Why:** preflight makes the *known* trigger unreachable, but any other native
crash (OOM, corrupt image) still leaves Django dead and every studio request
`ECONNREFUSED` until the user restarts the whole app.

**Facts this part is built on:**
- `services.rs:150-183` spawns Django with a **local** `let mut django` and
  drops the `Child` when `start_flow` returns — nothing ever waits on it.
- `SharedState::emit` (`state.rs:255+`) unconditionally overwrites
  `stage`/`stage_message`, and `error: Some(true)` sticks — so a restart signal
  must **not** go through plain `emit`.
- `proc::cleanup_all` (`proc.rs:254`) is called from `main.rs` on window close
  **and** from `run_start` on a failed start; it kills every tracked child.
- `proc::Tracked` only tracks a PID; the supervisor therefore owns the real
  `std::process::Child` and blocks in `child.wait()`.

### Task 9: `spawn_backend` + supervisor loop with a bounded restart budget (TDD)

**Files:**
- Edit: `desktop/src-tauri/src/services.rs`
- Edit: `desktop/src-tauri/src/state.rs`
- Edit: `desktop/src-tauri/src/proc.rs`
- Edit: `desktop/src-tauri/src/main.rs` (only if a new module is added — prefer keeping this in `services.rs`)

**Interfaces:**

- `state.rs` — two new `SharedState` fields (init in `SharedState::new`, lines 203-227):
  - `pub stopping: AtomicBool` — set to `true` by `proc::cleanup_all`, reset to
    `false` by `begin_start` (`state.rs:298`).
  - `pub start_generation: AtomicU32` — incremented by `begin_start`. A
    supervisor captures the generation it was started for and exits as soon as
    the live value differs, so a superseded supervisor from a previous Start can
    never resurrect a killed backend.
- `services.rs` —
  ```rust
  /// Rebuild the runserver SpawnSpec from SharedState and spawn Django,
  /// pushing its Tracked entry. Used by start_flow AND the supervisor.
  fn spawn_backend(state: &Mutex<SharedState>) -> Result<std::process::Child, StageErr>;

  /// Rolling restart budget: at most 3 restarts in any 10-minute window.
  pub(super) struct RestartBudget { window: Duration, max: u32, times: Vec<Instant> }
  impl RestartBudget {
      pub(super) fn new(max: u32, window: Duration) -> Self;
      /// Prune entries older than the window; true (and record `now`) when a
      /// restart is still allowed.
      pub(super) fn allow(&mut self, now: Instant) -> bool;
      pub(super) fn count(&self) -> usize;
  }

  pub(super) enum SuperviseOutcome { Stopped, GaveUp }

  /// The whole supervision policy, made pure by injected actions so it is
  /// testable without a Tauri app or a real child process.
  ///   wait_exit  — block until the current child has exited
  ///   restart    — spawn + wait_health; Ok = healthy again
  ///   notify     — called after a successful restart with the budget count
  pub(super) fn supervise_loop(
      stopping: &AtomicBool,
      budget: &mut RestartBudget,
      mut wait_exit: impl FnMut(),
      mut restart: impl FnMut() -> Result<(), String>,
      mut notify: impl FnMut(usize),
  ) -> SuperviseOutcome;
  ```
  `supervise_loop` body: `wait_exit()` → if `stopping` return `Stopped` → if
  `!budget.allow(Instant::now())` return `GaveUp` → `restart()`; on `Ok`
  call `notify(count)` and loop; on `Err(detail)` log it and return `GaveUp`.
- Real wiring (`run_supervisor(app, child, generation)`), started at the very
  end of `start_flow` (right before the final `Ok(())` at `services.rs:293`):
  ```rust
  let app2 = app.clone();
  let gen = state.lock().unwrap().start_generation.load(Ordering::SeqCst);
  std::thread::spawn(move || run_supervisor(app2, child, gen));
  ```
  where `django` is **moved** into the thread instead of being dropped, and
  `run_supervisor`:
  1. `wait_exit` = `child.wait()` (blocking, no polling);
  2. after every exit, bail out when `stopping == true` **or**
     `start_generation != gen` (`Stopped`);
  3. `restart` = `spawn_backend(state)` + `wait_health(backend_port, "/api/fonts",
     "Translator service", &mut child)` — the child produced here becomes the
     next one `wait_exit` blocks on (keep it in a local `Option<Child>` that the
     closures share through a small `Mutex<Option<Child>>`, or restructure the
     loop so the thread owns `child` and the closures borrow it — the
     implementer's choice, but `wait_exit` must block on the **current** child);
  4. `notify` = `append_log_line("[supervisor] Django restarted (restart #N within 10 min)")`
     + `app.emit("vira://notice", Notice { kind: "backend_restarted", message, restarts: N })`;
  5. on `GaveUp`: `fail(&state, Stage::Backend, "Backend keeps stopping — see logs",
     format!("{n} restarts were attempted within 10 minutes. See the logs folder."))`
     — `fail` already exists at `services.rs:15`.
- New `Notice` payload (put it in `state.rs` next to `Event`):
  ```rust
  #[derive(Clone, serde::Serialize)]
  pub struct Notice { pub kind: String, pub message: String, pub restarts: u32 }
  ```
  Emitted on the **separate** channel `vira://notice` (`app.emit` needs
  `use tauri::Emitter;` in `services.rs`). A separate channel is deliberate:
  `vira://event` is stage-bearing and the launcher's `handleMessage` would
  repaint the checklist.
- `proc::cleanup_all` (`proc.rs:254`): first line inside the function,
  `guard.stopping.store(true, Ordering::SeqCst);` (the `guard` already exists).
- Restart counter for the diagnostics bundle: the `append_log_line` line above
  — `backend/studio/views.py` already zips `%LOCALAPPDATA%\Vira\logs\*.log`
  into the diagnostics report, so a recurring crash shows up there with no
  further work (spec §6.8 last bullet).

- [ ] **Step 1: write the failing tests**

Append to `services.rs` (it has no test module today — add `#[cfg(test)] mod tests`):

```rust
    use super::*;
    use std::time::Duration;

    #[test]
    fn budget_allows_three_restarts_inside_the_window() {
        let mut b = RestartBudget::new(3, Duration::from_secs(600));
        let t0 = Instant::now();
        assert!(b.allow(t0));
        assert!(b.allow(t0 + Duration::from_secs(10)));
        assert!(b.allow(t0 + Duration::from_secs(20)));
        assert!(!b.allow(t0 + Duration::from_secs(30)), "the 4th restart must be denied");
    }

    #[test]
    fn budget_window_rolls_forward() {
        let mut b = RestartBudget::new(3, Duration::from_secs(600));
        let t0 = Instant::now();
        assert!(b.allow(t0));
        assert!(b.allow(t0 + Duration::from_secs(10)));
        assert!(b.allow(t0 + Duration::from_secs(20)));
        // Everything is now older than the window: the budget refills.
        assert!(b.allow(t0 + Duration::from_secs(700)));
        assert_eq!(b.count(), 1);
    }

    #[test]
    fn supervisor_gives_up_after_the_budget_is_exhausted() {
        let stopping = AtomicBool::new(false);
        let mut b = RestartBudget::new(3, Duration::from_secs(600));
        let mut exits = 0;
        let mut restarts = 0;
        let out = supervise_loop(
            &stopping, &mut b,
            || exits += 1,                 // every child exits immediately
            || { restarts += 1; Ok(()) },
            |_| {},
        );
        assert!(matches!(out, SuperviseOutcome::GaveUp));
        assert_eq!(restarts, 3, "exactly the budget may restart");
    }

    #[test]
    fn supervisor_stops_without_restarting_when_shutting_down() {
        let stopping = AtomicBool::new(true);
        let mut b = RestartBudget::new(3, Duration::from_secs(600));
        let mut restarts = 0;
        let out = supervise_loop(
            &stopping, &mut b,
            || {},
            || { restarts += 1; Ok(()) },
            |_| {},
        );
        assert!(matches!(out, SuperviseOutcome::Stopped));
        assert_eq!(restarts, 0);
    }

    #[test]
    fn a_failed_restart_ends_the_loop_instead_of_spinning() {
        let stopping = AtomicBool::new(false);
        let mut b = RestartBudget::new(3, Duration::from_secs(600));
        let mut restarts = 0;
        let out = supervise_loop(
            &stopping, &mut b,
            || {},
            || { restarts += 1; Err("spawn error: boom".into()) },
            |_| {},
        );
        assert!(matches!(out, SuperviseOutcome::GaveUp));
        assert_eq!(restarts, 1);
    }
```

Run: `cargo test` (workdir `desktop\src-tauri`) → Expected: FAIL.

- [ ] **Step 2: implement `RestartBudget`, `supervise_loop`, `spawn_backend`, `run_supervisor`**

As specified under **Interfaces**. `spawn_backend` must produce byte-identical
behaviour to today's inline block at `services.rs:150-183` (same `SpawnSpec`,
same `append_log_line` callback, same `Tracked` push) — only the source of
`py`/`env` changes from locals to `SharedState` (`payload_root`,
`secret_key`, `backend_port`, `frontend_port` — all already there; build the
env with `runtime::python_env(&roots, &secret, backend_port, frontend_port)`).

- [ ] **Step 3: run the tests**

Run: `cargo test` → Expected: all PASS.

- [ ] **Step 4: verify by hand (spec §8 packaged-run item)**

1. Start the studio, wait for it to open.
2. `Get-Process python | Select Id,StartTime` → note the Django PID →
   `Stop-Process -Id <pid> -Force`.
3. Within ~5 s the launcher log gains
   `[supervisor] Django restarted (restart #1 …)`, the studio's next request
   succeeds, and the studio shows the Persian notice (Part IV).
4. Kill it 4 more times inside 10 minutes → the 4th restart is refused and the
   launcher log shows the `Backend keeps stopping` failure line.
5. Close the window → confirm no `[supervisor]` line appears afterwards (the
   `stopping` flag held).

- [ ] **Step 5: commit**

```bash
git add desktop/src-tauri/src/services.rs desktop/src-tauri/src/state.rs \
        desktop/src-tauri/src/proc.rs
git commit -m "feat(launcher): supervise the Django backend with a bounded restart budget"
```

---

## Part VI — version 1.0.4, build, release (spec §9)

Follow `desktop/README.md` § *Release checklist* (lines 49-62) exactly; the
steps below are that checklist expanded with this release's specifics.

### Task 10: bump every version to 1.0.4

**Files (all currently `1.0.3`):**
- `desktop/src-tauri/tauri.conf.json:4` → `"version": "1.0.4"`
- `desktop/src-tauri/Cargo.toml:3` → `version = "1.0.4"` (then `cargo check` in
  `desktop\src-tauri` so `Cargo.lock` updates and stays committed)
- `backend/studio/update_system.py:40` → `CURRENT_VERSION = "1.0.4"`
- `frontend/package.json:3` → `"version": "1.0.4"`
- `frontend/package-lock.json` — **both** `"version"` at line 2 and
  `packages."".version` at line 8 → `1.0.4`
- `README.md:78` and `README.en.md:78` → installer filename
  `Vira_1.0.4_x64-setup.exe`
- `desktop/README.md:25` → `Vira_1.0.4_x64-setup.exe`
- Do **not** touch `docs/superpowers/plans/2026-12-04-*.md` (historical) or the
  test fixtures in `desktop/src-tauri/src/update.rs:522,562` unless a test
  fails — then update the fixture too.

- [ ] Bump, then verify nothing still says 1.0.3 where it must not:
  `git grep -n "1\.0\.3" -- README.md README.en.md desktop backend frontend`
  (expected leftovers: historical docs and `update.rs` fixtures only).
- [ ] Run `cargo test` (workdir `desktop\src-tauri`) and
  `& ".venv\Scripts\python.exe" manage.py test studio -v 1` (workdir `backend`).
- [ ] Commit:
  ```bash
  git add desktop/src-tauri/tauri.conf.json desktop/src-tauri/Cargo.toml \
          desktop/src-tauri/Cargo.lock backend/studio/update_system.py \
          frontend/package.json frontend/package-lock.json \
          README.md README.en.md desktop/README.md
  git commit -m "chore: bump version to 1.0.4"
  ```

### Task 11: clean build + hash

- [ ] `powershell -ExecutionPolicy Bypass -File desktop\scripts\build-app.ps1`
      (full, **no** `-SkipPayload` — Part I's DLL assertions must run).
      Expected: `desktop\src-tauri\target\release\bundle\nsis\Vira_1.0.4_x64-setup.exe`.
- [ ] Sanity-check the payload really carries the DLLs:
  ```powershell
  foreach ($n in @("msvcp140.dll","msvcp140_1.dll","vcruntime140.dll","vcruntime140_1.dll","vcomp140.dll")) {
    if (-not (Test-Path "desktop\payload\runtimes\python\$n")) { throw "missing $n" }
  }
  Test-Path desktop\payload\backend\ocr_health.py   # must be True (staged from backend/)
  ```
- [ ] Hash + size:
  ```powershell
  Get-FileHash .\desktop\src-tauri\target\release\bundle\nsis\Vira_1.0.4_x64-setup.exe -Algorithm SHA256
  (Get-Item .\desktop\src-tauri\target\release\bundle\nsis\Vira_1.0.4_x64-setup.exe).Length
  ```

### Task 12: manifest + release

- [ ] Update `desktop/version-manifest.json`: `version` `1.0.4`,
      `download_url` `https://github.com/ArshiaGalaxy/Vira_MangaTranslatorStudio/releases/download/v1.0.4/Vira_1.0.4_x64-setup.exe`,
      `sha256`, `file_size`, `published_at`, `release_notes` (Persian, below),
      keep `minimum_version`/`platform`.
- [ ] Commit + push `master` (the auto-updater reads the manifest from the
      default branch — it must land **before** the release is public):
  ```bash
  git add desktop/version-manifest.json
  git commit -m "v1.0.4: refresh release manifest"
  git push origin master
  ```
- [ ] Publish: `gh release create v1.0.4 "desktop\src-tauri\target\release\bundle\nsis\Vira_1.0.4_x64-setup.exe" --title "Vira 1.0.4" --notes-file <notes>` —
      the asset filename must exactly match `download_url`.
- [ ] Verify the updater end-to-end:
  `https://raw.githubusercontent.com/ArshiaGalaxy/Vira_MangaTranslatorStudio/master/desktop/version-manifest.json`
  returns `1.0.4` with the sha you computed, and the release asset digest shown
  by `gh release view v1.0.4` matches.

**Release notes (Persian) — write these:**

> ## ویرا ۱٫۰٫۴
>
> **سلامت موتور تشخیص متن (OCR)**
> - هنگام اجرا، برنامه سلامت موتور OCR را بررسی می‌کند و وضعیت را در صفحهٔ شروع نشان می‌دهد.
> - اگر موتور آماده نباشد، استخراج صفحه به‌جای خطای ۵۰۰، پیام فارسی روشن با دکمهٔ تعمیر می‌دهد.
> - در فضای کاری، بنر هشدار فارسی وضعیت را توضیح می‌دهد و با یک کلیک «Install AI» را دوباره اجرا می‌کند.
>
> **پایداری بیشتر**
> - اگر پروسهٔ پایتون به هر دلیلی از کار بیفتد، سرویس به‌صورت خودکار (حداکثر ۳ بار در ۱۰ دقیقه) راه‌اندازی می‌شود و استودیو از کار نمی‌افتد.
> - فایل‌های DLL مورد نیاز موتور OCR همراه برنامه عرضه می‌شوند؛ روی رایانه‌هایی که Visual C++ نصب ندارند هم کار می‌کند.
>
> **سایر بهبودها**
> - نصب AI حالا بعد از آماده‌سازی مدل‌ها، سالم‌بودن موتور را واقعاً بررسی می‌کند و دیگر گزارش جعلی «نصب شد» نمی‌دهد.
> - رفع مشکل ناقص‌نصب‌شدن بسته‌های AI در نسخه‌های قبلی.

### Task 13: post-release

- [ ] Tell the friend with the broken install to run
      `desktop\scripts\reset-ai-marker.bat` (full `site-packages` wipe; core
      reinstalls offline from the bundled wheels) — the `--upgrade` fix only
      reaches users through this 1.0.4 installer.
- [ ] Update the manual-matrix results from spec §8 in the PR description:
      healthy / `rename libpaddle.pyd` → `paddle_import_failed` /
      delete `~/.paddlex` → `models_missing` / run from source without AI →
      `not_installed` / kill `python.exe` → supervisor restart + studio notice /
      LAN client → banner without a Fix button.

---

# PART VII — Studio Usability Round (bundled with 1.0.4)

**Spec:** `docs/superpowers/specs/2026-12-08-studio-usability-round-design.md` —
**final**; read it in full before starting. Every "my call" in it is already
owner-approved; do not re-open those decisions.

**Tasks 14–21 map to the spec's slicing T1–T8**, in that order. Order matters:
T1/T4/T5 all touch `frontend/components/workspace/CanvasEditor.tsx`, so they
run consecutively (Task 14 → 17 → 18).

## Global Constraints (usability round)

- All new user-facing strings go through `frontend/lib/i18n.tsx` (fa + en) —
  **except** the LLM prompt body, which lives as a constant in the new
  `frontend/lib/translation-prompt.ts` (English by design).
- Positional / visual correctness must hold in **both** `dir="rtl"` (fa,
  default) and `dir="ltr"` (en).
- **No new npm dependencies.** **No frontend test runner** — verification is
  `npm run typecheck` && `npm run lint` plus manual smoke.
- The owner's uncommitted WIP is never edited or committed by these tasks:
  `desktop/scripts/ai_fetch.py`, `desktop/scripts/test_ai_fetch.py`,
  `desktop/src-tauri/src/ai.rs`, `desktop/src-tauri/src/runtime.rs`,
  `desktop/src-tauri/ui/index.html`, `desktop/src-tauri/ui/style.css`,
  `backend/requirements-ai-bundle.txt`, `desktop/scripts/make-ai-bundle.ps1`,
  `desktop/scripts/reset-ai-marker.bat`.
- Backend verification: `cd backend && .venv\Scripts\python.exe manage.py test studio -v 1`.
- **Line-number drift:** the spec's `page.tsx` anchors were captured before
  Task 14 deletes ~100 lines from it. From Task 15 on, locate code by the
  quoted identifiers / class names / i18n keys, not by raw line number.
- Commit **per task** (`v1.0.4: …` message style), after its verification
  passes. Never `git add -A` — the WIP files above must stay uncommitted.

## Review Focus (usability round)

- **RTL/LTR:** watermark picker cells (Task 19); toolbar must survive
  `flex-wrap` on mobile; modal stacking when `AppendPagesModal` opens on top
  of the pages modal (Task 14).
- **Flex chain:** the single-desktop-scrollbar change (Task 14) spans
  `page.tsx` → `CanvasEditor` root → inner scroller; verify the
  `min-h-0`/`h-full` chain end to end at lg+ and below lg.
- **Scope-aware export gates (Task 15):** with scope `current`, a cleaned-ZIP
  must not pass the gate and then die inside `_run_clean_zip`.
- **`include_empty` threading (Task 16):** view → job params → `run_clean` →
  `_inpaint_pages` → `_page_regions`, with the `run_render_text` fallback
  **kept at `False`**.
- **Dead-code sweep** after Finish removal (Task 15) and draft-rect removal
  (Task 18): grep for leftovers before committing.

---

## Task 14: page-list modal + rail removal + single desktop scrollbar (spec T1)

**Files:** `frontend/app/projects/[id]/page.tsx`,
`frontend/components/workspace/CanvasEditor.tsx`, `frontend/lib/i18n.tsx`.

- [ ] **Read first:** the whole grid + rail block in `page.tsx` (grid row at
      `:1409`, `<aside className="group/rail …">` from `:1411` up to
      immediately before the `<section>` at `:1514`), including the jump
      controls (`:1413-1426`) and the full thumbnail-cell markup
      (`:1431-1500` — page-number badge, `translated/blocks` badge, pipeline
      state dots, selected ring, `bust(p.image_url)`, lazy loading). The
      modal's cells must keep **all** of it.
- [ ] **Delete the rail** `<aside>` entirely, plus `railRef`
      (`page.tsx:99`), its `scrollIntoView` effect (`:370-372`) and the
      `max-lg:order-first` filmstrip behavior.
- [ ] **Grid loses column one** (`:1409`):
      `lg:grid-cols-[minmax(0,1fr)_minmax(320px,360px)] xl:grid-cols-[minmax(0,1fr)_380px]`.
- [ ] **Toolbar additions** (toolbar row `:1269-1385`, already `flex-wrap`):
  - [ ] page counter using the same expression the rail had
        (`{t("ws.page")} {i}/{n}` where `i = pages.indexOf(currentPage) + 1`);
  - [ ] a «فهرست صفحات» / "Pages" button (grid-style icon, e.g. `LayoutGrid`)
        with `title`/`aria-label` = the new `ws.pages` key, opening the modal.
- [ ] **Build the modal** on the existing `Modal` (`components/ui.tsx:313`,
      cf. usages at `page.tsx:1846, 1886`):
  - [ ] `pagesOpen` state; title = `ws.pages`;
  - [ ] header also holds the **+ add-pages button** ported from `:1417-1425`
        (`setAppendOpen(true)`, `title`/`aria-label` = `pages.addPages`);
  - [ ] body scrolls **inside** the modal — reuse the
        `max-h-[65vh] overflow-y-auto` idiom at `:1887`;
  - [ ] **verify stacking:** `AppendPagesModal` must render above this modal
        (base `Modal` is `z-[90]` — check `AppendPagesModal`'s own z-index and
        raise it if it is not above 90).
- [ ] **Thumbnail cells:** fixed **112 × 160 px**, grid
      `repeat(auto-fill, 112px)` + gap, image `object-contain` on a dark
      background (no cropping), every badge/dot from the old rail cell ported
      over, `bust(p.image_url)` + lazy loading kept.
- [ ] **Click = close + navigate:** `onClick` → `setSelectedPage(p.page_number)`
      then `onClose()`.
- [ ] **On open**, scroll the selected thumbnail into view with
      `block: "nearest"` (this replaces the deleted `railRef` effect).
- [ ] **Single desktop scrollbar** (spec: the inner image scroller is the only
      scroller at lg+):
  - [ ] `page.tsx:1701` outer wrapper: `overflow-auto` → `overflow-hidden`
        (keep the flex-column layout and padding);
  - [ ] `CanvasEditor.tsx:593` inner scroller: add
        `lg:max-h-none lg:flex-1 lg:min-h-0` so it fills the column exactly;
  - [ ] below lg keep today's `max-h-[75vh]` (mobile keeps natural page
        scroll);
  - [ ] make `CanvasEditor`'s root fill its parent (`h-full` chain) and
        **verify the flex/`min-h-0` chain end to end** — this is the one
        change in this round that can silently break layout.
- [ ] **i18n:** add `ws.pages` (en "Pages" / fa «فهرست صفحات»); reuse existing
      `ws.page`, `pages.addPages`.
- [ ] **Verify:** `npm run typecheck` && `npm run lint`. Manual — at Fit **and**
      at 8× zoom the canvas column shows exactly **one** scrollbar; page
      switching, brush strokes and block drags still land on the right pixels;
      mobile stacks canvas/panel with the modal reachable from the toolbar;
      opening «افزودن صفحات» from inside the pages modal works (stacking).
- [ ] Commit: `v1.0.4: page-list modal, rail removal, single canvas scrollbar`.

---

## Task 15: export scope + variant modal + Finish removal (spec T2 + feature 9)

**Files:** backend `backend/studio/serializers.py`,
`backend/studio/views.py`, `backend/studio/services.py` (+ tests); frontend
`frontend/app/projects/[id]/page.tsx`, `frontend/lib/i18n.tsx`.

### Backend

- [ ] `ApplyParamsSerializer` (`serializers.py:420-429`):
  - [ ] add `page_number = serializers.IntegerField(required=False, allow_null=True, default=None)`;
  - [ ] extend `formats` choices with `"original_zip"`.
- [ ] `views.apply` (`views.py:284-294`): pass
      `"page_number": self._opt_page_number(request)` into the job params.
- [ ] `run_apply` (`services.py:985+`):
  - [ ] filter `pages` by `page_number` when present **before** the
        `clean_zip` dispatch (so a scoped cleaned-ZIP works too);
  - [ ] dispatch `"original_zip"` to a new
        `_run_original_zip(ctx, project, pages, image_format)`.
- [ ] Implement `_run_original_zip`:
  - [ ] package each page's **source** image via `_load_page_image`
        (`services.py:443` — works for both PDF projects and
        `uses_page_sources`) into `<safe_name>_original.zip`;
  - [ ] return the same `files` result shape as `_run_clean_zip` and set
        status DONE;
  - [ ] **no watermark** on the original export (the original is the untouched
        source; cleaned keeps its `watermark_on_cleaned` rule, rendered keeps
        always-on);
  - [ ] **missing-image fallback** (spec builder-call): mirror `run_clean`
        (`services.py:1516-1523`) — `_load_page_image` returns `None` →
        re-render the page from `project.pdf_file` at `config.ocr.dpi` when a
        PDF exists, else raise a clear `RuntimeError` in the same style as
        `run_clean`. Both branches get a test.
- [ ] **Verify the rendered-cache reuse loop** (`services.py:1026-1036`) still
      works with a 1-page list — the writers already take lists, so no other
      per-page change is needed.
- [ ] **Tests** (extend `backend/studio/test_export.py` or a sibling):
  - [ ] a scoped `apply` starts a job carrying `page_number`;
  - [ ] `original_zip` packages only the requested page;
  - [ ] serializer rejects a bad `page_number`;
  - [ ] missing-image fallback: PDF-re-render branch and RuntimeError branch;
  - [ ] existing clean-ZIP tests stay green untouched.

### Frontend

- [ ] **Dropdown = scope only** (`SplitButton` at `:1242-1265`):
  - [ ] `exportScope` state, `"all" | "current"`, default `"all"`;
  - [ ] options `[{value:"all", label: همه صفحات / All pages},
        {value:"current", label: صفحه فعلی / Current page}]`;
  - [ ] `menuLabel` = «محدوده»/"Scope" (new `ws.scope` key);
  - [ ] the **main button opens the export modal** instead of firing the job;
  - [ ] if no page is selected, `current` resolves to the **first** page.
- [ ] **Export modal** — reuse/rename the clean-ZIP image-format modal
      (`:1846-1883`) and its `cleanZipOpen` state:
  - [ ] **variant** segmented control: `rendered` «رندرشده» /
        `cleaned` «تمیزشده» / `original` «اصلی» (reuse `ws.rendered`,
        `ws.cleaned`, `ws.original`);
  - [ ] **format:** rendered → PDF | ZIP | PSD; cleaned → ZIP; original → ZIP;
  - [ ] **image format** (jpg | webp, the existing serializer choices) shown
        only for ZIP variants;
  - [ ] **scope line** showing the dropdown's selection
        (for `current`: «صفحه ۳»);
  - [ ] **«خروجی» button** with readiness gates mirroring today's
        `exportTitle` (`:1204-1212`): rendered → `renderDone`,
        cleaned → `cleanDone`, original → `pages.length > 0`;
  - [ ] **gates are scope-aware:** when scope is `current`, the
        rendered/cleaned checks use the **selected page's**
        `rendered_image_url` / `cleaned_image_url` instead of
        `pages.some(...)` — otherwise a current-page cleaned-ZIP passes the
        gate and then dies in `_run_clean_zip` with "No cleaned pages yet".
- [ ] **Frontend call site:** the modal posts `/apply/` with
      `{formats:[…], image_format, page_number: scope==="current" ? currentPage : undefined}`.
- [ ] **Dead-state sweep:** with the chain gone (below), `exportFormat`'s only
      consumer was the SplitButton and the chain — grep it; if the modal now
      owns format state, **remove `exportFormat`** (`:50-53`,
      `:107`, `:1247-1263`). Same for `cleanZipOpen` if renamed.
- [ ] **Remove the Finish button and its chain** (spec feature 9):
  - [ ] delete the button JSX (`:1342-1370`, comment included);
  - [ ] delete the `chaining` state (`:139`);
  - [ ] delete the Finish-chain section of the job-finish effect
        (`:313-337` — from `if (!chaining) return;` through the
        `toast.chainDone` push) **and** its effect-deps entry (`:337`);
  - [ ] **keep** everything else in that effect: success/error toasts and the
        `autoViewRef` tab auto-switch (`:296-303`);
  - [ ] grep `chaining` and `chainDone` — zero references must remain.
- [ ] **Remove now-dead i18n keys** (grep first to confirm no other usage):
      `ws.finish`, `ws.finishing`, `ws.finishHint` (`i18n.tsx:393-395`) and
      `toast.chainDone` (`:804`).
- [ ] **New i18n keys:** `ws.scope`, `ws.allPages`, `ws.currentPage`,
      `ws.imageFormat`, the «خروجی» submit label, and the variant/scope line
      strings — fa + en.
- [ ] **Verify:** `cd backend && .venv\Scripts\python.exe manage.py test studio -v 1`
      green; `npm run typecheck` && `npm run lint`. Manual — 3 variants ×
      2 scopes in fa and en; gates explain themselves when locked
      (reuse `ws.needClean` / `ws.needRender` / `ws.needTranslate`).
- [ ] Commit: `v1.0.4: export scope+variant modal, original ZIP, Finish removal`.

---

## Task 16: Clean — `include_empty`, confirm dialog, no-op marks cleaned (spec T3)

**Files:** backend `backend/studio/services.py`, `backend/studio/views.py`
(+ tests); frontend `frontend/app/projects/[id]/page.tsx`,
`frontend/lib/i18n.tsx`.

### Backend

- [ ] `views.clean` (`views.py:247-252`) accepts `include_empty` (bool,
      default `False`) in the existing `_opt_*` style → job params.
- [ ] Thread it: job params → `run_clean` → `_inpaint_pages` →
      `_page_regions(p, include_empty)`.
- [ ] Apply the new gate in the **three** places the spec names
      (`services.py:1271` `_page_regions`, `:1347` color-fill fallback,
      `:1590` `run_render_text` fallback):

  ```python
  not b.is_sfx and (b.text.strip() or translations.get(k, "").strip() or include_empty)
  ```

- [ ] **Keep the `is_sfx` skip everywhere** — SFX blocks are never erased and
      never drawn over (consistent with `renderer.py:1186, 1201, 1216`).
- [ ] The `run_render_text` fallback keeps **`include_empty=False`** — empty
      boxes are erased only through an explicitly confirmed Clean.
- [ ] **No-op Clean must still mark pages cleaned:** if the user declines and
      the run ends with `todo` empty (`services.py:1275-1277`), still write the
      cleaned artifact as **cleaned = original** for the in-scope pages, else
      `cleanDone` never becomes true and Render stays locked for
      untranslated-only projects. Log
      `nothing to erase — marking cleaned as original`.
- [ ] **Tests:**
  - [ ] text-but-untranslated non-SFX block **is** in `_page_regions` with
        `include_empty=False`;
  - [ ] completely-empty block excluded with `False`, included with `True`;
  - [ ] SFX never included (either value);
  - [ ] declined clean (`todo` empty) still assigns cleaned = original;
  - [ ] `views.clean` passes `include_empty` through to job params.

### Frontend

- [ ] **Confirm dialog trigger** — pressing **Clean** (toolbar `:1306-1315`)
      or **per-page re-clean** (`:1626-1639`) while untranslated blocks exist:
  - [ ] project-wide trigger: `project.translated_count < project.total_blocks`
        (both already on `project`);
  - [ ] per-page trigger: exact count of current-page blocks with empty
        translation (blocks are in memory);
  - [ ] if everything is translated → **no dialog**, run Clean normally.
- [ ] **Dialog** (a `Modal`): «N بلوک ترجمه ندارند. آن‌ها هم پاک شوند؟» with two
      explicit actions — **«بله، همه»** → `include_empty: true` /
      **«خیر، فقط ترجمه‌شده‌ها»** → `include_empty: false` — plus cancel via
      the modal's X. Per-page shows the exact `N`; project-wide uses
      `total_blocks - translated_count`.
- [ ] The answer is **not persisted** — the owner wants the question at every
      Clean press. (A "don't ask again this session" nicety is optional.)
- [ ] **Frontend gate:** `cleanHasWork` (`page.tsx:1189-1191`) becomes
      `blocks.some((b) => b.block_type !== "sfx") || maskMarks.length > 0`
      — any non-SFX block counts as potential clean work (with confirmation,
      even empty boxes are erasable).
- [ ] **i18n:** dialog title/copy + both action labels, fa + en.
- [ ] **Verify:** backend suite green; `npm run typecheck` && `npm run lint`.
      Manual — a project with untranslated blocks asks and the two answers
      differ; a fully-translated project cleans without a dialog; declining on
      an untranslated-only project still unlocks Render afterwards.
- [ ] Commit: `v1.0.4: clean erases untranslated blocks, asks about empty ones`.

---

## Task 17: zoom fixes + zoom UI (spec T5)

**File:** `frontend/components/workspace/CanvasEditor.tsx`.

- [ ] **Bug A — listener dies after remount.** The native non-passive `wheel`
      listener (`:236-260`) is attached to `canvasScrollRef.current` in an
      effect keyed only on `[imageWidth]`; after the early return at `:557-563`
      remounts the subtree with the same `imageWidth`, the effect never
      re-runs and the new element gets no listener.
  - [ ] hold the scroll element in **state** (`ref={setScrollEl}`);
  - [ ] key the effect on `[scrollEl, imageWidth]`.
- [ ] **Bug B — view jumps on first zoom.** The anchor math (`:249-255`,
      restored at `:262-269`) scales `scrollLeft`-derived offsets by the zoom
      ratio but ignores the `mx-auto` centering at `:614` — wrong while content
      is narrower than the viewport (exactly the Fit → zoomed transition).
  - [ ] measure the image's `getBoundingClientRect()` **before** the zoom, then
        after layout shift `scrollLeft`/`scrollTop` by
        `(oldRect.left - newRect.left)` / `(oldRect.top - newRect.top)` —
        a delta that is correct regardless of centering.
- [ ] **Zoom UI** (toolbar at `:570-589`):
  - [ ] `−` / `+` buttons using the same **1.15** factor and **0.1–8** clamp
        as `:245-247`;
  - [ ] a **percentage readout**;
  - [ ] keep the existing Fit ↔ 100% toggle.
- [ ] **Fit-mode behavior:** the buttons are always active — they operate on
      the **effective** scale `zoom ?? fitScale` (with
      `fitScale = displayedWidth / imageWidth` measured live), so `+` from Fit
      enters a zoomed level exactly like Ctrl+wheel up, and `−` from Fit zooms
      below fit the same way the wheel does; the readout always shows
      `Math.round(effectiveScale * 100)%`.
- [ ] **Verify:** `npm run typecheck` && `npm run lint`. Manual — wheel **and**
      button zoom at Fit↔8×; the cursor stays anchored over the same image
      point; page switching keeps zoom alive; brush/drag coordinates correct
      at every zoom.
- [ ] Commit: `v1.0.4: fix dead wheel listener and zoom anchor, add zoom controls`.

---

## Task 18: double-click creates a block instantly (spec T6)

**File:** `frontend/components/workspace/CanvasEditor.tsx`.

- [ ] `onDoubleClick` (`:654-664`) → immediately call
      `onAddBlock(x, y, x + DRAFT_START_W, y + DRAFT_START_H)` (120 × 50),
      clamped so the box fits inside the image. **One double-click = one
      created, selected block.**
- [ ] **No auto-opening text editor** after creation (owner's explicit
      decision) — the existing `setSelectedBlockId` in `page.tsx:708-709`
      stays as-is.
- [ ] **Delete the draft machinery:**
  - [ ] `draftRect` state (`:162-164`);
  - [ ] the mouse-follow sizing branch (`:465-470`);
  - [ ] the commit branch (`:514-519`);
  - [ ] the dashed draft overlay (`:886-896`);
  - [ ] the `e.button !== 0` early return at `:623` loses its draft role —
        keep it only if it still guards something real, otherwise remove;
  - [ ] no Escape-cancel state remains, because no draft remains.
- [ ] **Unchanged (do not touch):** marquee selection (drag on empty area,
      `:619-630` + `:475-487`), block move/resize (`:411-456`, `:774-802`),
      double-click-a-block = edit text (`:803-807`), history/undo
      (`page.tsx:712-726`).
- [ ] **Copy check:** the hints already say "double-click empty area = new
      box" (`i18n.tsx:481-482` and `guide.editAdd` at `:569-571`) — verify they
      remain accurate; no right-click copy exists to fix.
- [ ] **Verify:** `npm run typecheck` && `npm run lint`; grep `draftRect` →
      zero references. Manual — one double-click creates one block, it is
      selected, it can be moved/resized immediately, undo removes it.
- [ ] Commit: `v1.0.4: double-click creates a block, drop draft-rect flow`.

---

## Task 19: watermark picker RTL fix (spec T7)

**File:** `frontend/components/workspace/WatermarkModal.tsx`.

- [ ] **Root cause (already verified):** the 3×3 picker (`:199-227`)
      auto-flows right-to-left under `dir="rtl"` and `dotAlign` (`:32-40`)
      uses logical `justifySelf: start/end` — so the cell that *looks*
      bottom-right stores `bottom-left`.
- [ ] **Fix:** place the nine cells **explicitly** — every value knows its
      row/column (`WATERMARK_POSITIONS`, `lib/types.ts:60-67`); set
      `gridRow`/`gridColumn` inline per button (physical CSS, from the
      position's index → row/col mapping), and align the dot with **physical**
      CSS (`justify-self: start/end` computed from the value, not from logical
      `start/end`).
- [ ] **Do not touch:** the backend burn math (`services.py:508-524`) and the
      canvas preview (`CanvasEditor.tsx:90-120`, already physical CSS).
- [ ] **Verify:** `backend/studio/test_watermark.py` stays green **untouched**;
      `npm run typecheck` && `npm run lint`. Manual — click every one of the
      nine cells in **fa and en**; preview and exported file must match the
      clicked corner.
- [ ] Commit: `v1.0.4: watermark picker picks the clicked corner in both locales`.

---

## Task 20: auto per-block mask overlay (spec T8)

**Files:** `frontend/lib/types.ts`, `frontend/components/workspace/CanvasEditor.tsx`,
`frontend/app/projects/[id]/page.tsx`, `frontend/lib/i18n.tsx`.

- [ ] Add `text_boxes: number[][][]` to `TextBlock` (`lib/types.ts:93-115`) —
      the API already returns it (`serializers.py:37`) and it already follows
      move/resize (`views.py:554-585` shifts polygons by the bbox delta), so
      **no backend change** is needed.
- [ ] **New overlay layer in the same SVG** (`CanvasEditor.tsx:707-741`,
      `viewBox="0 0 imageWidth imageHeight"` — zoom-safe), **original view
      only**, gated exactly like the manual marks:
  - [ ] for every block, draw its `text_boxes` polygons with a
        **semi-transparent amber** fill (reads as "will be erased"; never
        collides with brush blue or eraser red);
  - [ ] plus a **dashed outline of the block bbox**; blocks with no polygons
        show the bbox only.
- [ ] **Toggle button in the tool row** next to brush/eraser
      (`page.tsx:1569-1591`): «ماسک‌های خودکار» / "Auto masks", state
      persisted in `localStorage` under `vira.showAutoMasks`, **default on**.
- [ ] **Eraser semantics (owner answer الف):** the eraser deletes **manual
      marks only** — automatic masks follow the block and extra erase area
      comes from the brush. Confirm no code path lets the eraser drop auto
      masks; **no backend persistence** of removed auto-masks.
- [ ] **i18n:** toggle label + tooltip, fa + en.
- [ ] **Non-goal:** no simulated/dry-run inpaint ("clean preview") — visibility
      only.
- [ ] **Verify:** `npm run typecheck` && `npm run lint`. Manual — auto masks
      visible on the original page with the toggle on, hidden with it off,
      persisted across reload; moving/resizing a block moves its mask; brush
      adds and eraser removes **manual** marks only; masks correct at zoom.
- [ ] Commit: `v1.0.4: show automatic per-block masks on the original page`.

---

## Task 21: copyable translation prompt in the transfer modal (spec T8)

**Files:** new `frontend/lib/translation-prompt.ts`,
`frontend/app/projects/[id]/page.tsx`, `frontend/lib/i18n.tsx`.

- [ ] Create `frontend/lib/translation-prompt.ts` exporting a single
      `TRANSLATION_PROMPT` constant holding **exactly** the prompt body from
      spec feature 2 (English, ending with the `JSON:` line). Not in the i18n
      dict — it is data the user pastes into an LLM, not UI copy.
- [ ] **Location:** the transfer modal (`page.tsx:1886`, «متن OCR /
      ترجمه‌ها»), as a block directly **under** the export button
      (`:1915-1918`).
- [ ] **UI:** label + a read-only `<pre>`/`<textarea>` showing the prompt +
      a «کپی»/"Copy" button using `navigator.clipboard.writeText` with a
      `document.execCommand("copy")` fallback and a success toast
      («کپی شد»/"Copied").
- [ ] **i18n:** the label, the button and the toast, fa + en (the prompt body
      itself stays English).
- [ ] **Non-goals:** no in-app LLM request, no provider settings, **no change**
      to `serializeOcrText` (`lib/text-transfer.ts:8-16`). The flow stays
      manual: export JSON → copy prompt → paste both into any chatbot → paste
      the answer back → preview → apply.
- [ ] **Verify:** `npm run typecheck` && `npm run lint`. Manual — copy works
      (clipboard + fallback), toast fires, the copied text is byte-identical
      to the constant, fa and en both show the block.
- [ ] Commit: `v1.0.4: copyable translation prompt in the transfer modal`.

---

## Task 22: fold the usability round into the 1.0.4 release

Runs after Task 12's release-notes draft exists (Part V).

- [ ] **Extend the Persian release notes** from Task 12 with this block
      (the spec requires features 4 and 9 to join the 1.0.4 notes; the rest
      covers the round):

  ```markdown
  > **بهبودهای فضای کار (استودیو)**
  > - فهرست صفحات اکنون یک مودال است (دکمهٔ «فهرست صفحات» در نوار ابزار) و
  >   ریل کناری حذف شد؛ ستون بوم فقط یک نوار اسکرول دارد.
  > - خروجی: محدوده (همه صفحات / صفحه فعلی) از منو و «نوع خروجی»
  >   (رندرشده / تمیزشده / اصلی) از مودال انتخاب می‌شود؛ خروجی «اصلی» (ZIP)
  >   اضافه شد.
  > - پاکسازی: بلوک‌هایی که متن دارند اما ترجمه نشده‌اند اکنون همیشه پاک
  >   می‌شوند؛ اگر بلوک کاملاً خالی وجود داشته باشد، هنگام زدن «پاکسازی» از
  >   شما پرسیده می‌شود («بله، همه» / «خیر، فقط ترجمه‌شده‌ها»).
  > - زوم با Ctrl+چرخ همیشه کار می‌کند و دکمه‌های − / + و درصد اندازه به
  >   نوار ابزار اضافه شد.
  > - با دوبار کلیک روی فضای خالی، کادر متنی جدید ساخته می‌شود (بدون باز
  >   شدن خودکار ویرایشگر).
  > - ماسک‌های خودکار تشخیص متن اکنون روی صفحهٔ اصلی دیده می‌شوند
  >   (دکمهٔ «ماسک‌های خودکار» در نوار ابزار).
  > - انتخاب‌گر واترمارک در هر دو زبان فارسی و انگلیسی گوشهٔ درست را
  >   انتخاب می‌کند.
  > - دکمهٔ Finish حذف شد؛ مسیر کار همچنان گام‌به‌گام است:
  >   پاکسازی ← رندر ← خروجی.
  > - مودال انتقال متن، یک پرامپت آمادهٔ ترجمه (قابل کپی) برای استفاده در
  >   چت‌بات‌های بیرونی دارد.
  ```

- [ ] Add the two **accepted consequences** the spec requires (feature 4):
      untranslated bubbles come out **empty** in the rendered output; pages
      already cleaned/rendered keep their cached images until the owner
      re-runs «پاکسازی دوباره» (and then Render).
- [ ] Update the PR description with the usability-round verification notes
      (one scrollbar at Fit and 8×; 3 variants × 2 scopes in fa+en; nine
      watermark cells in fa+en; auto-mask toggle persistence).
- [ ] Run the **full final gate** once more after this round:
  `manage.py test studio -v 1` + `npm run typecheck` + `npm run lint` +
      `cargo test` — then continue with Task 12's build/manifest/publish steps
      exactly as written there, with the merged notes.
- [ ] Commit: `v1.0.4: merge usability-round release notes`.
