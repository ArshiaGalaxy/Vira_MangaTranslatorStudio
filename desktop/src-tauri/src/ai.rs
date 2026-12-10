//! AI extras installer — three-phase resumable pipeline.
//!
//!   P0  ai_fetch.py   — Range-resume + SHA-256 download of the pinned big
//!                       wheels (torch, paddlepaddle, …) into a persistent
//!                       cache (`%LOCALAPPDATA%\Vira\ai-cache\wheels`).
//!                       Partial `.part` files survive retries AND app
//!                       restarts; verified files are never re-downloaded.
//!   P1  pip download  — fetches the remaining wheels into the same cache.
//!                       `--find-links` points at the cache so P0's wheels
//!                       (and their metadata) never touch the network again.
//!                       pip `--retries 10` plus an outer backoff loop.
//!   P2  pip install   — fully offline from the cache into site-packages.
//!
//! Failures are classified for the user: network connectivity vs dependency
//! compatibility vs package installation vs SHA-256 verification. The launcher
//! UI re-enables the button as "Retry install"; because the cache persists,
//! retrying never re-downloads verified packages.

use crate::paths::{append_log_line, vira_home_dir};
use crate::proc;
use crate::runtime::MARKER_AI;
use crate::state::{AiProgress, AiState, Event, SharedState, Stage};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::Child;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Emitter, Manager};

/// Outer retry attempts for the pip-managed (small) downloads. Each attempt
/// is a fresh process (fresh %TEMP% — sidesteps pip's Windows resume bug
/// where it crashes with WinError 32 removing its own locked partial) and
/// already-completed wheels are skipped via `--find-links`.
const PHASE1_ATTEMPTS: u32 = 6;
/// pip's own per-request retries (default 5 — raised per requirement #2).
const PIP_RETRIES: &str = "10";
const PIP_TIMEOUT: &str = "60";

/// (user-facing headline, explanatory detail) for the launcher error box.
type Fail = (String, String);

/// Marker detection for "AI extras installed".
pub fn ai_marker_exists(site_packages: &PathBuf) -> bool {
    site_packages.join(MARKER_AI).is_file()
}

/// Run the AI installation in a worker thread that streams progress events.
pub fn install_async(app: AppHandle, force: bool, deep: bool) {
    std::thread::spawn(move || {
        if crate::setup::AI_RUNNING
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            emit_ev(&app, Event::new(Stage::AiInstall, "AI installation already in progress"));
            return;
        }
        if let Err((title, detail)) = run_install(&app, force, deep) {
            fail(&app, title, detail);
        }
        crate::setup::AI_RUNNING.store(false, Ordering::SeqCst);
    });
}

/// A completed install is a no-op unless the user explicitly asked to repair.
fn skip_install(installed: bool, force: bool) -> bool {
    installed && !force
}

fn run_install(app: &AppHandle, force: bool, deep: bool) -> Result<(), Fail> {
    let state = app.state::<Mutex<SharedState>>();
    {
        let guard = state.lock().unwrap();
        if skip_install(*guard.ai_state.lock().unwrap() == AiState::Installed, force) {
            return Ok(());
        }
        guard.failed.store(false, Ordering::SeqCst);
        *guard.stage.lock().unwrap() = Stage::AiInstall;
        *guard.stage_message.lock().unwrap() = "Installing AI libraries…".into();
        *guard.ai_state.lock().unwrap() = AiState::Installing;
        // Step 1 of the launcher's AI panel: we are still resolving what
        // to fetch, so there are no byte counts to show yet.
        let begin = AiProgress {
            step: 1,
            comment: Some(
                "Resolving the package list and measuring download sizes.".into(),
            ),
            ..Default::default()
        };
        *guard.ai_progress.lock().unwrap() = Some(begin.clone());
        guard.emit(
            &Event::new(Stage::AiInstall, "Checking the AI package list…")
                .progress(2)
                .ai(begin),
        );
    }

    let (payload, site_packages) = {
        let guard = state.lock().unwrap();
        // Bind inside the block so temporary mutex guards drop before `guard`.
        let pair = (
            guard.payload_root.lock().unwrap().clone(),
            guard.site_packages.lock().unwrap().clone(),
        );
        pair
    };
    let Some(payload) = payload else {
        return Err(("Installation setup problem".into(), "Application payload not found.".into()));
    };
    let Some(sp) = site_packages else {
        return Err(("Installation setup problem".into(), "Python environment not prepared.".into()));
    };
    if force || deep {
        // A repair must re-run the pipeline: with the old marker in place
        // the AI state would read "installed" even if this attempt fails.
        let _ = std::fs::remove_file(sp.join(MARKER_AI));
        append_log_line("AI repair requested — marker cleared");
    }
    let py = payload.join("runtimes").join("python").join("python.exe");
    if !py.is_file() {
        return Err(("Installation setup problem".into(), "Bundled Python runtime missing.".into()));
    }
    let req = payload.join("backend").join("requirements-ai.txt");
    if !req.is_file() {
        return Err(("Installation setup problem".into(), "requirements-ai.txt missing.".into()));
    }
    let fetcher = payload.join("backend").join("ai_fetch.py");
    if !fetcher.is_file() {
        return Err((
            "Installation setup problem".into(),
            "ai_fetch.py missing from the application payload.".into(),
        ));
    }

    // Effective proxy (env var, else Windows system/WinINET registry).
    // pip never reads the registry — without propagating this, users behind
    // local proxy clients (v2rayN/xray, Clash, …) get dead-DNS failures on
    // every download while their browser works fine. Probe failures fall
    // back to a direct connection (phase 0 reports the proxy it actually
    // uses either way).
    let proxy = match resolve_proxy(app, &state, &py, &fetcher, &payload) {
        Ok(p) => p,
        Err((title, detail)) => {
            append_log_line(&format!("proxy probe failed ({title}): {detail}"));
            None
        }
    };
    let mut env: Vec<(String, String)> = vec![
        ("PYTHONDONTWRITEBYTECODE".into(), "1".into()),
        ("PYTHONNOUSERSITE".into(), "1".into()),
        // The launcher reads child output as UTF-8; Windows pipes would
        // otherwise give Python the ANSI code page and a non-ANSI detail
        // could kill the warmup before it prints RESULT.
        ("PYTHONIOENCODING".into(), "utf-8".into()),
    ];
    if let Some((p, bypass)) = &proxy {
        env.push(("HTTP_PROXY".into(), p.clone()));
        env.push(("HTTPS_PROXY".into(), p.clone()));
        if !bypass.is_empty() {
            // Hosts with working DNS skip the tunnel (both spellings so
            // urllib and requests agree); keep any inherited entries.
            let existing = std::env::var("NO_PROXY")
                .or_else(|_| std::env::var("no_proxy"))
                .unwrap_or_default();
            let merged = if existing.is_empty() {
                bypass.clone()
            } else {
                format!("{existing},{bypass}")
            };
            env.push(("NO_PROXY".into(), merged.clone()));
            env.push(("no_proxy".into(), merged));
        }
        append_log_line(&format!(
            "AI downloads: proxy {p} (direct: {bypass})",
            bypass = if bypass.is_empty() { "none" } else { bypass }
        ));
    }

    let cache = vira_home_dir().join("ai-cache");
    let wheels = cache.join("wheels");
    if let Err(e) = std::fs::create_dir_all(&wheels) {
        return Err((
            "Installation setup problem".into(),
            format!("Cannot create the package cache at {}: {e}", wheels.display()),
        ));
    }

    // Older installs carry paddle/torch-era files the ONNX engine never uses.
    ai_update(app, |a| {
        a.comment = Some("Checking for AI files from an older version…".into());
    });
    let home = std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .unwrap_or_default();
    cleanup_legacy(app, &py, &sp, &payload, &env, &home);

    phase0_fetch(app, &state, &py, &fetcher, &req, &wheels, &payload, &env)?;
    phase1_pip_download(app, &state, &py, &req, &wheels, &payload, &env)?;
    phase2_offline_install(app, &state, &py, &req, &wheels, &sp, &payload, &env, deep)?;
    phase3_prepare_and_verify(app, &state, &py, &payload, &env)?;

    // Success: marker + snapshot state + a progress(100) event so the
    // launcher switches the button to "AI ready" (see ui/app.js).
    append_log_line("AI extras installed successfully");
    std::fs::write(sp.join(MARKER_AI), crate::runtime::ai_generation(&payload))
        .map_err(|e| ("Installation setup problem".into(), format!("Cannot write marker: {e}")))?;
    // Drop wheels the current environment no longer uses (paddle/torch era).
    let installed_nv = installed_name_versions(&sp);
    let cached: Vec<PathBuf> = std::fs::read_dir(&wheels)
        .map(|rd| {
            rd.filter_map(|e| e.ok())
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|x| x == "whl"))
                .collect()
        })
        .unwrap_or_default();
    let doomed = prune_plan(&cached, &installed_nv);
    let mut pruned_bytes = 0u64;
    for wheel in &doomed {
        let size = std::fs::metadata(wheel).map(|m| m.len()).unwrap_or(0);
        if std::fs::remove_file(wheel).is_ok() {
            pruned_bytes += size;
        }
    }
    if !doomed.is_empty() {
        append_log_line(&format!(
            "AI cache: pruned {} obsolete wheels ({:.0} MB)",
            doomed.len(),
            pruned_bytes as f64 / 1_048_576.0
        ));
    }
    let guard = state.lock().unwrap();
    *guard.ai_state.lock().unwrap() = AiState::Installed;
    // `guard` already owns the state lock, so update the panel payload in
    // place rather than going through `ai_update` (which would re-lock it).
    let finished = {
        let mut slot = guard.ai_progress.lock().unwrap();
        if let Some(a) = slot.as_mut() {
            a.step = 4;
            if a.total > 0 {
                a.done = a.total;
            }
            clear_file(a);
            a.comment =
                Some("AI libraries installed — recognition and inpainting are ready.".into());
        }
        slot.clone()
    };
    let mut ev = Event::new(Stage::AiInstall, "AI libraries installed").progress(100);
    if let Some(a) = finished {
        ev = ev.ai(a);
    }
    guard.emit(&ev);
    Ok(())
}

