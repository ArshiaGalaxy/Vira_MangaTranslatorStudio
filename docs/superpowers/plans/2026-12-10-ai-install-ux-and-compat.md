# AI Install UX, Legacy Cleanup and In-App Repair Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Existing AI users get cleaned-up obsolete files and incremental updates, the setup page tells the truth about what Install AI downloads (~540 MB), every AI step shows live progress, the final OCR test is visible, and the README states which machines get all features.

**Architecture:** The launcher (.vira-ai-ok marker) gains a computed *generation fingerprint* over the shipped bundle/asset specs; a best-effort cleanup step removes paddle/torch-era distributions and caches; a repair ladder (Try again → Deep repair → Full reset) runs entirely in-app, with Full reset stopping and restarting studio services through the existing `stopping`/`start_generation` supervisor mechanism. The launcher HTML/JS/CSS gets the new copy, animations and progress details. `ai_warmup.py` already loads the models and runs a test image, so the verify task only surfaces its existing CHECK lines.

**Tech Stack:** Rust (Tauri 2 launcher), vanilla HTML/CSS/JS (launcher UI), Python 3.10 (`ai_fetch.py`, `ai_warmup.py`), PowerShell build script.

**Spec:** `docs/superpowers/specs/2026-12-10-ai-install-ux-and-compat-design.md`

## Global Constraints

- Target platform: Windows 10/11 64-bit x64 only (ARM64 runs under emulation).
- No new Rust crates, no new npm packages. Reuse `sha2` (already used by `update.rs`).
- Launcher UI copy is **English** (owner decision 2026-12-10); the studio frontend is untouched.
- The AI download total is **about 540 MB** (566,356,481 B measured): AI libraries ~200 MB, image-cleanup model ~198 MB, text-reading models ~140 MB, setup helpers ~5 MB. Installed ~541 MB.
- Never ask the user to close the app: the repair ladder is in-app (Try again → Deep repair → Full reset).
- Owner WIP was committed at `3341e5c`; do not revert or rewrite it.
- Gates: `cargo test` in `desktop\src-tauri`; `backend\.venv\Scripts\python.exe manage.py test studio -v 1` in `backend`; `npm run typecheck` and `npm run lint` in `frontend`.
- No push and no GitHub release in this plan: those remain owner-approved actions.

## Review Focus

- A healthy machine must never see "AI update available" every launch: the fingerprint must be stable across runs and line endings (CRLF vs LF).
- `ai_installed` must require the *current* generation, or a stale marker silently disables the only repair button.
- Cleanup must never uninstall a package core needs: only the named obsolete distributions, then re-verify.
- Pruning the wheel cache must never delete a wheel the current environment still uses.
- Full reset must stop the supervisor *before* killing Django (stopping flag + generation bump), or Django is respawned mid-wipe.
- The progress bar must never move backwards between events.

---

### Task 1: AI generation fingerprint for the marker

**Files:**
- Modify: `desktop/src-tauri/src/runtime.rs` (`MARKER_AI` at line 14; `ai_installed_in` at lines 239-261)
- Modify: `desktop/src-tauri/src/ai.rs` (marker write at line 194; marker clear at line 114)
- Modify: `desktop/src-tauri/src/state.rs` (`AiState`, line 31)
- Modify: `desktop/src-tauri/src/setup.rs` (lines 148-156)
- Test: `#[cfg(test)] mod tests` in `runtime.rs`

**Interfaces:**
- Consumes: `MARKER_AI`, `ai_installed(sp: &Path, payload: &Path) -> bool`, `pins_installed`, `required_models`.
- Produces:
  - `pub fn ai_generation(payload: &Path) -> String` — returns `"gen=<16 hex>"`.
  - `pub fn marker_generation(sp: &Path) -> Option<String>` — `None` for a missing or legacy (`ok`) marker.
  - `pub fn ai_generation_matches(sp: &Path, payload: &Path) -> bool`.
  - `AiState::UpdateAvailable` (serialized `update_available`).

- [ ] **Step 1: Write the failing tests** in `runtime.rs`'s test module (use `std::env::temp_dir()` with a unique subdir, like the existing tests):

