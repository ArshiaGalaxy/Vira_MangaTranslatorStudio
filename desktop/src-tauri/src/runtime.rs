//! Runtime environment bootstrap: data dirs, runtime verification, and the
//! offline pip install of core dependencies from bundled wheels.
//!
//! Contract: every stage is idempotent and keyed on durable markers so a
//! *working* environment is detected and reused, never recreated.

use crate::paths::{append_log_line, Roots};
use crate::proc;
use crate::state::{Event, SharedState, Stage};
use std::path::Path;
use std::sync::{Arc, Mutex};

pub const MARKER_CORE: &str = ".vira-core-ok";
pub const MARKER_AI: &str = ".vira-ai-ok";

pub fn python_exe(roots: &Roots) -> Option<std::path::PathBuf> {
    let exe = roots
        .payload
        .join("runtimes")
        .join("python")
        .join("python.exe");
    exe.is_file().then_some(exe)
}

pub fn node_exe(roots: &Roots) -> Option<std::path::PathBuf> {
    let exe = roots.payload.join("runtimes").join("node").join("node.exe");
    exe.is_file().then_some(exe)
}

pub fn backend_dir(roots: &Roots) -> std::path::PathBuf {
    roots.payload.join("backend")
}

/// Location of the Next.js standalone server, if the build is present.
/// Returns `None` when neither layout exists (damaged installation).
pub fn standalone_dir(roots: &Roots) -> Option<std::path::PathBuf> {
    let direct = roots.payload.join("frontend").join(".next").join("standalone");
    if direct.join("server.js").is_file() {
        return Some(direct);
    }
    let fallback = roots.payload.join("frontend").join("standalone");
    fallback.join("server.js").is_file().then_some(fallback)
}

/// Child-process environment for Python one-shots and (superset for) servers.
pub fn python_env(_roots: &Roots, secret: &str, backend_port: u16, frontend_port: u16) -> Vec<(String, String)> {
    vec![
        ("STUDIO_DESKTOP".into(), "1".into()),
        ("STUDIO_BACKEND_PORT".into(), backend_port.to_string()),
        ("STUDIO_FRONTEND_PORT".into(), frontend_port.to_string()),
        ("DJANGO_SETTINGS_MODULE".into(), "backend.settings".into()),
        ("DJANGO_DEBUG".into(), "0".into()),
        ("DJANGO_ALLOWED_HOSTS".into(), "localhost,127.0.0.1".into()),
        ("DJANGO_SECRET_KEY".into(), secret.into()),
        ("PYTHONUNBUFFERED".into(), "1".into()),
        ("PYTHONDONTWRITEBYTECODE".into(), "1".into()),
        ("NEXT_TELEMETRY_DISABLED".into(), "1".into()),
        // Keep the user's PATH out of the equation: runtimes are explicit.
        ("PYTHONNOUSERSITE".into(), "1".into()),
    ]
}

fn wheels_dir(roots: &Roots) -> std::path::PathBuf {
    roots.payload.join("wheels")
}

/// Verify the bundled runtimes are present and functional (cheap probes).
pub fn verify_runtimes(state: &SharedState, roots: &Roots) -> Result<(), String> {
    let py = python_exe(roots)
        .ok_or_else(|| format!("Bundled Python runtime missing (expected {})", roots.payload.join("runtimes\\python\\python.exe").display()))?;
    let node = node_exe(roots)
        .ok_or_else(|| format!("Bundled Node runtime missing (expected {})", roots.payload.join("runtimes\\node\\node.exe").display()))?;

    let env: Vec<(String, String)> = vec![("PYTHONDONTWRITEBYTECODE".into(), "1".into())];
    let out = proc::run_oneshot(&py, &["-c", "import sys; print(sys.version_info[:2])"], roots.payload.as_path(), &env, "python-check")
        .map_err(|e| format!("could not run bundled Python: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "Bundled Python failed to run (code {:?}): {}",
            out.status.code(),
            String::from_utf8_lossy(&out.stderr).chars().take(400).collect::<String>()
        ));
    }
    let version = String::from_utf8_lossy(&out.stdout);
    if !version.contains("(3, 10)") {
        return Err(format!("Bundled Python reported wrong version: {version}"));
    }

    let out = proc::run_oneshot(&node, &["--version"], roots.payload.as_path(), &[], "node-check")
        .map_err(|e| format!("could not run bundled Node: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "Bundled Node failed to run (code {:?})",
            out.status.code()
        ));
    }
    state.emit(&Event::new(Stage::Runtimes, "Runtimes verified (Python 3.10, Node bundled)"));
    Ok(())
}