// ── Legacy cleanup: paddle/torch-era files from older installs ──────────────

/// Distributions from the paddle/torch era that the ONNX engine never uses.
/// `paddlex` is deliberately NOT here: the kept `paddleocr` hard-depends on it.
const OBSOLETE_AI: &[&str] = &[
    "paddlepaddle", "paddlepaddle-gpu", "torch", "torchvision", "torchaudio",
];

#[derive(Debug, Default, PartialEq)]
struct CleanupPlan {
    distributions: Vec<String>,
    dirs: Vec<PathBuf>,
}

fn cleanup_plan(installed: &[String], home: &Path) -> CleanupPlan {
    let distributions: Vec<String> = installed
        .iter()
        .filter(|name| {
            let n = name.to_ascii_lowercase().replace('_', "-");
            OBSOLETE_AI.iter().any(|o| n == *o)
        })
        .cloned()
        .collect();
    // Only touch the user's Paddle caches when there is paddle-era evidence
    // (they may belong to a separate Paddle install). The executor skips
    // missing dirs.
    let dirs = if distributions.is_empty() {
        Vec::new()
    } else {
        vec![home.join(".paddlex"), home.join(".paddle")]
    };
    CleanupPlan { distributions, dirs }
}

/// Distribution names from the `*.dist-info` directories in site-packages.
fn installed_distributions(sp: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(sp) else {
        return Vec::new();
    };
    entries
        .filter_map(|e| e.ok())
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let stem = name.strip_suffix(".dist-info")?;
            let (dist, _version) = stem.rsplit_once('-')?;
            Some(dist.to_string())
        })
        .collect()
}

/// Remove the durable install markers after a wipe attempt: a partial wipe
/// (locked files) can leave them behind, and the next `ensure_python_env`
/// would then skip the core reinstall and start a half-empty environment.
fn clear_env_markers(sp: &Path) {
    let _ = std::fs::remove_file(sp.join(crate::runtime::MARKER_CORE));
    let _ = std::fs::remove_file(sp.join(MARKER_AI));
}

fn dir_size(path: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(path) else {
        return 0;
    };
    entries
        .filter_map(|e| e.ok())
        .map(|e| {
            let p = e.path();
            if p.is_dir() {
                dir_size(&p)
            } else {
                e.metadata().map(|m| m.len()).unwrap_or(0)
            }
        })
        .sum()
}

/// Remove paddle/torch-era leftovers. Best-effort: every failure is logged and
/// the install continues; returns the bytes freed from the cache dirs.
fn cleanup_legacy(
    app: &AppHandle,
    py: &Path,
    sp: &Path,
    cwd: &Path,
    env: &[(String, String)],
    home: &Path,
) -> u64 {
    let plan = cleanup_plan(&installed_distributions(sp), home);
    if !plan.distributions.is_empty() {
        append_log_line(&format!(
            "legacy AI cleanup: removing {}",
            plan.distributions.join(", ")
        ));
        let mut args = vec!["-m", "pip", "uninstall", "-y"];
        args.extend(plan.distributions.iter().map(String::as_str));
        match proc::run_oneshot(py, &args, cwd, env, "pip-uninstall") {
            Ok(out) if !out.status.success() => append_log_line(&format!(
                "legacy AI cleanup: pip uninstall exited {} (continuing)",
                out.status
            )),
            Err(e) => append_log_line(&format!(
                "legacy AI cleanup: pip uninstall failed to start: {e} (continuing)"
            )),
            _ => {}
        }
    }
    let mut freed = 0u64;
    for dir in &plan.dirs {
        let size = dir_size(dir);
        if std::fs::remove_dir_all(dir).is_ok() {
            freed += size;
            append_log_line(&format!(
                "legacy AI cleanup: removed {} ({:.0} MB)",
                dir.display(),
                size as f64 / 1_048_576.0
            ));
        }
    }
    if freed > 0 {
        ai_update(app, |a| {
            a.comment = Some(format!(
                "Removed old AI files ({:.0} MB freed).",
                freed as f64 / 1_048_576.0
            ));
        });
    }
    freed
}