```rust
fn write_specs(dir: &Path, bundle: &str, assets: &str) -> PathBuf {
    let payload = dir.join("payload");
    let backend = payload.join("backend");
    std::fs::create_dir_all(&backend).unwrap();
    std::fs::write(backend.join("requirements-ai-bundle.txt"), bundle).unwrap();
    std::fs::write(backend.join("requirements-ai-assets.txt"), assets).unwrap();
    payload
}

#[test]
fn generation_is_stable_across_line_endings_and_comments() {
    let dir = std::env::temp_dir().join("vira-gen-unique-1");
    let _ = std::fs::remove_dir_all(&dir);
    let bundle = "u|w.zip|aa\n";
    let assets = "# a comment\n\nhttps://x/m.onnx|m.onnx|bb\n";
    let a = ai_generation(&write_specs(&dir.join("a"), bundle, assets));

    let dir2 = dir.join("b");
    let b = ai_generation(&write_specs(&dir2, "u|w.zip|aa\r\n", "# a comment\r\n\r\nhttps://x/m.onnx|m.onnx|bb\r\n"));
    assert_eq!(a, b, "comments and CRLF must not change the generation");
}

#[test]
fn generation_changes_when_a_pin_changes() {
    let dir = std::env::temp_dir().join("vira-gen-unique-2");
    let _ = std::fs::remove_dir_all(&dir);
    let base = ai_generation(&write_specs(&dir.join("a"), "u|w.zip|aa\n", "u|m.onnx|bb\n"));
    let changed_model = ai_generation(&write_specs(&dir.join("b"), "u|w.zip|aa\n", "u|m.onnx|cc\n"));
    let changed_bundle = ai_generation(&write_specs(&dir.join("c"), "u|w2.zip|aa\n", "u|m.onnx|bb\n"));
    assert_ne!(base, changed_model, "a model-only change must bump the generation");
    assert_ne!(base, changed_bundle);
}

#[test]
fn a_legacy_marker_has_no_generation() {
    let dir = std::env::temp_dir().join("vira-gen-unique-3");
    let sp = dir.join("site-packages");
    std::fs::create_dir_all(&sp).unwrap();
    std::fs::write(sp.join(MARKER_AI), "ok").unwrap();
    assert_eq!(marker_generation(&sp), None);
    std::fs::write(sp.join(MARKER_AI), "gen=0123456789abcdef").unwrap();
    assert_eq!(marker_generation(&sp).as_deref(), Some("gen=0123456789abcdef"));
}
```

- [ ] **Step 2: Run the tests to verify they fail**

Run: `cargo test generation -- --nocapture` (in `desktop\src-tauri`)
Expected: compile error `cannot find function ai_generation`.

- [ ] **Step 3: Implement the generation helpers** in `runtime.rs` next to `MARKER_AI`:

```rust
/// Fingerprint of the AI artifact set this launcher expects.
///
/// Hashes only the meaningful spec lines (comments and blanks stripped, line
/// endings normalized) of the bundle and asset specs, so any wheel or model
/// change bumps it automatically and a comment edit does not.
pub fn ai_generation(payload: &Path) -> String {
    use sha2::{Digest, Sha256};
    let backend = payload.join("backend");
    let mut material = String::new();
    for name in ["requirements-ai-bundle.txt", "requirements-ai-assets.txt"] {
        let text = std::fs::read_to_string(backend.join(name)).unwrap_or_default();
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            material.push_str(line);
            material.push('\n');
        }
    }
    let digest = Sha256::digest(material.as_bytes());
    let hex: String = digest.iter().map(|b| format!("{b:02x}")).collect();
    format!("gen={}", &hex[..16])
}

/// The generation stored in the marker, or `None` for a missing/legacy marker.
pub fn marker_generation(sp: &Path) -> Option<String> {
    let text = std::fs::read_to_string(sp.join(MARKER_AI)).ok()?;
    let text = text.trim();
    text.starts_with("gen=").then(|| text.to_string())
}
```