fn marker_current(marker: &Path, expect_subdir: &str) -> bool {
    marker.is_file() && std::fs::read_to_string(marker)
        .map(|f| f.trim() == expect_subdir)
        .unwrap_or(false)
}

/// Install core Python dependencies offline from bundled wheels into the
/// user-local site-packages. Skipped entirely when the marker exists and the
/// directory is populated — a working environment is never recreated.
/// The interpreter `._pth` is re-asserted on every run regardless (see
/// [`ensure_python_env_with`]).
pub fn ensure_python_env(state: &SharedState, roots: &Roots) -> Result<(), String> {
    ensure_python_env_with(roots, &|ev| state.emit(ev))
}

/// Core of [`ensure_python_env`] with the emitter injected so the
/// marker/patch ordering is testable without a Tauri `AppHandle`.
fn ensure_python_env_with(roots: &Roots, emit: &dyn Fn(&Event)) -> Result<(), String> {
    let sp = &roots.site_packages;
    std::fs::create_dir_all(sp).map_err(|e| format!("cannot create {}: {e}", sp.display()))?;

    let py = python_exe(roots).ok_or("python runtime missing")?;
    // Make pip + site-packages importable for the embedded interpreter.
    // Runs *before* the marker check on purpose: a reinstall restores the
    // pristine `python310._pth` (no `Lib\site-packages`) while the marker
    // still says "prepared", and Install AI runs `python -m pip` before
    // Start ever reaches services.rs — otherwise pip dies with
    // "No module named pip" on every launch after an update.
    crate::paths::patch_python_pth(
        py.parent().unwrap_or_else(|| roots.payload.as_path()),
        &roots.site_packages,
        &backend_dir(roots),
    )
    .map_err(|e| format!("cannot patch python runtime paths: {e}"))?;

    let marker = sp.join(MARKER_CORE);
    // Marker records which backend dir expectation it was prepared for.
    let prepared_for = backend_dir(roots).display().to_string();
    if marker_current(&marker, &prepared_for) {
        emit(&Event::new(Stage::PythonEnv, "Python environment already prepared — reusing"));
        return Ok(());
    }

    let wheels = wheels_dir(roots);
    if !wheels.is_dir() {
        return Err(format!("Bundled wheels directory missing: {}", wheels.display()));
    }

    emit(&Event::new(Stage::PythonEnv, "Preparing Python environment (first run only)"));

    // 1) Bootstrap pip from the bundled get-pip.py + wheels (no network).
    let getpip = roots.payload.join("get-pip.py");
    if !getpip.is_file() {
        return Err(format!("Bundled get-pip.py missing: {}", getpip.display()));
    }
    let env: Vec<(String, String)> = vec![
        ("PYTHONDONTWRITEBYTECODE".into(), "1".into()),
        ("PYTHONNOUSERSITE".into(), "1".into()),
    ];
    let out = proc::run_oneshot(
        &py,
        &[
            getpip.to_string_lossy().as_ref(),
            "--no-index".as_ref(),
            "--find-links".as_ref(),
            wheels.to_string_lossy().as_ref(),
            "--no-warn-script-location".as_ref(),
        ],
        roots.payload.as_path(),
        &env,
        "pip-bootstrap",
    )
    .map_err(|e| format!("pip bootstrap failed to start: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "pip bootstrap failed:\n{}",
            tail(&out, 1200)
        ));
    }

    // 2) Install core requirements --target site-packages (no network).
    let req = backend_dir(roots).join("requirements-core.txt");
    let out = proc::run_oneshot(
        &py,
        &[
            "-m", "pip", "install", "--no-index",
            "--find-links", wheels.to_string_lossy().as_ref(),
            "--target", sp.to_string_lossy().as_ref(),
            "--no-warn-script-location", "--no-compile",
            "--progress-bar", "off",
            "-r", req.to_string_lossy().as_ref(),
        ],
        roots.payload.as_path(),
        &env,
        "pip-core",
    )
    .map_err(|e| format!("pip install failed to start: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "Dependency installation failed:\n{}",
            tail(&out, 2000)
        ));
    }
    std::fs::write(&marker, &prepared_for).map_err(|e| format!("cannot write marker: {e}"))?;
    append_log_line("core python env installed offline from bundled wheels");
    emit(&Event::new(Stage::PythonEnv, "Python environment ready"));
    Ok(())
}