/// `name-version` of a wheel filename
/// (`paddlepaddle-3.2.0-cp310-….whl` → `paddlepaddle-3.2.0`).
fn wheel_name_version(wheel: &Path) -> Option<String> {
    let name = wheel.file_name()?.to_str()?.strip_suffix(".whl")?;
    let mut parts = name.split('-');
    Some(format!("{}-{}", parts.next()?, parts.next()?))
}

/// Cached wheels that the current environment no longer uses.
fn prune_plan(wheels: &[PathBuf], installed: &HashSet<String>) -> Vec<PathBuf> {
    wheels
        .iter()
        .filter(|w| {
            wheel_name_version(w)
                .map(|nv| !installed.contains(&nv))
                .unwrap_or(false)
        })
        .cloned()
        .collect()
}

/// `name-version` entries from the `*.dist-info` dirs (same spelling pip uses
/// inside wheel filenames).
fn installed_name_versions(sp: &Path) -> HashSet<String> {
    let Ok(entries) = std::fs::read_dir(sp) else {
        return HashSet::new();
    };
    entries
        .filter_map(|e| e.ok())
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            name.strip_suffix(".dist-info").map(str::to_string)
        })
        .collect()
}

// ── Full reset: wipe, reinstall core + AI, restart the studio ───────────────

/// In-app last resort when Deep repair cannot fix the environment: stop the
/// studio, wipe site-packages, reinstall core and AI from the bundled
/// payload, then start the studio again. No app exit is ever required.
pub fn full_reset_async(app: AppHandle) {
    std::thread::spawn(move || {
        if crate::setup::AI_RUNNING
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            emit_ev(&app, Event::new(Stage::AiInstall, "AI installation already in progress"));
            return;
        }
        if let Err((title, detail)) = full_reset(&app) {
            fail(&app, title, detail);
        }
        crate::setup::AI_RUNNING.store(false, Ordering::SeqCst);
    });
}

fn full_reset(app: &AppHandle) -> Result<(), Fail> {
    let state = app.state::<Mutex<SharedState>>();
    let (payload, sp) = {
        let guard = state.lock().unwrap();
        // Bind inside the block so temporary guards drop before `guard`.
        let pair = (
            guard.payload_root.lock().unwrap().clone(),
            guard.site_packages.lock().unwrap().clone(),
        );
        pair
    };
    let Some(payload) = payload else {
        return Err((
            "Installation setup problem".into(),
            "Application payload not found.".into(),
        ));
    };
    let Some(sp) = sp else {
        return Err((
            "Installation setup problem".into(),
            "Python environment not prepared.".into(),
        ));
    };

    // 1) Stop every studio child first: the supervisor must not resurrect
    // Django while its files are being replaced.
    let stop = "Stopping the studio for a full reset…";
    emit_ai(app, stop, Some(2));
    crate::services::stop_for_reset(&state);

    // 2) Wipe the Python environment.
    append_log_line(&format!("full reset: wiping {}", sp.display()));
    if let Err(e) = std::fs::remove_dir_all(&sp) {
        append_log_line(&format!("full reset: wipe warning: {e}"));
    }
    std::fs::create_dir_all(&sp).map_err(|e| {
        (
            "Reset problem".into(),
            format!("Cannot recreate the Python environment: {e}"),
        )
    })?;
    // A partially wiped tree can keep the markers; without this the core
    // reinstall below would be skipped.
    clear_env_markers(&sp);

    // 3) Reinstall core from the bundled wheels (offline).
    emit_ai(app, "Reinstalling Vira libraries…", Some(5));
    let roots = crate::paths::resolve_roots(payload);
    {
        let guard = state.lock().unwrap();
        crate::runtime::ensure_python_env(&guard, &roots).map_err(|e| {
            (
                "Reset problem".into(),
                format!("Core reinstall failed: {e}"),
            )
        })?;
    }

    // 4) Reinstall AI and verify it.
    run_install(app, true, true)?;

    // 5) Bring the studio back.
    emit_ai(app, "Starting the studio again…", Some(99));
    crate::services::run_start(app.clone());
    emit_ev(
        app,
        Event::new(Stage::AiInstall, "Reset complete — restarting the studio"),
    );
    Ok(())
}

// ── Phase 0: resumable, verified pre-fetch of the pinned wheels ──────────────

/// Ask `ai_fetch.py --print-proxy` for the effective proxy configuration:
/// line 1 = proxy URL (env var first, else the Windows system proxy from
/// the WinINET registry), line 2 = hosts whose DNS resolves directly (they
/// should bypass the tunnel — long transfers are more stable that way).
/// `Ok(None)` = direct connection. Non-fatal: any probe problem falls back
/// to direct and is logged.
fn resolve_proxy(
    app: &AppHandle,
    state: &tauri::State<'_, Mutex<SharedState>>,
    py: &PathBuf,
    fetcher: &PathBuf,
    payload: &PathBuf,
) -> Result<Option<(String, String)>, Fail> {
    let spec = proc::SpawnSpec {
        program: py.clone(),
        args: vec![fetcher.to_string_lossy().into_owned(), "--print-proxy".into()],
        cwd: payload.clone(),
        env: vec![("PYTHONNOUSERSITE".into(), "1".into())],
        label: "ai-proxy".into(),
    };
    let run = run_proc(app, state, &spec, |_app, _line| {})?;
    if !run.ok {
        return Err((
            "Installation setup problem".into(),
            "Could not determine the network proxy configuration.".into(),
        ));
    }
    let lines: Vec<&str> = run
        .lines
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect();
    let val = lines.first().copied().unwrap_or("");
    if val.is_empty() || val.eq_ignore_ascii_case("none") {
        return Ok(None);
    }
    let bypass = lines.get(1).copied().unwrap_or("").to_string();
    Ok(Some((val.to_string(), bypass)))
}

// ── AI panel progress (step chips, byte/file bars, comment line) ────────────

/// Mutate the shared AI progress (no-op when no install is running, so a
/// stray record can never invent numbers the UI would render).
fn ai_update(app: &AppHandle, f: impl FnOnce(&mut AiProgress)) {
    let state = app.state::<Mutex<SharedState>>();
    let guard = state.lock().unwrap();
    let mut slot = guard.ai_progress.lock().unwrap();
    if let Some(info) = slot.as_mut() {
        f(info);
    }
}

/// Push an `AiInstall` event carrying the current AI panel state.
fn emit_ai(app: &AppHandle, message: impl Into<String>, progress: Option<u8>) {
    let info = {
        let state = app.state::<Mutex<SharedState>>();
        let guard = state.lock().unwrap();
        // Bind before the tail so the MutexGuard temporary drops first.
        let snapshot = guard.ai_progress.lock().unwrap().clone();
        snapshot
    };
    let mut ev = Event::new(Stage::AiInstall, message);
    if let Some(p) = progress {
        ev = ev.progress(p);
    }
    if let Some(a) = info {
        ev = ev.ai(a);
    }
    emit_ev(app, ev);
}