(The exact hex formatting is the builder's call; the test only requires stability and change detection.)

- [ ] **Step 4: Make `ai_installed_in` require the current generation**

At the top of `ai_installed_in`, replace the marker-existence check with:

```rust
if !sp.is_dir() {
    return false;
}
if marker_generation(sp).as_deref() != Some(ai_generation(payload).as_str()) {
    return false;
}
```

Add this test (builds a fully valid environment, then flips only the marker):

```rust
#[test]
fn ai_installed_rejects_a_legacy_marker() {
    let dir = std::env::temp_dir().join("vira-gen-unique-4");
    let _ = std::fs::remove_dir_all(&dir);
    let sp = dir.join("site-packages");
    let models = dir.join("models");
    std::fs::create_dir_all(sp.join("numpy-2.1.0.dist-info")).unwrap();
    std::fs::create_dir_all(&models).unwrap();
    std::fs::write(models.join("m.onnx"), b"x").unwrap();
    let payload = dir.join("payload");
    std::fs::create_dir_all(payload.join("backend")).unwrap();
    std::fs::write(payload.join("backend/requirements-ai.txt"), "numpy==2.1.0\n").unwrap();
    std::fs::write(payload.join("backend/requirements-ai-assets.txt"), "u|m.onnx|aa\n").unwrap();
    std::fs::write(payload.join("backend/requirements-ai-bundle.txt"), "u|w.zip|bb\n").unwrap();

    std::fs::write(sp.join(MARKER_AI), "ok").unwrap();
    assert!(!ai_installed_in(&sp, &payload, &models), "a legacy marker must not read as installed");

    std::fs::write(sp.join(MARKER_AI), ai_generation(&payload)).unwrap();
    assert!(ai_installed_in(&sp, &payload, &models));
}
```

- [ ] **Step 5: Write and read the generation in `ai.rs`**

Line 194: replace `std::fs::write(sp.join(MARKER_AI), "ok")` with
`std::fs::write(sp.join(MARKER_AI), crate::runtime::ai_generation(&payload))`.
Line 114 (force path) already removes the marker; keep it.

- [ ] **Step 6: Add the `UpdateAvailable` state**

`state.rs`:

```rust
pub enum AiState {
    Unknown,
    NotInstalled,
    UpdateAvailable,
    Installing,
    Installed,
}
```

`setup.rs` (lines 148-156): when `ai_installed` is false but a marker file exists (`runtime::marker_generation(&roots.site_packages).is_some()` or any marker), set `AiState::UpdateAvailable`; when no marker exists, `NotInstalled`; when `ai_installed`, `Installed`.

- [ ] **Step 7: Run the tests**

Run: `cargo test` (in `desktop\src-tauri`)
Expected: all pass (the new tests plus the existing 45).

- [ ] **Step 8: Commit**

```bash
git add desktop/src-tauri/src/runtime.rs desktop/src-tauri/src/ai.rs desktop/src-tauri/src/state.rs desktop/src-tauri/src/setup.rs
git commit -m "feat(launcher): AI install generation fingerprint so updates are detected"
```

---

### Task 2: Obsolete-package cleanup plan and execution

**Files:**
- Modify: `desktop/src-tauri/src/ai.rs` (`run_install` around lines 177-189)
- Test: `#[cfg(test)] mod tests` in `ai.rs`

**Interfaces:**
- Consumes: `proc::run_oneshot` (signature as used by `runtime.rs`), `append_log_line`, `ai_update`, `emit_ai`.
- Produces:
  - `const OBSOLETE_AI: &[&str]` in `ai.rs`.
  - `fn cleanup_plan(installed: &[String], home: &Path) -> CleanupPlan` where
    `struct CleanupPlan { distributions: Vec<String>, dirs: Vec<PathBuf> }`.

- [ ] **Step 1: Write the failing tests**

```rust
#[test]
fn cleanup_plan_lists_only_obsolete_packages() {
    let home = PathBuf::from("C:/Users/x");
    let installed = vec![
        "paddlepaddle".into(), "PaddleX".into(), "torch".into(),
        "paddleocr".into(), "onnxruntime".into(), "numpy".into(),
    ];
    let plan = cleanup_plan(&installed, &home);
    assert_eq!(plan.distributions, vec!["paddlepaddle", "PaddleX", "torch"]);
}

#[test]
fn cleanup_plan_includes_the_paddle_cache_dirs() {
    let plan = cleanup_plan(&[], &PathBuf::from("C:/Users/x"));
    assert!(plan.distributions.is_empty());
    assert_eq!(plan.dirs.len(), 2);
    assert!(plan.dirs[0].ends_with(".paddlex"));
    assert!(plan.dirs[1].ends_with(".paddle"));
}
```

- [ ] **Step 2: Run to verify failure**

Run: `cargo test cleanup_plan` (in `desktop\src-tauri`)
Expected: compile error `cannot find function cleanup_plan`.

- [ ] **Step 3: Implement the pure plan function**

```rust
const OBSOLETE_AI: &[&str] = &[
    "paddlepaddle", "paddlepaddle-gpu", "paddlex", "torch", "torchvision", "torchaudio",
];

#[derive(Debug, Default, PartialEq)]
struct CleanupPlan {
    distributions: Vec<String>,
    dirs: Vec<PathBuf>,
}

fn cleanup_plan(installed: &[String], home: &Path) -> CleanupPlan {
    let distributions = installed
        .iter()
        .filter(|name| {
            let n = name.to_ascii_lowercase();
            OBSOLETE_AI.iter().any(|o| n == *o || n.replace('_', "-") == *o)
        })
        .cloned()
        .collect();
    let dirs = [home.join(".paddlex"), home.join(".paddle")].into_iter().collect();
    CleanupPlan { distributions, dirs }
}
```

The plan always reports both cache dirs; the executor skips the ones that do not exist (so the test needs no temp dirs).

- [ ] **Step 4: Read installed distributions and execute the cleanup**

Add helpers in `ai.rs`:

```rust
/// Distribution names from `*.dist-info` directories (normalized as written).
fn installed_distributions(sp: &Path) -> Vec<String> { /* read_dir, strip ".dist-info", split at the last '-',
    keep the name part (e.g. "paddlepaddle-3.2.0.dist-info" -> "paddlepaddle") */ }

fn cleanup_legacy(app: &AppHandle, state: &tauri::State<'_, Mutex<SharedState>>, py: &PathBuf, sp: &PathBuf, env: &[(String, String)], home: &Path) -> Result<u64, Fail> { /* plan, best-effort pip uninstall, remove dirs, log, return freed bytes */ }
```

Call it in `run_install` immediately before `phase0_fetch`, with an `ai_update` comment `"Removing old AI files…"` and an `emit_ai(..., Some(4))`; a failure only logs (`append_log_line`) and returns 0, never `Err`.

- [ ] **Step 5: Run the tests**

Run: `cargo test` (in `desktop\src-tauri`)
Expected: all pass.

- [ ] **Step 6: Commit**

```bash
git add desktop/src-tauri/src/ai.rs
git commit -m "feat(launcher): remove paddle/torch-era AI files during install"
```

---

### Task 3: Prune the wheel cache after a successful install

**Files:**
- Modify: `desktop/src-tauri/src/ai.rs` (after the marker write, before the final emit)
- Test: `#[cfg(test)] mod tests` in `ai.rs`

**Interfaces:**
- Produces: `fn prune_plan(wheels: &[PathBuf], installed: &HashSet<String>) -> Vec<PathBuf>`; `fn wheel_name_version(wheel: &Path) -> Option<String>`.

- [ ] **Step 1: Write the failing test**

```rust
#[test]
fn prune_plan_keeps_wheels_that_are_installed() {
    let wheels = vec![
        PathBuf::from("c:/w/onnxruntime-1.23.2-cp310-cp310-win_amd64.whl"),
        PathBuf::from("c:/w/paddlepaddle-3.2.0-cp310-cp310-win_amd64.whl"),
        PathBuf::from("c:/w/numpy-2.1.0-cp310-cp310-win_amd64.whl"),
    ];
    let installed: HashSet<String> = ["onnxruntime-1.23.2".into(), "numpy-2.1.0".into()].into();
    let doomed = prune_plan(&wheels, &installed);
    assert_eq!(doomed, vec![PathBuf::from("c:/w/paddlepaddle-3.2.0-cp310-cp310-win_amd64.whl")]);
}

#[test]
fn wheel_name_version_parses_the_filename() {
    assert_eq!(
        wheel_name_version(Path::new("paddlepaddle-3.2.0-cp310-cp310-win_amd64.whl")).as_deref(),
        Some("paddlepaddle-3.2.0")
    );
}
```

- [ ] **Step 2: Run to verify failure**

Run: `cargo test prune_plan wheel_name_version` (in `desktop\src-tauri`)
Expected: compile error.

- [ ] **Step 3: Implement**

`wheel_name_version`: take the file name, strip `.whl`, split at `-`, return `"{name}-{version}"` (first two components). `prune_plan`: filter wheels whose `name-version` is not in `installed`.

- [ ] **Step 4: Execute after success in `run_install`**

After the marker write and before the final `emit`, collect the installed distributions (same `installed_distributions` helper, formatted `name-version` from the `.dist-info` names), delete the doomed wheels, and `append_log_line` the count and freed bytes. Best-effort: ignore delete errors.

- [ ] **Step 5: Run the tests**

Run: `cargo test` (in `desktop\src-tauri`)
Expected: all pass.

- [ ] **Step 6: Commit**

```bash
git add desktop/src-tauri/src/ai.rs
git commit -m "feat(launcher): prune obsolete wheels from the AI cache after install"
```

---

### Task 4: Deep repair (forced reinstall, in-app)

**Files:**
- Modify: `desktop/src-tauri/src/ai.rs` (`install_async`, `run_install`, `phase2_offline_install`)
- Modify: `desktop/src-tauri/src/commands.rs` (`install_ai` signature)
- Modify: `desktop/src-tauri/ui/app.js` (Retry/Deep-repair buttons)

**Interfaces:**
- Consumes: everything from Tasks 2-3.
- Produces: `pub fn install_async(app: AppHandle, force: bool, deep: bool)`; `#[tauri::command] pub fn install_ai(app: tauri::AppHandle, force: Option<bool>, deep: Option<bool>)`.

- [ ] **Step 1: Thread `deep` through**

`install_async(app, force, deep)` → `run_install(&app, force, deep)`. In `run_install`, when `deep`:
- remove the marker (same as force),
- run `cleanup_legacy` with all installed obsolete names (do not filter by "present": the pip uninstall reports missing ones harmlessly),
- pass `force_reinstall = true` to `phase2_offline_install`.

In `phase2_offline_install`, add the parameter `force_reinstall: bool` and push `"--force-reinstall"` to the pip args when true.

- [ ] **Step 2: Update the command**

```rust
#[tauri::command]
pub fn install_ai(app: tauri::AppHandle, force: Option<bool>, deep: Option<bool>) {
    ai::install_async(app, force.unwrap_or(false), deep.unwrap_or(false));
}
```

- [ ] **Step 3: Update the launcher UI**

In `app.js`, the AI failure branch (`case "aiinstall": if (error)`) gains a second button: `Deep repair` invoking `invoke("install_ai", { force: true, deep: true })`. Keep `Retry install` as `{ force: true }`.

- [ ] **Step 4: Verify**

Run: `cargo test` (in `desktop\src-tauri`) → all pass.
Manual: launch the launcher (`build-app` dev run is the owner's flow), force an AI failure (`VIRA_HEALTH_FORCE` is a health hook, not an install hook; instead interrupt the network mid-download), then press Deep repair and confirm the log shows `--force-reinstall` and the cleanup line.

- [ ] **Step 5: Commit**

```bash
git add desktop/src-tauri/src/ai.rs desktop/src-tauri/src/commands.rs desktop/src-tauri/ui/app.js
git commit -m "feat(launcher): deep repair reinstalls the AI set from local wheels"
```

---

### Task 5: Full reset with automatic service restart (in-app)

**Files:**
- Modify: `desktop/src-tauri/src/ai.rs` (`full_reset_async` + `full_reset`)
- Modify: `desktop/src-tauri/src/services.rs` (expose a `stop_for_reset()` helper)
- Modify: `desktop/src-tauri/src/commands.rs` + `desktop/src-tauri/src/main.rs` (register)
- Modify: `desktop/src-tauri/ui/app.js` (Full reset button after a Deep repair failure)

**Interfaces:**
- Consumes: `proc::cleanup_all(&state)`, `SharedState.stopping`, `SharedState.start_generation`, `runtime::ensure_python_env(&guard, &roots)`, `paths::resolve_roots`, `services::run_start(app)`.
- Produces: `pub fn full_reset_async(app: AppHandle)`; `#[tauri::command] pub fn full_reset_ai(app: tauri::AppHandle)`; `pub fn services::stop_for_reset(state: &Mutex<SharedState>)`.

- [ ] **Step 1: Add `stop_for_reset` in `services.rs`**

```rust
/// Stop every studio child for an in-app full reset: mark the shutdown first
/// (so no supervisor restarts Django), invalidate the current generation,
/// then kill the tracked processes.
pub fn stop_for_reset(state: &Mutex<SharedState>) {
    {
        let guard = state.lock().unwrap();
        guard.stopping.store(true, Ordering::SeqCst);
        guard.start_generation.fetch_add(1, Ordering::SeqCst);
    }
    proc::cleanup_all(state);
}
```

- [ ] **Step 2: Implement `full_reset` in `ai.rs`**

Sequence (worker thread, `AI_RUNNING` CAS guard like `install_async`; the worker handles errors with the same `fail(&app, title, detail)` as `install_async`, never `?` outside a Result fn):
1. `services::stop_for_reset(&state)`.
2. Clone `payload_root` and `site_packages` from the state.
3. `let _ = std::fs::remove_dir_all(&sp);` (log the error if any) and `std::fs::create_dir_all(&sp)`.
4. `let roots = crate::paths::resolve_roots(payload);`
5. `let guard = state.lock().unwrap(); runtime::ensure_python_env(&guard, &roots).map_err(...); drop(guard);`
6. `run_install(&app, true, true)` and on `Err((title, detail))` call `fail(&app, title, detail)` and stop.
7. `services::run_start(app.clone());`
8. Emit a final `Event::new(Stage::AiInstall, "Reset complete — restarting the studio")`.

Never hold the state lock across `run_install` (it locks internally) or across `run_start`.

- [ ] **Step 3: Register the command**

`commands.rs`:

```rust
#[tauri::command]
pub fn full_reset_ai(app: tauri::AppHandle) {
    ai::full_reset_async(app);
}
```

`main.rs` `generate_handler!`: add `commands::full_reset_ai,`.

- [ ] **Step 4: UI**

In `app.js`, when a Deep repair attempt fails (`case "aiinstall"` with `error` and deep was requested), show a `Full reset` button. Track the last requested mode in a module variable (`let aiMode = "install"`). On click, confirm with `window.confirm("This will restart the studio. Continue?")`, then `invoke("full_reset_ai")`.

- [ ] **Step 5: Verify**

Run: `cargo test` (in `desktop\src-tauri`) → all pass.
Manual (owner flow): start the studio, break the AI marker, invoke Full reset from the launcher page, confirm the studio processes stop, the installer runs, and the studio page comes back.

- [ ] **Step 6: Commit**

```bash
git add desktop/src-tauri/src/ai.rs desktop/src-tauri/src/services.rs desktop/src-tauri/src/commands.rs desktop/src-tauri/src/main.rs desktop/src-tauri/ui/app.js
git commit -m "feat(launcher): in-app full AI reset with automatic studio restart"
```

---

### Task 6: Honest setup-page copy and size breakdown

**Files:**
- Modify: `desktop/src-tauri/ui/index.html` (AI card, lines 109-127)
- Modify: `desktop/src-tauri/ui/style.css` (only if a new class is needed)

**Interfaces:**
- Consumes: nothing.

- [ ] **Step 1: Replace the AI card copy**

```html
<p id="ai-desc">
  Optional — a one-time download of <b>about 540 MB</b>. Core Vira works fine without it.
  Internet is needed only for this step.
</p>
<details class="ai-breakdown">
  <summary>What is in those 540 MB</summary>
  <ul>
    <li><span>AI libraries</span><b>about 200 MB</b></li>
    <li><span>Image-cleanup model</span><b>about 198 MB</b></li>
    <li><span>Text-reading models</span><b>about 140 MB</b></li>
    <li><span>Setup helpers</span><b>about 5 MB</b></li>
  </ul>
  <p class="ai-note">Already-downloaded files are verified and reused, never fetched twice.</p>
</details>
```

- [ ] **Step 2: Verify**

Run the launcher in dev (`npm`/tauri dev per `desktop/README.md`) and check the card in a browser; no technical model names (PP-OCRv6, paddlepaddle) are visible anywhere in the launcher copy.

- [ ] **Step 2b: Badge for the update state**

In `app.js` `setAiState`, add:

```js
} else if (state === "update_available") {
  els.aiBadge.textContent = "update available";
  els.aiBadge.className = "badge";
  els.installAi.disabled = false;
  els.installAi.textContent = "Update AI";
}
```

and in the snapshot sync (`init`), map `snap.ai_state === "update_available"` to it before the final `else`.

- [ ] **Step 3: Commit**

```bash
git add desktop/src-tauri/ui/index.html desktop/src-tauri/ui/style.css
git commit -m "fix(launcher): honest AI download size and plain-language breakdown"
```

---

### Task 7: Progress details and animations

**Files:**
- Modify: `desktop/src-tauri/ui/app.js` (`renderAi`, `handleMessage`)
- Modify: `desktop/src-tauri/ui/style.css`

**Interfaces:**
- Consumes: the existing `AiProgress` fields (`done`, `total`, `files_done`, `files_total`, `file`, `file_pct`, `file_done`, `file_total`, `saved`, `verified`, `comment`) and `ai_fetch`'s `TOTAL`/`PROGRESS`/`FILE_DONE` protocol.

- [ ] **Step 1: Monotonic overall bar**

In `app.js`, keep a module variable `let lastProgress = 0;` and in `setProgress(p)`:

```js
const v = Math.max(lastProgress, Math.max(0, Math.min(100, Number(p) || 0)));
lastProgress = v;
```

Reset `lastProgress = 0` in the retry handler.

- [ ] **Step 2: Per-file speed and ETA**

In `renderAi`, remember the previous sample (`let lastFileSample = null;`):

```js
const now = performance.now();
if (a.file && a.file_done !== undefined) {
  if (lastFileSample && lastFileSample.file === a.file && now > lastFileSample.t + 400) {
    const bytes = a.file_done - lastFileSample.bytes;
    const speed = bytes / ((now - lastFileSample.t) / 1000);
    const eta = speed > 0 ? (a.file_total - a.file_done) / speed : 0;
    els.aiFilePct.textContent = `${pct}%  ·  ${mb(a.file_done)} / ${mb(a.file_total)}  ·  ${mb(speed)}/s  ·  ${Math.ceil(eta)}s left`;
  }
  lastFileSample = { file: a.file, bytes: a.file_done, t: now };
}
```

Keep `file i of n` in the stats line (`a.files_done`/`a.files_total` already exist) and the saved/verified counts.

- [ ] **Step 3: Shimmer for indeterminate phases**

Add to `style.css`:

```css
@keyframes ai-shimmer { 0% { background-position: 0 0; } 100% { background-position: 40px 0; } }
.progress.indeterminate {
  width: 100% !important;
  background-image: repeating-linear-gradient(115deg, rgba(255,255,255,.18) 0 10px, transparent 10px 20px);
  background-size: 40px 100%;
  animation: ai-shimmer 1.2s linear infinite;
}
```

In `renderAi`, toggle `indeterminate` on `els.aiFileBar`'s parent (`#ai-file .progress`) when `a.file_total` is unknown, and toggle a `busy` class on the active step chip.

- [ ] **Step 4: Verify**

Manual browser check: start an install, confirm the bar never regresses, the file line shows MB/s and seconds left, and the active step pulses while pip phases show the shimmer. `npm run typecheck`/`lint` do not cover the launcher UI; no frontend gate changes.

- [ ] **Step 5: Commit**

```bash
git add desktop/src-tauri/ui/app.js desktop/src-tauri/ui/style.css
git commit -m "feat(launcher): live AI progress details and indeterminate shimmer"
```

---

### Task 8: Surface the final OCR test

**Files:**
- Modify: `desktop/src-tauri/src/ai.rs` (`phase3_prepare_and_verify`, lines 980-1039)
- Modify: `desktop/src-tauri/ui/app.js` (`renderAi` step 4 states)

**Interfaces:**
- Consumes: `friendly_model_line`, `friendly_check_line`, `parse_warmup`, `decide_warmup`.

- [ ] **Step 1: Emit an explicit testing state**

In `phase3_prepare_and_verify`, before `run_proc`, set the comment `"Testing the OCR engine with a sample image…"` and `emit_ai(app, "Testing the OCR engine…", Some(97))`. The existing CHECK-line handler stays (it turns the model/import lines into sentences).

- [ ] **Step 2: Show the result in the panel**

In `app.js` `renderAi`, when `step === 4` and `a.comment` mentions a failure, add the `error` class to the step 4 chip; on success (`aiinstall` with `progress >= 100`), mark step 4 `done` before `setAiMode(false)` runs (the existing success branch).

- [ ] **Step 3: Verify**

Run: `cargo test` (in `desktop\src-tauri`) → all pass.
Manual: break a model file (rename `inference.onnx` in the models dir), press Install AI, and confirm the panel shows the testing state and then a red failure naming the missing file; restore the file and confirm the green success.

- [ ] **Step 4: Commit**

```bash
git add desktop/src-tauri/src/ai.rs desktop/src-tauri/ui/app.js
git commit -m "feat(launcher): show the final OCR test as its own verified step"
```

---

### Task 9: README support matrix

**Files:**
- Modify: `README.md` (Persian, near line 70 and the platform section at 240-244)
- Modify: `README.en.md` (same sections)

**Interfaces:**
- Consumes: the measured numbers in the spec (installer 140 MB, AI download 540 MB, AI installed 541 MB).

- [ ] **Step 1: Add the table to `README.md`**

```markdown
| دستگاه / سیستم | وضعیت | توضیح |
|---|---|---|
| ویندوز ۱۰/۱۱ ۶۴بیتی (x64) | ✅ همهٔ امکانات | پلتفرم پشتیبانی‌شده |
| ویندوز ARM64 | ✅ با شبیه‌سازی x64 | کندتر؛ build بومی در نقشهٔ راه |
| ویندوز ۳۲ بیتی | ⛔ | پشتیبانی نمی‌شود |
| لینوکس / مک | 🔄 فقط از سورس | نصاب دسکتاپ ندارد |

- **پردازنده:** هر CPU مبتنی بر x64. AVX لازم نیست (با AVX سریع‌تر است). از GPU استفاده نمی‌شود و لازم نیست.
- **رم:** ۸ گیگابایت توصیه می‌شود.
- **فضای دیسک:** نصاب ۱۴۰ مگابایت؛ AI حدود ۵۴۰ مگابایت دانلود و حدود ۵۴۱ مگابایت نصب‌شده؛ حدود ۲ گیگابایت فضای آزاد برای فایل‌های کاری در نظر بگیرید.
```

- [ ] **Step 2: Add the same table in English to `README.en.md`**

Keep the same rows and numbers, translated.

- [ ] **Step 3: Verify**

Both files render as valid Markdown; the numbers match the spec table (540/541/140); no claim of GPU support or 32-bit support.

- [ ] **Step 4: Commit**

```bash
git add README.md README.en.md
git commit -m "docs: device and CPU support matrix with disk and RAM guidance"
```

---

### Task 10: Final gate, rebuild and manifest refresh

**Files:**
- Modify: `desktop/version-manifest.json` (sha256, file_size, published_at)

- [ ] **Step 1: Run every gate**

```powershell
cd desktop\src-tauri; cargo test
cd ..\..\backend; .\.venv\Scripts\python.exe manage.py test studio -v 1
cd ..\frontend; npm run typecheck; npm run lint
```

Expected: cargo all pass; backend `OK`; typecheck clean; lint 0 errors (6 pre-existing warnings allowed).

- [ ] **Step 2: Rebuild the installer**

Run: `powershell -ExecutionPolicy Bypass -File desktop\scripts\build-app.ps1`
Expected: `desktop\src-tauri\target\release\bundle\nsis\Vira_1.0.4_x64-setup.exe`.

- [ ] **Step 3: Refresh the manifest**

Update `sha256`, `file_size` and `published_at` from `Get-FileHash` / `(Get-Item ...).Length` / the current UTC time. Keep the release notes from the previous manifest (they already include the usability round) and append one line about the AI install improvements.

- [ ] **Step 4: Run the manual matrix**

- Fresh AI install: all four steps animate, sizes read ~540 MB, final test green.
- Legacy install (old marker `ok` + paddle packages): an update is offered, cleanup runs, only changed files download.
- Offline bundle fallback: rename the bundle cache → per-wheel path still works.
- Failed verify: corrupt a model → red failure naming the file; Deep repair recovers.
- Full reset from a running studio: services stop, reset runs, studio comes back.
- README table checked on a non-AVX machine if one is available.

- [ ] **Step 5: Commit**

```bash
git add desktop/version-manifest.json
git commit -m "v1.0.4: refresh manifest after the AI install UX round"
```
