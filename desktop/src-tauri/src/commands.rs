//! Tauri command surface exposed to the launcher UI.

use crate::ai;
use crate::services;
use crate::setup;
use crate::state::{Event, SharedState, Snapshot, Stage};
use std::sync::atomic::Ordering;
use std::sync::Mutex;
use tauri::Manager;

#[tauri::command]
pub fn get_snapshot(state: tauri::State<'_, Mutex<SharedState>>) -> Snapshot {
    SharedState::snapshot(&state)
}

#[tauri::command]
pub fn retry_setup(app: tauri::AppHandle) {
    // Reset visible failure state, then rerun the bootstrap pipeline.
    let state = app.state::<Mutex<SharedState>>();
    let guard = state.lock().unwrap();
    guard.failed.store(false, Ordering::SeqCst);
    guard.emit(&Event::new(Stage::Init, "Retrying setup…"));
    drop(guard);
    setup::run_bootstrap(app);
}

#[tauri::command]
pub fn start_studio(app: tauri::AppHandle) {
    services::run_start(app);
}

#[tauri::command]
pub fn install_ai(app: tauri::AppHandle, force: Option<bool>, deep: Option<bool>) {
    ai::install_async(app, force.unwrap_or(false), deep.unwrap_or(false));
}

#[tauri::command]
pub fn full_reset_ai(app: tauri::AppHandle) {
    ai::full_reset_async(app);
}

/// Re-run the OCR health probe after an in-app AI install and push the
/// result to the launcher checklist (the bootstrap row is painted once).
#[tauri::command]
pub fn check_ocr_health(app: tauri::AppHandle) {
    std::thread::spawn(move || {
        let state = app.state::<Mutex<SharedState>>();
        let (payload, secret, bp, fp) = {
            let guard = state.lock().unwrap();
            // Bind inside the block so temporary guards drop before `guard`.
            let quad = (
                guard.payload_root.lock().unwrap().clone(),
                guard.secret_key.lock().unwrap().clone(),
                guard.backend_port.load(Ordering::SeqCst) as u16,
                guard.frontend_port.load(Ordering::SeqCst) as u16,
            );
            quad
        };
        let Some(payload) = payload else { return; };
        let roots = crate::paths::resolve_roots(payload);
        let Some(py) = crate::runtime::python_exe(&roots) else { return; };
        let backend_dir = crate::runtime::backend_dir(&roots);
        let env = crate::runtime::python_env(&roots, &secret, bp, fp);
        let health = crate::ocr::run(&py, &backend_dir, &env);
        crate::paths::append_log_line(&format!(
            "ocr health (post-install): {} ({}) {}",
            health.status, health.reason, health.detail
        ));
        let guard = state.lock().unwrap();
        guard.emit(
            &Event::new(Stage::OcrHealth, crate::ocr::health_line(&health.reason))
                .reason(health.reason.as_str())
                .progress(60),
        );
    });
}

#[tauri::command]
pub fn open_logs(state: tauri::State<'_, Mutex<SharedState>>) {
    let guard = state.lock().unwrap();
    let logs_dir = guard.logs_dir.lock().unwrap().clone();
    if let Some(dir) = logs_dir {
        let _ = std::fs::create_dir_all(&dir);
        // The user asked for the logs folder: opening an Explorer window on
        // their own directory is harmless and admin-free.
        let _ = std::process::Command::new("explorer")
            .arg(dir.as_os_str())
            .status();
    }
}

/// Open an https link from the launcher footer in the user's default browser.
/// Restricted to plain https URLs so the command can never be used to launch
/// file:// or custom-protocol targets.
#[tauri::command]
pub fn open_url(url: String) {
    let url = url.trim();
    if !(url.starts_with("https://") && !url.contains('"') && !url.contains('\\')) {
        return;
    }
    let _ = std::process::Command::new("rundll32")
        .arg("url.dll,FileProtocolHandler")
        .arg(url)
        .output();
}

/// Re-run the release check (the "Check again" affordance on the banner).
#[tauri::command]
pub fn check_update(app: tauri::AppHandle) {
    crate::update::check_async(app);
}

/// Download the new installer into the app data dir, with progress events.
#[tauri::command]
pub fn download_update(app: tauri::AppHandle) {
    crate::update::download_async(app);
}

/// Start the downloaded installer and exit Vira so it can replace files.
#[tauri::command]
pub fn run_update(app: tauri::AppHandle) -> Result<(), String> {
    crate::update::run(app)
}