/// Drop the in-flight file row (a file finished, or pip reports no bytes).
fn clear_file(a: &mut AiProgress) {
    a.file = None;
    a.file_pct = None;
    a.file_done = None;
    a.file_total = None;
}

fn phase0_fetch(
    app: &AppHandle,
    state: &tauri::State<'_, Mutex<SharedState>>,
    py: &PathBuf,
    fetcher: &PathBuf,
    req: &PathBuf,
    wheels: &PathBuf,
    payload: &PathBuf,
    env: &[(String, String)],
) -> Result<(), Fail> {
    let spec = proc::SpawnSpec {
        program: py.clone(),
        args: vec![
            fetcher.to_string_lossy().into_owned(),
            "--requirements".into(),
            req.to_string_lossy().into_owned(),
            "--dest".into(),
            wheels.to_string_lossy().into_owned(),
            // Direct assets (e.g. the ~200 MB LaMa ONNX model) go into the
            // app data dir, where the engine searches for them. Not wheels:
            // a Core install cannot load them without onnxruntime anyway.
            "--assets".into(),
            payload.join("backend").join("requirements-ai-assets.txt")
                .to_string_lossy().into_owned(),
            "--asset-dest".into(),
            crate::paths::user_data_dir().join("models").to_string_lossy().into_owned(),
            // One-archive wheel bundle: pip resolves nothing over the network
            // when it is present. A failed bundle download only warns.
            "--wheel-bundle".into(),
            payload.join("backend").join("requirements-ai-bundle.txt")
                .to_string_lossy().into_owned(),
        ],
        cwd: payload.clone(),
        env: env.to_vec(),
        label: "ai-fetch".into(),
    };

    let proto_err: Arc<Mutex<Option<Fail>>> = Arc::new(Mutex::new(None));
    let err_slot = Arc::clone(&proto_err);

    let run = run_proc(app, state, &spec, move |app, line| {
        let parts: Vec<&str> = line.split('|').collect();
        match parts.first().copied().unwrap_or("") {
            "PROXY" => {
                if let Some(p) = parts.get(1) {
                    append_log_line(&format!("download proxy: {p}"));
                }
            }
            "TOTAL" => {
                let pending_s = parts.get(1).unwrap_or(&"?");
                let pending: u32 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                let saved: u32 = parts.get(2).and_then(|v| v.parse().ok()).unwrap_or(0);
                let bytes: u64 = parts.get(3).and_then(|v| v.parse().ok()).unwrap_or(0);
                let ok_bytes: u64 = parts.get(4).and_then(|v| v.parse().ok()).unwrap_or(0);
                let msg = if saved > 0 {
                    format!(
                        "Preparing {pending_s} packages — {} total ({saved} already saved)",
                        mb(bytes)
                    )
                } else {
                    format!("Preparing {pending_s} packages — {} to download", mb(bytes))
                };
                // Step 2 becomes active: sizes are known now, so the byte
                // bar starts at what is already on disk instead of at zero
                // (a resumed install must not look like it is regressing).
                let comment = if saved > 0 {
                    format!(
                        "{} is already saved and will be skipped — {} left to fetch.",
                        mb(ok_bytes),
                        mb(bytes.saturating_sub(ok_bytes))
                    )
                } else {
                    format!(
                        "{} to download in total. The OCR engine alone is about 102 MB, and this only happens once.",
                        mb(bytes)
                    )
                };
                ai_update(app, |a| {
                    a.step = 2;
                    a.done = ok_bytes;
                    a.total = bytes;
                    a.saved = saved;
                    a.files_done = saved;
                    a.files_total = saved + pending;
                    clear_file(a);
                    a.comment = Some(comment);
                });
                emit_ai(app, msg, Some(3));
            }
            "PKG" => {
                let (i, n, file) = (parts.get(1), parts.get(2), parts.get(3));
                if let (Some(i), Some(n), Some(f)) = (i, n, file) {
                    ai_update(app, |a| {
                        a.step = 2;
                        a.file = Some(f.to_string());
                        a.file_pct = Some(0);
                        a.file_done = Some(0);
                        a.file_total = None;
                        a.comment = Some(
                            "Every file is checked against its SHA-256 fingerprint before it is kept."
                                .into(),
                        );
                    });
                    emit_ai(app, format!("Downloading ({i}/{n}) {f}"), None);
                }
            }
            "RETRY" => {
                // Requirement #2: visible backoff. "file | attempt | max | delay | reason"
                if let (Some(f), Some(attempt), Some(m), Some(d)) =
                    (parts.get(1), parts.get(2), parts.get(3), parts.get(4))
                {
                    ai_update(app, |a| {
                        a.comment = Some(
                            "Connection trouble — the download resumes where it stopped, and nothing already verified is fetched again."
                                .into(),
                        );
                    });
                    emit_ai(
                        app,
                        format!(
                            "Connection trouble on {f} — retry {attempt}/{m} in {d}s (download resumes)"
                        ),
                        None,
                    );
                }
            }
            "PROGRESS" => {
                // pct | i | n | filename | got | size | done
                //   ^install-wide  ^current file only        ^install-wide
                let pct: u8 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                let idx: u32 = parts.get(2).and_then(|v| v.parse().ok()).unwrap_or(0);
                let n: u32 = parts.get(3).and_then(|v| v.parse().ok()).unwrap_or(0);
                let file = parts.get(4).copied().unwrap_or("package");
                let got: u64 = parts.get(5).and_then(|v| v.parse().ok()).unwrap_or(0);
                let size: u64 = parts.get(6).and_then(|v| v.parse().ok()).unwrap_or(0);
                let done: u64 = parts.get(7).and_then(|v| v.parse().ok()).unwrap_or(0);
                let mut msg = if size > 0 {
                    format!("Downloading ({idx}/{n}) {file} — {} / {} ({pct}%)", mb(got), mb(size))
                } else {
                    format!("Downloading ({idx}/{n}) {file} — {}", mb(got))
                };
                if msg.len() > 160 {
                    msg.truncate(157);
                    msg.push('…');
                }
                let file_pct = if size > 0 {
                    ((got * 100 / size).min(100)) as u8
                } else {
                    0
                };
                ai_update(app, |a| {
                    a.step = 2;
                    if done > 0 {
                        a.done = done;
                    }
                    if a.files_total == 0 {
                        a.files_total = a.saved + n;
                    }
                    a.files_done = a.saved + idx.saturating_sub(1);
                    a.file = Some(file.to_string());
                    a.file_pct = Some(file_pct);
                    a.file_done = Some(got);
                    a.file_total = Some(size);
                    a.comment = Some(
                        "Every file is checked against its SHA-256 fingerprint before it is kept."
                            .into(),
                    );
                });
                let mapped = 2u8.saturating_add(((pct as u32 * 68) / 100) as u8);
                emit_ai(app, msg, Some(mapped));
            }
            "FILE_DONE" => {
                if let Some(f) = parts.get(3) {
                    append_log_line(&format!("verified: {f}"));
                }
                let idx: u32 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                ai_update(app, |a| {
                    a.step = 2;
                    a.verified = a.verified.saturating_add(1);
                    a.files_done = a.saved.saturating_add(idx);
                    clear_file(a);
                    let (done, total) = (a.files_done, a.files_total);
                    a.comment = Some(if total > 0 {
                        format!("{done} of {total} files verified and saved.")
                    } else {
                        format!("{done} files verified and saved.")
                    });
                });
            }
            "ALL_DONE" => {
                ai_update(app, |a| {
                    a.step = 2;
                    clear_file(a);
                    a.comment = Some(
                        "Large packages done — fetching the remaining smaller ones next.".into(),
                    );
                });
                emit_ev(app, Event::new(
                    Stage::AiInstall,
                    "All large packages downloaded and verified",
                ).progress(70));
            }
            "WARN" => {
                if let (Some(p), Some(r)) = (parts.get(1), parts.get(2)) {
                    append_log_line(&format!("fetch warning: {p} — {r}"));
                }
            }
            "BUNDLE_DONE" => {
                let n: u32 = parts.get(1).and_then(|v| v.parse().ok()).unwrap_or(0);
                ai_update(app, |a| {
                    a.step = 2;
                    a.comment = Some(format!(
                        "{n} AI packages unpacked from the single download."
                    ));
                });
                emit_ai(app, format!("AI package bundle ready ({n} packages)"), Some(71));
            }
            "ERR" => {
                let kind = parts.get(1).unwrap_or(&"network");
                let subject = parts.get(2).unwrap_or(&"package");
                let msg = parts[3.min(parts.len() - 1)..].join("|");
                let mut slot = err_slot.lock().unwrap();
                *slot = Some(classify_fetch_error(kind, subject, &msg));
            }
            _ => {}
        }
    })?;

    if let Some(e) = proto_err.lock().unwrap().take() {
        return Err(e);
    }
    if !run.ok {
        // Crashed without a protocol ERR record — classify from captured output.
        return Err(classify_pip(&run.lines));
    }
    Ok(())
}