fn tail(out: &std::process::Output, limit: usize) -> String {
    let mut text = format!(
        "stdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    if text.len() > limit {
        text = text.split_off(text.len() - limit);
        text = format!("…{text}");
    }
    text
}

/// Detect whether the AI extras are installed: the marker file written by
/// ai.rs after a successful install AND every model listed in the payload's
/// `requirements-ai-assets.txt` present in the app data models dir.
///
/// The model check matters: the marker alone only proves the pip phases ran
/// once — a deleted (or never-fetched) lama.onnx must not read as
/// "installed" while the badge claims AI tools are ready.
pub fn ai_installed(sp: &Path, payload: &Path) -> bool {
    ai_installed_in(sp, payload, &crate::paths::user_data_dir().join("models"))
}

fn ai_installed_in(sp: &Path, payload: &Path, models_dir: &Path) -> bool {
    if !(sp.is_dir() && sp.join(MARKER_AI).is_file()) {
        return false;
    }
    let spec = payload.join("backend").join("requirements-ai-assets.txt");
    // Fail closed: without the spec we cannot prove the required models are
    // present, so report not-installed (reinstalling surfaces the cause).
    let Ok(text) = std::fs::read_to_string(&spec) else {
        return false;
    };
    required_models(&text)
        .iter()
        .all(|name| models_dir.join(name).is_file())
}

/// Model filenames declared by asset-spec lines `url|filename|sha256`
/// (comments/blank lines skipped — same rules as ai_fetch.py).
fn required_models(spec_text: &str) -> Vec<String> {
    spec_text
        .lines()
        .filter_map(|raw| {
            let line = raw.split('#').next().unwrap_or("").trim();
            if line.is_empty() {
                return None;
            }
            let parts: Vec<&str> = line.split('|').map(str::trim).collect();
            if parts.len() == 3 && parts.iter().all(|p| !p.is_empty()) {
                Some(parts[1].to_string())
            } else {
                // ai_fetch.py fails the install on malformed lines, so a
                // marker implies the spec parsed cleanly; skip defensively.
                None
            }
        })
        .collect()
}

/// Shared emit helper used by long-running orchestrators.
pub type Shared = Arc<Mutex<SharedState>>;

