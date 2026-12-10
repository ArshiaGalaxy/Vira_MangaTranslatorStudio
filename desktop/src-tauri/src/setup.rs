//! Bootstrap (first-run / every-run preparation) orchestrator.
//!
//! Stages: paths → data dirs → secret → runtimes → python env → ready.
//! Every stage is idempotent; a working environment is detected and reused.

use crate::paths::{append_log_line, resolve_roots};
use crate::runtime;
use crate::state::{AiState, Event, SharedState, Stage};
use crate::ocr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use tauri::Manager;

/// Guards concurrent AI installations.
pub static AI_RUNNING: AtomicBool = AtomicBool::new(false);

fn fail(state: &Mutex<SharedState>, msg: String, detail: Option<String>) {
    let guard = state.lock().unwrap();
    guard.failed.store(true, Ordering::SeqCst);
    let mut ev = Event::new(Stage::Failed, msg).error(true);
    if let Some(d) = detail {
        ev = ev.detail(d);
    }
    guard.emit(&ev);
}

/// Run the whole bootstrap on a worker thread; emits vira://event messages.
pub fn run_bootstrap(app: tauri::AppHandle) {
    std::thread::spawn(move || {
        // Initialize the log file (best effort) before anything else.
        let _ = crate::paths::init_log_file(&crate::paths::vira_home_dir().join("logs"));
        append_log_line("── Vira launching ──");
        let state = app.state::<Mutex<SharedState>>();
        {
            let guard = state.lock().unwrap();
            if !guard.begin_setup() {
                return; // already running
            }
            guard.failed.store(false, Ordering::SeqCst);
            guard.emit(&Event::new(Stage::Init, "Starting Vira…").progress(1));
        }

        let result = (|| -> Result<(), String> {
            // ── Stage: locate payload ──────────────────────────────────────
            {
                let guard = state.lock().unwrap();
                guard.emit(&Event::new(Stage::Paths, "Locating application files"));
            }
            let exe_dir = std::env::current_exe()
                .map_err(|e| format!("cannot resolve executable path: {e}"))?
                .parent()
                .map(|p| p.to_path_buf())
                .unwrap_or_else(|| std::env::temp_dir());
            let resource_dir = app.path().resource_dir().ok();
            let payload = crate::paths::find_payload(&exe_dir, resource_dir.as_deref())
                .ok_or_else(|| {
                    "Application files not found. The installation appears to be damaged — please reinstall Vira.".to_string()
                })?;
            append_log_line(&format!("payload resolved: {}", payload.display()));

            let roots = resolve_roots(payload);
            {
                let guard = state.lock().unwrap();
                *guard.payload_root.lock().unwrap() = Some(roots.payload.clone());
                *guard.site_packages.lock().unwrap() = Some(roots.site_packages.clone());
                guard
                    .emit(&Event::new(Stage::Paths, "Application files found").progress(10));
            }

            // ── Stage: user data dirs ──────────────────────────────────────
            if let Err(e) = std::fs::create_dir_all(&roots.data) {
                return Err(format!("Cannot create data folder {}: {e}", roots.data.display()));
            }
            if let Err(e) = std::fs::create_dir_all(&roots.site_packages) {
                return Err(format!("Cannot create {}: {e}", roots.site_packages.display()));
            }
            let _ = std::fs::create_dir_all(&roots.logs);
            {
                let guard = state.lock().unwrap();
                *guard.data_dir.lock().unwrap() = Some(roots.data.clone());
                *guard.vira_home.lock().unwrap() = Some(roots.vira_home.clone());
                *guard.logs_dir.lock().unwrap() = Some(roots.logs.clone());
                guard.emit(&Event::new(Stage::Data, "Data folder ready").progress(20));
            }
            append_log_line(&format!("data dir: {}", roots.data.display()));

            // ── Stage: secret key ──────────────────────────────────────────
            let secret = crate::paths::resolve_secret_key(&roots.data);
            {
                let guard = state.lock().unwrap();
                *guard.secret_key.lock().unwrap() = secret.clone();
                guard.emit(&Event::new(Stage::Secrets, "Settings stored").progress(30));
            }

            // ── Stage: runtimes ────────────────────────────────────────────
            {
                let guard = state.lock().unwrap();
                guard.emit(&Event::new(Stage::Runtimes, "Checking bundled runtimes").progress(40));
            }
            if let Err(e) = runtime::verify_runtimes(&state.lock().unwrap(), &roots) {
                return Err(format!("Bundled runtime check failed: {e}"));
            }

            // ── Stage: python deps ─────────────────────────────────────────
            {
                let guard = state.lock().unwrap();
                guard.emit(&Event::new(Stage::PythonEnv, "Checking Python libraries").progress(50));
            }
            if let Err(e) = runtime::ensure_python_env(&state.lock().unwrap(), &roots) {
                return Err(format!("Python environment setup failed: {e}"));
            }

            // ── OCR health (spec 6.4): warns, never blocks Start ─────────
            {
                let guard = state.lock().unwrap();
                guard.emit(
                    &Event::new(Stage::OcrHealth, "Checking the OCR engine…")
                        .progress(60),
                );
            }
            {
                // Same environment reads as start_flow; `roots`/`secret` are
                // already resolved above, only the ports come from the atomics.
                let (bp, fp) = {
                    let guard = state.lock().unwrap();
                    (
                        guard.backend_port.load(Ordering::SeqCst) as u16,
                        guard.frontend_port.load(Ordering::SeqCst) as u16,
                    )
                };
                if let Some(py) = runtime::python_exe(&roots) {
                    let backend_dir = runtime::backend_dir(&roots);
                    let env = runtime::python_env(&roots, &secret, bp, fp);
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

            // ── Ready ──────────────────────────────────────────────────────
            {
                let guard = state.lock().unwrap();
                let ai = if runtime::ai_installed(&roots.site_packages, &roots.payload) {
                    AiState::Installed
                } else if roots.site_packages.join(runtime::MARKER_AI).is_file() {
                    // Older install: the marker exists but its generation (or
                    // the model set) is stale. Offer an update, not a reinstall.
                    AiState::UpdateAvailable
                } else {
                    AiState::NotInstalled
                };
                *guard.ai_state.lock().unwrap() = ai;
                guard.emit(&Event::new(Stage::Ready, "Ready — Press Start").progress(100));
            }
            Ok(())
        })();

        let guard = state.lock().unwrap();
        guard.end_setup();
        drop(guard);

        if let Err(e) = result {
            fail(
                &state,
                "Vira could not finish preparing".into(),
                Some(format!("{e}\n\nTip: open the logs folder for details.")),
            );
        }
    });
}