fn classify_fetch_error(kind: &str, subject: &str, msg: &str) -> Fail {
    let resume_hint = "Press \"Retry install\" — downloads continue where they stopped and already-verified packages are not fetched again.";
    match kind {
        "verify" => (
            format!("Package verification problem — {subject} failed its SHA-256 check"),
            format!("{msg}\n\n{resume_hint}"),
        ),
        "setup" => (
            format!("Installation setup problem — {subject}"),
            format!("{msg}"),
        ),
        _ => (
            format!("Network connectivity problem — {subject} could not be downloaded"),
            format!(
                "{msg}\n\nThe download was interrupted repeatedly. {resume_hint}"
            ),
        ),
    }
}

// ── Phase 1: pip-managed remainder with outer exponential backoff ────────────

fn phase1_pip_download(
    app: &AppHandle,
    state: &tauri::State<'_, Mutex<SharedState>>,
    py: &PathBuf,
    req: &PathBuf,
    wheels: &PathBuf,
    payload: &PathBuf,
    env: &[(String, String)],
) -> Result<(), Fail> {
    let counter = Arc::new(AtomicU32::new(0));
    let mut last_lines: Vec<String> = Vec::new();

    for attempt in 1..=PHASE1_ATTEMPTS {
        // pip publishes no byte sizes for the transitive remainder, so the
        // byte/file rows would freeze on phase-0 numbers — hide them and
        // let the message + comment carry this phase instead.
        ai_update(app, |a| {
            a.step = 2;
            a.total = 0;
            a.files_total = 0;
            clear_file(a);
            a.comment = Some(
                "Fetching the remaining smaller packages — pip reports these without sizes."
                    .into(),
            );
        });
        emit_ai(
            app,
            if attempt == 1 {
                "Fetching the remaining AI packages…".to_string()
            } else {
                format!("Retrying package downloads (attempt {attempt}/{PHASE1_ATTEMPTS})…")
            },
            Some(72),
        );

        let spec = proc::SpawnSpec {
            program: py.clone(),
            args: vec![
                "-m".into(),
                "pip".into(),
                "download".into(),
                "-r".into(),
                req.to_string_lossy().into_owned(),
                "--dest".into(),
                wheels.to_string_lossy().into_owned(),
                "--find-links".into(),
                wheels.to_string_lossy().into_owned(),
                "--retries".into(),
                PIP_RETRIES.into(),
                "--timeout".into(),
                PIP_TIMEOUT.into(),
                "--progress-bar".into(),
                "off".into(),
                // NOTE: `pip download` has no --no-warn-script-location
                // (verified empirically — it exits with "no such option").
            ],
            cwd: payload.clone(),
            env: env.to_vec(),
            label: "pip-ai-dl".into(),
        };

        let n_counter = Arc::clone(&counter);
        let run = run_proc(app, state, &spec, move |app, line| {
            if let Some(rest) = strip_once(line, "Downloading ") {
                let n = n_counter.fetch_add(1, Ordering::Relaxed) + 1;
                // "file.whl (200.8 MB)" — show package + size (requirement #6).
                let pkg = rest.split(" (from").next().unwrap_or(rest).trim();
                let progress = 73u8.saturating_add((n.min(14)) as u8);
                ai_update(app, |a| {
                    a.step = 2;
                    a.comment = Some(
                        "Fetching the remaining smaller packages — each one is still hash-checked before it is kept."
                            .into(),
                    );
                });
                emit_ai(app, format!("Downloading {n}: {pkg}"), Some(progress));
            }
        })?;

        if run.ok {
            ai_update(app, |a| {
                a.step = 2;
                clear_file(a);
                a.comment =
                    Some("All packages downloaded — installing from the local cache next.".into());
            });
            emit_ai(app, "All packages downloaded", Some(88));
            return Ok(());
        }

        let dependency_conflict = is_dependency_failure(&run.lines);
        last_lines = run.lines;
        if dependency_conflict {
            return Err(classify_pip(&last_lines));
        }
        if attempt < PHASE1_ATTEMPTS {
            // 5s, 15s, 45s, 60s, 60s — exponential backoff, capped so a
            // flaky connection can't turn one install into a 20-min wait.
            let delay = (5u64 * 3u64.pow(attempt - 1)).min(60);
            emit_ev(app, Event::new(
                Stage::AiInstall,
                format!("Network trouble — retrying in {delay}s (attempt {attempt}/{PHASE1_ATTEMPTS})…"),
            ).progress(72));
            std::thread::sleep(std::time::Duration::from_secs(delay));
        }
    }
    Err(classify_pip(&last_lines))
}

// ── Phase 2: fully offline install from the verified cache ───────────────────