pub fn emit(shared: &Shared, ev: Event) {
    let guard = shared.lock().unwrap();
    guard.emit(&ev);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;

    /// Fresh empty temp dir per test (removed first so reruns are clean).
    fn tmp(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir()
            .join(format!("vira-runtime-test-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_spec(payload: &Path, body: &str) {
        fs::create_dir_all(payload.join("backend")).unwrap();
        fs::write(
            payload.join("backend").join("requirements-ai-assets.txt"),
            body,
        )
        .unwrap();
    }

    const LAMA_SPEC: &str = "https://example.com/lama.onnx|lama.onnx|\
        351e481e287f345b7fbfd026068cfb9ec0c7f24b440e6501458ebe54a833d1a1\n";

    #[test]
    fn installed_requires_marker_and_model() {
        let root = tmp("both");
        let sp = root.join("sp");
        fs::create_dir_all(&sp).unwrap();
        fs::write(sp.join(MARKER_AI), "ok").unwrap();
        let payload = root.join("payload");
        write_spec(&payload, LAMA_SPEC);
        let models = root.join("models");
        fs::create_dir_all(&models).unwrap();
        fs::write(models.join("lama.onnx"), b"onnx-bytes").unwrap();
        assert!(ai_installed_in(&sp, &payload, &models));
    }

    #[test]
    fn marker_without_model_is_not_installed() {
        // The bug: a deleted (or never-fetched) model must not read as
        // "installed" just because the pip marker exists.
        let root = tmp("no-model");
        let sp = root.join("sp");
        fs::create_dir_all(&sp).unwrap();
        fs::write(sp.join(MARKER_AI), "ok").unwrap();
        let payload = root.join("payload");
        write_spec(&payload, LAMA_SPEC);
        let models = root.join("models");
        fs::create_dir_all(&models).unwrap();
        assert!(!ai_installed_in(&sp, &payload, &models));
    }

    #[test]
    fn missing_marker_is_not_installed() {
        let root = tmp("no-marker");
        let sp = root.join("sp");
        fs::create_dir_all(&sp).unwrap();
        let payload = root.join("payload");
        write_spec(&payload, LAMA_SPEC);
        let models = root.join("models");
        fs::create_dir_all(&models).unwrap();
        fs::write(models.join("lama.onnx"), b"onnx-bytes").unwrap();
        assert!(!ai_installed_in(&sp, &payload, &models));
    }

    #[test]
    fn missing_assets_spec_fails_closed() {
        // Without the spec we cannot prove which models are required, so
        // report not-installed instead of trusting the marker alone.
        let root = tmp("no-spec");
        let sp = root.join("sp");
        fs::create_dir_all(&sp).unwrap();
        fs::write(sp.join(MARKER_AI), "ok").unwrap();
        let payload = root.join("payload");
        fs::create_dir_all(payload.join("backend")).unwrap();
        let models = root.join("models");
        fs::create_dir_all(&models).unwrap();
        fs::write(models.join("lama.onnx"), b"onnx-bytes").unwrap();
        assert!(!ai_installed_in(&sp, &payload, &models));
    }

    #[test]
    fn empty_assets_spec_means_no_models_required() {
        let root = tmp("empty-spec");
        let sp = root.join("sp");
        fs::create_dir_all(&sp).unwrap();
        fs::write(sp.join(MARKER_AI), "ok").unwrap();
        let payload = root.join("payload");
        write_spec(&payload, "# no models required\n");
        let models = root.join("models");
        fs::create_dir_all(&models).unwrap();
        assert!(ai_installed_in(&sp, &payload, &models));
    }

    #[test]
    fn every_listed_model_must_exist() {
        let root = tmp("two-models");
        let sp = root.join("sp");
        fs::create_dir_all(&sp).unwrap();
        fs::write(sp.join(MARKER_AI), "ok").unwrap();
        let payload = root.join("payload");
        write_spec(
            &payload,
            "https://example.com/a.onnx|model-a.onnx|aaaa\n\
             https://example.com/b.onnx|model-b.onnx|bbbb\n",
        );
        let models = root.join("models");
        fs::create_dir_all(&models).unwrap();
        fs::write(models.join("model-a.onnx"), b"onnx-bytes").unwrap();
        assert!(!ai_installed_in(&sp, &payload, &models));
        fs::write(models.join("model-b.onnx"), b"onnx-bytes").unwrap();
        assert!(ai_installed_in(&sp, &payload, &models));
    }

    #[test]
    fn current_marker_still_repatches_pth() {
        // A reinstall restores the pristine python310._pth (only
        // python310.zip + "."), while the core marker still reads
        // "prepared". Install AI runs `python -m pip` before Start ever
        // reaches services.rs, so ensure_python_env must re-assert the
        // ._pth even when it short-circuits on the marker — otherwise
        // every pip call dies with "No module named pip".
        let root = tmp("pth-repatch");
        let payload = root.join("payload");
        let py_dir = payload.join("runtimes").join("python");
        fs::create_dir_all(&py_dir).unwrap();
        fs::write(py_dir.join("python.exe"), b"stub").unwrap();
        // Exactly what the shipped payload contains (see build-app.ps1).
        fs::write(py_dir.join("python310._pth"), "python310.zip\n.\n#import site\n").unwrap();
        fs::create_dir_all(payload.join("backend")).unwrap();

        let sp = root.join("site-packages");
        fs::create_dir_all(&sp).unwrap();
        let prepared_for = payload.join("backend").display().to_string();
        fs::write(sp.join(MARKER_CORE), &prepared_for).unwrap();

        let roots = Roots {
            payload,
            data: root.join("data"),
            vira_home: root.join("home"),
            logs: root.join("logs"),
            site_packages: sp,
        };

        ensure_python_env_with(&roots, &|_ev| {}).expect("marker path must succeed");

        let pth = fs::read_to_string(root.join("payload/runtimes/python/python310._pth")).unwrap();
        assert!(
            pth.contains("Lib\\site-packages"),
            "python310._pth must list Lib\\site-packages even when the marker is current, got:\n{pth}"
        );
        assert!(pth.contains("import site"), "_pth must enable site, got:\n{pth}");
    }
}