fn phase2_offline_install(
    app: &AppHandle,
    state: &tauri::State<'_, Mutex<SharedState>>,
    py: &PathBuf,
    req: &PathBuf,
    wheels: &PathBuf,
    site_packages: &PathBuf,
    payload: &PathBuf,
    env: &[(String, String)],
    force_reinstall: bool,
) -> Result<(), Fail> {
    // Step 3: everything is on disk, so no more network — worth saying
    // out loud, since this is the stretch users are most likely to doubt.
    ai_update(app, |a| {
        a.step = 3;
        clear_file(a);
        a.comment = Some(
            "Installing from the local cache — no further network needed. This usually takes about a minute."
                .into(),
        );
    });
    emit_ai(app, "Installing packages…", Some(92));

    let mut pip_args: Vec<String> = vec![
        "-m".into(),
        "pip".into(),
        "install".into(),
        "--no-index".into(),
        "--find-links".into(),
        wheels.to_string_lossy().into_owned(),
        "--target".into(),
        site_packages.to_string_lossy().into_owned(),
        "--no-warn-script-location".into(),
        // --target refuses to replace existing directories without it,
        // so a half-installed package (e.g. an interrupted paddle from
        // v1.0.1) would otherwise survive every repair attempt — pip
        // prints "Specify --upgrade to force replacement" and moves on.
        "--upgrade".into(),
        "-r".into(),
        req.to_string_lossy().into_owned(),
    ];
    if force_reinstall {
        // Deep repair: replace every file even where pip believes the
        // installed version already matches.
        pip_args.push("--force-reinstall".into());
    }
    let spec = proc::SpawnSpec {
        program: py.clone(),
        args: pip_args,
        cwd: payload.clone(),
        env: env.to_vec(),
        label: "pip-ai".into(),
    };

    let counter = Arc::new(AtomicU32::new(0));
    let run = run_proc(app, state, &spec, move |app, line| {
        // pip prints one `Processing <wheel>` line per package while it
        // unpacks the local cache; counting them gives the panel a live
        // "Installing 23: scipy" instead of a frozen bar.
        if let Some(pkg) = wheel_package_name(line) {
            let n = counter.fetch_add(1, Ordering::Relaxed) + 1;
            ai_update(app, |a| {
                a.step = 3;
                a.file = Some(pkg.clone());
                a.file_pct = None;
                a.file_total = None;
                a.comment = Some(format!(
                    "Installing package {n} from the local cache — no download needed."
                ));
            });
            emit_ai(app, format!("Installing {n}: {pkg}"), Some(93));
        } else if line.trim_start().starts_with("Installing collected packages") {
            ai_update(app, |a| {
                a.comment = Some("Unpacking the installed packages…".into());
            });
        }
    })?;
    if run.ok {
        ai_update(app, |a| {
            a.step = 3;
            clear_file(a);
            a.comment = Some(
                "Installed — the engine is unpacking its last files, then AI recognition is ready."
                    .into(),
            );
        });
        emit_ai(app, "Installing packages… done", Some(95));
        return Ok(());
    }
    Err(classify_pip(&run.lines))
}

// ── Failure classification (requirement #8) ──────────────────────────────────

const NETWORK_MARKERS: &[&str] = &[
    "could not fetch",
    "connectionerror",
    "connection refused",
    "newconnectionerror",
    "connectionreseterror",
    "nameresolution",
    "getaddrinfo",
    "incomplete-download",
    "read timed out",
    "timed out",
    "max retries exceeded",
    "temporary failure",
    "proxyerror",
    "sslerror",
    "network is unreachable",
    "winerror 10054",
    "remote end closed connection",
    "connection aborted",
    // pip on Windows crashes like this while resuming a download that was
    // interrupted mid-transfer (it removes its own locked %TEMP% partial) —
    // the root cause is the interrupted network transfer, not the install.
    "winerror 32",
    "being used by another process",
];

const DEPENDENCY_MARKERS: &[&str] = &[
    "resolutionimpossible",
    "conflicting dependencies",
    "conflict is caused by",
    "cannot install",
];

fn is_dependency_failure(lines: &[String]) -> bool {
    let low = lines.join("\n").to_lowercase();
    DEPENDENCY_MARKERS.iter().any(|m| low.contains(m))
}

fn error_excerpt(lines: &[String]) -> String {
    // Prefer lines around "error", else the tail of the output.
    let mut picked: Vec<&str> = Vec::new();
    for (i, l) in lines.iter().enumerate() {
        let low = l.to_lowercase();
        if low.contains("error") || low.contains("failed") {
            for j in i..(i + 3).min(lines.len()) {
                let s: &str = &lines[j];
                if !picked.contains(&s) {
                    picked.push(s);
                }
            }
        }
    }
    if picked.is_empty() {
        picked = lines.iter().rev().take(6).rev().map(|s| s.as_str()).collect();
    }
    let mut text = picked.join("\n");
    if text.len() > 700 {
        text.truncate(697);
        text.push('…');
    }
    text
}

fn classify_pip(lines: &[String]) -> Fail {
    let low = lines.join("\n").to_lowercase();
    let excerpt = error_excerpt(lines);
    if DEPENDENCY_MARKERS.iter().any(|m| low.contains(m)) {
        (
            "Dependency compatibility problem — the AI packages cannot be resolved together".into(),
            format!(
                "{excerpt}\n\nThis is a package-compatibility issue, not a download problem."
            ),
        )
    } else if NETWORK_MARKERS.iter().any(|m| low.contains(m)) {
        (
            "Network connectivity problem — could not fetch the AI packages".into(),
            format!(
                "{excerpt}\n\nCheck your internet connection and press \"Retry install\" — progress already made is kept and verified packages are not re-downloaded."
            ),
        )
    } else {
        (
            "Package installation problem — files were downloaded but installation failed".into(),
            format!(
                "{excerpt}\n\nPress \"Retry install\" to continue from the saved package cache."
            ),
        )
    }
}

// ── Phase 3 output: prepare & verify (ai_warmup.py protocol) ─────────────────

#[derive(Debug, Clone, PartialEq, Eq)]
enum WarmupOutcome {
    Ok,
    Failed { code: String, detail: String },
}

/// Parse the `ai_warmup.py` protocol lines: `CHECK <name> OK|FAIL <detail>`
/// and `RESULT OK|FAIL <code> <detail>`.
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

/// Map a warmup reason code to the launcher's (headline, detail) error box.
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
        _ => (
            "The OCR engine could not start on this computer".into(),
            format!("{detail}\n\n{retry}"),
        ),
    }
}

/// What phase 3 records and decides, kept pure so the marker/health
/// semantics are testable without a Tauri app handle.
#[derive(Debug, PartialEq, Eq)]
struct WarmupDecision {
    health_status: &'static str,
    health_avx: bool,
    health_reason: Option<String>,
    health_detail: Option<String>,
    /// `Some` means the marker must NOT be written.
    failure: Option<Fail>,
}

fn decide_warmup(outcome: &WarmupOutcome, run_ok: bool) -> WarmupDecision {
    match outcome {
        WarmupOutcome::Ok if run_ok => WarmupDecision {
            health_status: "ok",
            health_avx: true,
            health_reason: None,
            health_detail: None,
            failure: None,
        },
        WarmupOutcome::Failed { code, detail } => WarmupDecision {
            health_status: "error",
            health_avx: code != "avx_missing",
            health_reason: Some(code.clone()),
            health_detail: Some(detail.clone()),
            failure: Some(classify_warmup(code, detail)),
        },
        WarmupOutcome::Ok => WarmupDecision {
            health_status: "error",
            health_avx: true,
            health_reason: Some("unknown".into()),
            health_detail: Some("warmup exited with an error".into()),
            failure: Some(classify_warmup(
                "unknown",
                "The verification process exited with an error.",
            )),
        },
    }
}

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

/// Phase 3: warm the PP-OCRv6 models and prove the engine starts, in a child
/// process (a native paddle crash must not take the launcher down).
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

    // The final gate: warmup actually loads the models and runs a sample
    // image, so "verified" means the engine works, not just that files exist.
    ai_update(app, |a| {
        a.comment = Some("Testing the OCR engine with a sample image…".into());
    });
    emit_ai(app, "Testing the OCR engine…", Some(97));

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
        let friendly = friendly_model_line(line).or_else(|| friendly_check_line(line));
        if let Some(text) = friendly {
            ai_update(app, |a| {
                a.comment = Some(text.clone());
            });
            emit_ai(app, text, Some(96));
        }
    })?;

    let decision = decide_warmup(&parse_warmup(&run.lines), run.ok);
    write_health(
        decision.health_status,
        decision.health_avx,
        decision.health_reason.as_deref(),
        decision.health_detail.as_deref(),
    );
    match decision.failure {
        None => {
            ai_update(app, |a| {
                a.comment = Some(
                    "The OCR engine is verified and the PP-OCRv6 models are ready.".into(),
                );
            });
            emit_ai(app, "OCR engine verified", Some(99));
            Ok(())
        }
        Some(fail) => Err(fail),
    }
}

// ── Human-friendly lines for the AI panel ────────────────────────────────────

/// Remove ANSI escape sequences (`\x1b[32m…\x1b[0m`) that PaddleX and pip
/// emit even when their output is piped.
fn strip_ansi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            if chars.peek() == Some(&'[') {
                chars.next();
                for c2 in chars.by_ref() {
                    if c2.is_ascii_alphabetic() {
                        break;
                    }
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Turn a PaddleX model-loading line into one plain sentence, or `None`
/// when the line is engine noise the user should not see.
fn friendly_model_line(raw: &str) -> Option<String> {
    let line = strip_ansi(raw);
    let line = line.trim();
    if line.is_empty() {
        return None;
    }
    let cached = line.contains("Model files already exist");
    if !cached && !line.contains("Creating model") {
        return None;
    }
    let what = if line.contains("PP-OCRv6_medium_det") {
        "text detection"
    } else if line.contains("PP-OCRv6_medium_rec") {
        "text recognition"
    } else if line.contains("textline_ori") {
        "text orientation"
    } else {
        return Some("Preparing the PP-OCRv6 models…".into());
    };
    Some(if cached {
        format!("The {what} model is already downloaded — verifying it…")
    } else {
        format!("Preparing the {what} model…")
    })
}

/// Turn a `CHECK <name> OK|FAIL <detail>` protocol line into a sentence.
fn friendly_check_line(raw: &str) -> Option<String> {
    let rest = raw.trim().strip_prefix("CHECK ")?;
    let mut parts = rest.splitn(2, ' ');
    let name = parts.next().unwrap_or("");
    let tail = parts.next().unwrap_or("").trim();
    let (ok, detail) = if let Some(d) = tail.strip_prefix("OK") {
        (true, d.trim())
    } else if let Some(d) = tail.strip_prefix("FAIL") {
        (false, d.trim())
    } else {
        return None;
    };
    Some(match (name, ok) {
        ("models", true) => "The PP-OCRv6 models are ready.".into(),
        ("models", false) => format!("The PP-OCRv6 models could not be prepared: {detail}"),
        ("avx", true) => "The CPU supports the OCR engine.".into(),
        ("avx", false) => "This CPU cannot run the OCR engine.".into(),
        (n, true) if n.ends_with("_import") => "The OCR libraries loaded correctly.".into(),
        (n, false) if n.ends_with("_import") => {
            format!("The OCR engine could not load: {detail}")
        }
        _ => return None,
    })
}

/// Package name from a pip `Processing <wheel>` line during the offline
/// install, so the panel can show "Installing 23: scipy".
fn wheel_package_name(line: &str) -> Option<String> {
    let rest = line.trim().strip_prefix("Processing ")?;
    let file = rest.split(" (from").next().unwrap_or(rest).trim();
    let base = file.rsplit(['\\', '/']).next().unwrap_or(file);
    let stem = base.strip_suffix(".whl").unwrap_or(base);
    let name = stem.split('-').next().unwrap_or("").trim();
    if name.is_empty() {
        None
    } else {
        Some(name.to_string())
    }
}

// ── Process plumbing ─────────────────────────────────────────────────────────

struct ProcRun {
    ok: bool,
    lines: Vec<String>,
}

/// Spawn a tracked child, log + collect its lines, forward each line to
/// `on_line` as it arrives. Collects at most 1200 lines for classification.
fn run_proc(
    app: &AppHandle,
    state: &tauri::State<'_, Mutex<SharedState>>,
    spec: &proc::SpawnSpec,
    on_line: impl Fn(&AppHandle, &str) + Send + 'static,
) -> Result<ProcRun, Fail> {
    let lines: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let cb = {
        let lines = Arc::clone(&lines);
        let app = app.clone();
        let label = spec.label.clone();
        move |raw: String| {
            append_log_line(&raw);
            let cleaned = strip_label(&raw, &label);
            if let Ok(mut v) = lines.lock() {
                if v.len() < 1200 {
                    v.push(cleaned.to_string());
                }
            }
            on_line(&app, cleaned);
        }
    };

    let mut child: Child = proc::spawn_tracked(spec, cb).map_err(|e| {
        (
            "Installation setup problem".into(),
            format!("Failed to start {}: {e}", spec.label),
        )
    })?;
    {
        let guard = state.lock().unwrap();
        guard
            .spawned
            .lock()
            .unwrap()
            .push(proc::Tracked::new(child.id(), &spec.label));
    }
    let status = child.wait().map_err(|e| {
        (
            "Installation setup problem".into(),
            format!("Waiting for {} failed: {e}", spec.label),
        )
    })?;
    let ok = status.success();
    let captured = lines.lock().map(|v| v.clone()).unwrap_or_default();
    Ok(ProcRun { ok, lines: captured })
}

fn strip_label<'a>(raw: &'a str, label: &str) -> &'a str {
    let with = format!("[{label}] ");
    if let Some(r) = raw.strip_prefix(with.as_str()) {
        return r;
    }
    let err = format!("[{label}:err] ");
    if let Some(r) = raw.strip_prefix(err.as_str()) {
        return r;
    }
    raw
}

fn strip_once<'a>(line: &'a str, prefix: &str) -> Option<&'a str> {
    line.strip_prefix(prefix)
}

fn mb(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / 1_048_576.0)
}

fn emit_ev(app: &AppHandle, ev: Event) {
    let _ = app.emit("vira://event", ev);
}

fn fail(app: &AppHandle, title: String, detail: String) {
    let state = app.state::<Mutex<SharedState>>();
    let guard = state.lock().unwrap();
    guard.emit(
        &Event::new(Stage::AiInstall, title)
            .detail(format!("{detail}\n\nCore Vira features still work without AI extras."))
            .error(true),
    );
    *guard.ai_state.lock().unwrap() = AiState::NotInstalled;
}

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
        assert_eq!(classify_warmup("something_else", "boom").0, "The OCR engine could not start on this computer");
    }

    #[test]
    fn verified_warmup_is_healthy_and_has_no_failure() {
        let d = decide_warmup(&WarmupOutcome::Ok, true);
        assert_eq!(d.health_status, "ok");
        assert!(d.health_avx);
        assert!(d.failure.is_none());
    }

    #[test]
    fn failed_warmup_records_the_reason_and_blocks_the_marker() {
        let d = decide_warmup(
            &WarmupOutcome::Failed {
                code: "models_missing".into(),
                detail: "missing: PP-OCRv6_medium_rec/inference.pdiparams".into(),
            },
            false,
        );
        assert_eq!(d.health_status, "error");
        assert_eq!(d.health_reason.as_deref(), Some("models_missing"));
        assert_eq!(
            d.failure.unwrap().0,
            "The PP-OCRv6 OCR models could not be prepared"
        );
    }

    #[test]
    fn avx_failure_is_recorded_as_avx_false() {
        let d = decide_warmup(
            &WarmupOutcome::Failed { code: "avx_missing".into(), detail: String::new() },
            false,
        );
        assert!(!d.health_avx);
    }

    #[test]
    fn ok_result_with_nonzero_exit_is_a_failure() {
        let d = decide_warmup(&WarmupOutcome::Ok, false);
        assert_eq!(d.health_status, "error");
        assert!(d.failure.is_some());
    }

    #[test]
    fn ansi_codes_are_stripped_from_model_lines() {
        assert_eq!(
            friendly_model_line("\u{1b}[32mCreating model: ('PP-OCRv6_medium_det', None, None)\u{1b}[0m")
                .as_deref(),
            Some("Preparing the text detection model…")
        );
    }

    #[test]
    fn cached_model_lines_say_they_are_being_verified() {
        let line = "Model files already exist. Using cached files. To redownload, please delete the directory manually: `C:\\Users\\x\\.paddlex\\official_models\\PP-OCRv6_medium_rec`";
        assert_eq!(
            friendly_model_line(line).as_deref(),
            Some("The text recognition model is already downloaded — verifying it…")
        );
    }

    #[test]
    fn unknown_model_lines_have_no_friendly_text() {
        assert_eq!(friendly_model_line("ReduceMeanCheckIfOneDNNSupport"), None);
    }

    #[test]
    fn check_lines_become_sentences_with_their_detail() {
        assert_eq!(
            friendly_check_line("CHECK models OK").as_deref(),
            Some("The PP-OCRv6 models are ready.")
        );
        assert_eq!(
            friendly_check_line("CHECK paddle_import OK").as_deref(),
            Some("The OCR libraries loaded correctly.")
        );
        let failed = friendly_check_line("CHECK models FAIL missing: PP-OCRv6_medium_rec/inference.pdiparams")
            .unwrap();
        assert!(failed.contains("missing: PP-OCRv6_medium_rec/inference.pdiparams"), "{failed}");
    }

    #[test]
    fn pip_processing_lines_name_the_package() {
        assert_eq!(
            wheel_package_name(
                "Processing c:\\Users\\x\\Vira\\ai-cache\\wheels\\paddlepaddle-3.2.2-cp310-cp310-win_amd64.whl (from -r requirements-ai.txt (line 4))"
            )
            .as_deref(),
            Some("paddlepaddle")
        );
        assert_eq!(wheel_package_name("Requirement already satisfied: numpy"), None);
    }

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

    #[test]
    fn cleanup_plan_lists_only_obsolete_packages() {
        let home = PathBuf::from("C:/Users/x");
        let installed = vec![
            "paddlepaddle".into(), "PaddleX".into(), "torch".into(),
            "paddleocr".into(), "onnxruntime".into(), "numpy".into(),
        ];
        let plan = cleanup_plan(&installed, &home);
        // paddlex is a hard dependency of the kept paddleocr, so it must stay.
        assert_eq!(plan.distributions, vec!["paddlepaddle", "torch"]);
    }

    #[test]
    fn cleanup_plan_includes_the_paddle_cache_dirs_only_for_a_legacy_install() {
        let home = PathBuf::from("C:/Users/x");
        let legacy = cleanup_plan(&["paddlepaddle".into()], &home);
        assert_eq!(legacy.dirs.len(), 2);
        assert!(legacy.dirs[0].ends_with(".paddlex"));
        assert!(legacy.dirs[1].ends_with(".paddle"));

        // A fresh machine (no paddle-era package) must keep the user's
        // possibly shared Paddle caches.
        let fresh = cleanup_plan(&["onnxruntime".into()], &home);
        assert!(fresh.dirs.is_empty());
    }

    #[test]
    fn env_markers_are_cleared_after_a_wipe_attempt() {
        let dir = std::env::temp_dir().join(format!("vira-markers-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(crate::runtime::MARKER_CORE), "x").unwrap();
        std::fs::write(dir.join(MARKER_AI), "gen=x").unwrap();
        clear_env_markers(&dir);
        assert!(!dir.join(crate::runtime::MARKER_CORE).exists());
        assert!(!dir.join(MARKER_AI).exists());
    }

    #[test]
    fn prune_plan_keeps_wheels_that_are_installed() {
        let wheels = vec![
            PathBuf::from("c:/w/onnxruntime-1.23.2-cp310-cp310-win_amd64.whl"),
            PathBuf::from("c:/w/paddlepaddle-3.2.0-cp310-cp310-win_amd64.whl"),
            PathBuf::from("c:/w/numpy-2.1.0-cp310-cp310-win_amd64.whl"),
        ];
        let installed: HashSet<String> =
            ["onnxruntime-1.23.2".into(), "numpy-2.1.0".into()].into();
        let doomed = prune_plan(&wheels, &installed);
        assert_eq!(
            doomed,
            vec![PathBuf::from("c:/w/paddlepaddle-3.2.0-cp310-cp310-win_amd64.whl")]
        );
    }

    #[test]
    fn wheel_name_version_parses_the_filename() {
        assert_eq!(
            wheel_name_version(Path::new("paddlepaddle-3.2.0-cp310-cp310-win_amd64.whl"))
                .as_deref(),
            Some("paddlepaddle-3.2.0")
        );
        assert_eq!(wheel_name_version(Path::new("not-a-wheel.zip")), None);
    }
}
