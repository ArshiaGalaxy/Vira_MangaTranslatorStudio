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

/// Fingerprint of the AI artifact set this launcher expects.
///
/// Hashes only the meaningful spec lines (comments and blanks stripped, line
/// endings normalized) of the wheel-bundle and model-asset specs, so any
/// wheel or model change bumps it automatically and a comment edit does not.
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
    ensure_python_env_impl(roots, emit, &core_probe)
}

/// Result of the one-shot environment probe.
#[derive(Debug, Clone, PartialEq, Eq)]
enum CoreProbe {
    Ok,
    /// Pillow imports fine but has no Raqm text shaping. NOT fatal: the
    /// renderer falls back to arabic_reshaper + bidi so Persian still renders
    /// joined and in the right order.
    ShapingMissing,
    /// Pillow itself cannot be imported (broken/partial install or missing
    /// native DLL); carries the output.
    PillowBroken(String),
    /// A core backend library (Django stack, numpy/cv2/PyMuPDF/...) cannot be
    /// imported; carries the output.
    BackendBroken(String),
}

/// Probe signature: can `py` run the backend from the prepared
/// `site-packages` (cwd = payload, env = install env)?
type Probe = dyn Fn(&Path, &Path, &[(String, String)]) -> CoreProbe;

/// One interpreter run that checks everything the backend needs from the core
/// dependency set:
/// - the Django stack and every other core library import (numpy, OpenCV,
///   PyMuPDF, psd-tools, bidi, arabic_reshaper, dotenv, requests),
/// - Pillow loads and can actually draw,
/// - Pillow can shape RTL text (Raqm); when it cannot, the renderer falls
///   back to arabic_reshaper + bidi, so that is reported separately and is
///   not fatal.
fn core_probe(py: &Path, cwd: &Path, env: &[(String, String)]) -> CoreProbe {
    // Exit codes: 0 = all good; 3 = imports work but Raqm shaping is missing
    // (fallback handles RTL); 4 = Pillow itself cannot be imported/drawn;
    // 5 = another core library cannot be imported. Digits 3 and 4 stay
    // separate so a broken Pillow is not misreported as "Raqm missing".
    const SCRIPT: &str = "import sys, traceback\n\
        try:\n\
        \x20   import django.apps, rest_framework, corsheaders\n\
        \x20   import numpy, cv2, pymupdf, psd_tools, bidi, arabic_reshaper, dotenv, requests\n\
        except Exception:\n\
        \x20   traceback.print_exc()\n\
        \x20   sys.exit(5)\n\
        try:\n\
        \x20   from PIL import Image, ImageDraw, features\n\
        \x20   ImageDraw.Draw(Image.new('RGB', (2, 2))).point((0, 0), fill=(0, 0, 0))\n\
        except Exception:\n\
        \x20   traceback.print_exc()\n\
        \x20   sys.exit(4)\n\
        ok = False\n\
        try:\n\
        \x20   ok = bool(features.check('raqm'))\n\
        except Exception:\n\
        \x20   traceback.print_exc()\n\
        sys.exit(0 if ok else 3)";
    let out = match proc::run_oneshot(py, &["-c", SCRIPT], cwd, env, "core-probe") {
        Ok(out) => out,
        Err(e) => {
            return CoreProbe::BackendBroken(format!("could not run the bundled Python: {e}"))
        }
    };
    match out.status.code() {
        Some(0) => CoreProbe::Ok,
        Some(3) => CoreProbe::ShapingMissing,
        Some(4) => CoreProbe::PillowBroken(tail(&out, 800)),
        _ => CoreProbe::BackendBroken(tail(&out, 800)),
    }
}

/// Remove every trace of the Pillow distribution before a clean reinstall.
///
/// `pip --target` never uninstalls an older copy: it overwrites files in
/// place and leaves old dist-info folders (and any files the newer build no
/// longer ships) behind. That is how an environment ends up with mixed
/// Pillow files that cannot load or report Raqm. Clearing `PIL` + all
/// `pillow-*.dist-info` entries makes the next offline wheel install
/// deterministic.
fn purge_pillow(sp: &Path) {
    for name in ["PIL", "pillow.libs", "Pillow.libs"] {
        let dir = sp.join(name);
        if dir.is_dir() {
            let _ = std::fs::remove_dir_all(&dir);
        }
    }
    let Ok(entries) = std::fs::read_dir(sp) else {
        return;
    };
    for entry in entries.filter_map(|e| e.ok()) {
        let Some(name) = entry.file_name().into_string().ok() else {
            continue;
        };
        let low = name.to_ascii_lowercase();
        if low.starts_with("pillow-") && low.ends_with(".dist-info") {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

/// Force-reinstall Pillow from the newest wheel we have offline. The AI
/// cache may hold a newer Pillow than the core pin and the AI stack expects
/// it, so its wheels directory is added when present.
fn reinstall_pillow(
    py: &Path,
    roots: &Roots,
    sp: &Path,
    env: &[(String, String)],
) -> Result<(), String> {
    let wheels = wheels_dir(roots);
    let ai_wheels = roots.vira_home.join("ai-cache").join("wheels");
    let mut links = vec![wheels];
    if ai_wheels.is_dir() {
        links.push(ai_wheels);
    }
    let mut args: Vec<String> = vec![
        "-m".into(), "pip".into(), "install".into(), "--no-index".into(),
    ];
    for dir in &links {
        args.push("--find-links".into());
        args.push(dir.to_string_lossy().into_owned());
    }
    args.push("--target".into());
    args.push(sp.to_string_lossy().into_owned());
    for a in [
        "--force-reinstall", "--upgrade", "--no-warn-script-location",
        "--no-compile", "--progress-bar", "off", "Pillow",
    ] {
        args.push(a.into());
    }
    let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let out = proc::run_oneshot(py, &arg_refs, roots.payload.as_path(), env, "pip-pillow-repair")
        .map_err(|e| format!("Pillow repair failed to start: {e}"))?;
    if !out.status.success() {
        return Err(format!("Text shaping repair failed:\n{}", tail(&out, 2000)));
    }
    Ok(())
}

fn ensure_python_env_impl(roots: &Roots, emit: &dyn Fn(&Event), probe: &Probe) -> Result<(), String> {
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

    let env: Vec<(String, String)> = vec![
        ("PYTHONDONTWRITEBYTECODE".into(), "1".into()),
        ("PYTHONNOUSERSITE".into(), "1".into()),
    ];

    let marker = sp.join(MARKER_CORE);
    // Marker records which backend dir expectation it was prepared for.
    let prepared_for = backend_dir(roots).display().to_string();
    if marker_current(&marker, &prepared_for) {
        match probe(&py, roots.payload.as_path(), &env) {
            CoreProbe::Ok => {
                emit(&Event::new(Stage::PythonEnv, "Python environment already prepared — reusing"));
                return Ok(());
            }
            CoreProbe::ShapingMissing => {
                // Pillow works; only Raqm is absent. The renderer's built-in
                // arabic_reshaper + bidi fallback handles RTL, so startup must
                // never be blocked on this (the repair was already attempted
                // before this marker was written).
                append_log_line(
                    "Pillow has no Raqm text shaping — using the arabic_reshaper/bidi fallback",
                );
                emit(&Event::new(
                    Stage::PythonEnv,
                    "Python environment ready — using RTL text-shaping fallback",
                ));
                return Ok(());
            }
            broken => {
                // The marker only proves one install finished; it says
                // nothing about the tree still being intact. Drop it so the
                // reinstall below retries instead of trusting a broken env.
                append_log_line(&format!("core env probe failed ({broken:?}) - reinstalling"));
                let _ = std::fs::remove_file(&marker);
            }
        }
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
            // Same reason as ai.rs phase 2: without --upgrade, pip leaves
            // existing (possibly half-installed) target dirs untouched.
            "--no-warn-script-location", "--no-compile", "--upgrade",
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

    // 3) Verify, then repair. --upgrade never rewrites a package whose
    // version is already satisfied, so a half-installed Django (dist-info
    // present, files missing) survives step 2 untouched. Force-reinstall the
    // backend's own stack in that case: it is small, offline, and its
    // dependency closure (asgiref/sqlparse/tzdata) cannot disturb the AI
    // packages (numpy & co.). --upgrade is required *in addition* to
    // --force-reinstall: with --target, pip refuses to replace existing
    // directories without it and only prints "already exists" warnings.
    let mut verdict = probe(&py, roots.payload.as_path(), &env);
    if matches!(verdict, CoreProbe::BackendBroken(_)) {
        append_log_line(&format!("core env probe failed after install ({verdict:?}) - force-reinstalling the backend stack"));
        emit(&Event::new(Stage::PythonEnv, "Repairing Python libraries"));
        let out = proc::run_oneshot(
            &py,
            &[
                "-m", "pip", "install", "--no-index",
                "--find-links", wheels.to_string_lossy().as_ref(),
                "--target", sp.to_string_lossy().as_ref(),
                "--force-reinstall", "--upgrade",
                "--no-warn-script-location", "--no-compile",
                "--progress-bar", "off",
                "django", "djangorestframework", "django-cors-headers",
            ],
            roots.payload.as_path(),
            &env,
            "pip-core-repair",
        )
        .map_err(|e| format!("pip repair failed to start: {e}"))?;
        if !out.status.success() {
            return Err(format!("Dependency repair failed:\n{}", tail(&out, 2000)));
        }
        verdict = probe(&py, roots.payload.as_path(), &env);
    }
    if matches!(verdict, CoreProbe::BackendBroken(_)) {
        // The targeted Django repair was not enough: another core library
        // (numpy, OpenCV, PyMuPDF, psd-tools, bidi, ...) is partial or
        // missing. Force-reinstall the complete core requirement set from the
        // bundled wheels so every broken piece is restored in one pass. The
        // core pins are compatible with the AI stack (numpy 1.26 is inside
        // paddleocr's >=1.24,<2.4 range), and AI-only packages are untouched.
        append_log_line(&format!(
            "core env probe still failing after Django repair ({verdict:?}) - force-reinstalling all core requirements"
        ));
        emit(&Event::new(Stage::PythonEnv, "Repairing Python libraries"));
        let out = proc::run_oneshot(
            &py,
            &[
                "-m", "pip", "install", "--no-index",
                "--find-links", wheels.to_string_lossy().as_ref(),
                "--target", sp.to_string_lossy().as_ref(),
                "--force-reinstall", "--upgrade",
                "--no-warn-script-location", "--no-compile",
                "--progress-bar", "off",
                "-r", req.to_string_lossy().as_ref(),
            ],
            roots.payload.as_path(),
            &env,
            "pip-core-repair-all",
        )
        .map_err(|e| format!("core library repair failed to start: {e}"))?;
        if !out.status.success() {
            return Err(format!("Dependency repair failed:\n{}", tail(&out, 2000)));
        }
        verdict = probe(&py, roots.payload.as_path(), &env);
    }
    if matches!(verdict, CoreProbe::ShapingMissing | CoreProbe::PillowBroken(_)) {
        // Pillow is partial/broken or lacks Raqm (mixed files from an older
        // install). Reinstall the newest consistent wheel we have.
        append_log_line("text shaping unavailable - force-reinstalling Pillow");
        emit(&Event::new(Stage::PythonEnv, "Repairing text shaping"));
        reinstall_pillow(&py, roots, sp, &env)?;
        verdict = probe(&py, roots.payload.as_path(), &env);
    }
    if matches!(verdict, CoreProbe::ShapingMissing | CoreProbe::PillowBroken(_)) {
        // Still unhealthy after an in-place reinstall: pip --target keeps old
        // dist-info folders and stale files, so wipe every Pillow trace and
        // install a clean copy before deciding the environment is broken.
        append_log_line("Pillow still unhealthy after reinstall - clearing stale Pillow files and retrying");
        purge_pillow(sp);
        reinstall_pillow(&py, roots, sp, &env)?;
        verdict = probe(&py, roots.payload.as_path(), &env);
    }
    match &verdict {
        CoreProbe::Ok => {}
        CoreProbe::ShapingMissing => {
            // Not fatal: the renderer shapes Persian itself (arabic_reshaper
            // + python-bidi, both core deps) when Pillow lacks Raqm.
            append_log_line(
                "Pillow still has no Raqm text shaping after repair — using the arabic_reshaper/bidi fallback",
            );
            emit(&Event::new(
                Stage::PythonEnv,
                "Text shaping fallback enabled",
            ));
        }
        CoreProbe::PillowBroken(e) => {
            return Err(format!("Pillow could not be loaded after reinstalling it:\n{e}"))
        }
        CoreProbe::BackendBroken(e) => {
            return Err(format!("Core Python libraries still cannot be imported after reinstalling them:\n{e}"))
        }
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
/// `requirements-ai-assets.txt` present in the app data models dir AND every
/// pin in the payload's `requirements-ai.txt` present in site-packages.
///
/// Both checks matter: the marker alone only proves the pip phases ran once
/// — against whatever the requirements said at that time. A deleted
/// lama.onnx, or a pin added after the marker was written (onnxruntime),
/// must not read as "installed" while the badge claims AI tools are ready
/// and the launcher disables the only button that could repair it.
pub fn ai_installed(sp: &Path, payload: &Path) -> bool {
    ai_installed_in(sp, payload, &crate::paths::user_data_dir().join("models"))
}

fn ai_installed_in(sp: &Path, payload: &Path, models_dir: &Path) -> bool {
    if !sp.is_dir() {
        return false;
    }
    // A marker from an older bundle/model set must not read as installed:
    // otherwise the only repair button stays disabled. Legacy markers ("ok")
    // have no generation and fail here too.
    if marker_generation(sp).as_deref() != Some(ai_generation(payload).as_str()) {
        return false;
    }
    let backend = payload.join("backend");
    // Fail closed on both payload files: without them we cannot prove the
    // installed state, so report not-installed (reinstalling surfaces the
    // cause).
    let Ok(req_text) = std::fs::read_to_string(backend.join("requirements-ai.txt"))
    else {
        return false;
    };
    if !pins_installed(sp, &req_text) {
        return false;
    }
    let Ok(text) = std::fs::read_to_string(backend.join("requirements-ai-assets.txt"))
    else {
        return false;
    };
    required_models(&text)
        .iter()
        .all(|name| models_dir.join(name).is_file())
}

/// True when every `name==version` pin in `requirements-ai.txt` has its
/// dist-info directory in `site-packages`.
///
/// The marker alone only proves the pip phases ran *once* — against
/// whatever the requirements file said at that time. A pin added later
/// (onnxruntime, Nov 10) leaves the marker valid while the package is
/// missing, which read as "installed" with no way to repair (the launcher
/// disables Install AI once installed).
fn pins_installed(sp: &Path, requirements: &str) -> bool {
    let Ok(entries) = std::fs::read_dir(sp) else {
        return false;
    };
    let installed: Vec<String> = entries
        .filter_map(|e| e.ok())
        .filter_map(|e| e.file_name().into_string().ok())
        .collect();
    requirements
        .lines()
        .map(|raw| raw.split('#').next().unwrap_or("").trim())
        .filter(|line| !line.is_empty())
        .all(|line| {
            let Some((name, version)) = line.split_once("==") else {
                // Non-pinned requirement (e.g. a bare package name): we
                // cannot prove the version, so require any dist-info for it.
                let name = normalize_dist_name(line);
                return installed
                    .iter()
                    .any(|d| d.starts_with(&format!("{name}-")) && d.ends_with(".dist-info"));
            };
            let dir = format!(
                "{}-{}.dist-info",
                normalize_dist_name(name),
                version.trim()
            );
            installed.iter().any(|d| d.eq_ignore_ascii_case(&dir))
        })
}

/// PEP 503 normalized distribution name as pip writes it into dist-info
/// directory names: lowercase, runs of `-`/`_`/`.` collapse to `_`.
fn normalize_dist_name(name: &str) -> String {
    let mut out = String::new();
    let mut prev_sep = false;
    for c in name.trim().chars() {
        if c == '-' || c == '_' || c == '.' {
            if !out.is_empty() && !prev_sep {
                out.push('_');
            }
            prev_sep = true;
        } else {
            out.extend(c.to_lowercase());
            prev_sep = false;
        }
    }
    out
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

    fn write_reqs(payload: &Path, body: &str) {
        fs::create_dir_all(payload.join("backend")).unwrap();
        fs::write(payload.join("backend").join("requirements-ai.txt"), body)
            .unwrap();
    }

    fn write_bundle(payload: &Path, body: &str) {
        fs::create_dir_all(payload.join("backend")).unwrap();
        fs::write(
            payload.join("backend").join("requirements-ai-bundle.txt"),
            body,
        )
        .unwrap();
    }

    /// Simulate pip having installed `pin` (e.g. "onnxruntime-1.23.2") into
    /// site-packages by creating its dist-info directory.
    fn add_dist(sp: &Path, pin: &str) {
        fs::create_dir_all(sp.join(format!("{pin}.dist-info"))).unwrap();
    }

    /// Baseline fixture: marker + models + a requirements file whose single
    /// pin is installed. Tests then remove one piece to isolate each rule.
    fn base(tag: &str) -> (PathBuf, PathBuf, PathBuf, PathBuf) {
        let root = tmp(tag);
        let sp = root.join("sp");
        fs::create_dir_all(&sp).unwrap();
        add_dist(&sp, "onnxruntime-1.23.2");
        let payload = root.join("payload");
        write_spec(&payload, LAMA_SPEC);
        write_reqs(&payload, "onnxruntime==1.23.2\n");
        write_bundle(&payload, "u|w.zip|aa\n");
        // The marker must carry this payload's generation, or every fixture
        // would read as "needs update".
        fs::write(sp.join(MARKER_AI), ai_generation(&payload)).unwrap();
        let models = root.join("models");
        fs::create_dir_all(&models).unwrap();
        fs::write(models.join("lama.onnx"), b"onnx-bytes").unwrap();
        (root, sp, payload, models)
    }

    const LAMA_SPEC: &str = "https://example.com/lama.onnx|lama.onnx|\
        351e481e287f345b7fbfd026068cfb9ec0c7f24b440e6501458ebe54a833d1a1\n";

    #[test]
    fn generation_is_stable_across_line_endings_and_comments() {
        let root = tmp("gen-stable");
        let a = {
            let payload = root.join("a");
            write_spec(&payload, "# a comment\n\nhttps://x/m.onnx|m.onnx|bb\n");
            write_bundle(&payload, "u|w.zip|aa\n");
            ai_generation(&payload)
        };
        let b = {
            let payload = root.join("b");
            write_spec(&payload, "# a comment\r\n\r\nhttps://x/m.onnx|m.onnx|bb\r\n");
            write_bundle(&payload, "u|w.zip|aa\r\n");
            ai_generation(&payload)
        };
        assert_eq!(a, b, "comments and CRLF must not change the generation");
    }

    #[test]
    fn generation_changes_when_a_pin_changes() {
        let root = tmp("gen-change");
        let payload = root.join("a");
        write_spec(&payload, "u|m.onnx|bb\n");
        write_bundle(&payload, "u|w.zip|aa\n");
        let base = ai_generation(&payload);
        write_bundle(&payload, "u|w2.zip|aa\n");
        let changed_bundle = ai_generation(&payload);
        write_bundle(&payload, "u|w.zip|aa\n");
        write_spec(&payload, "u|m.onnx|cc\n");
        let changed_model = ai_generation(&payload);
        assert_ne!(base, changed_bundle);
        assert_ne!(base, changed_model, "a model-only change must bump the generation");
    }

    #[test]
    fn a_legacy_marker_has_no_generation() {
        let root = tmp("gen-legacy");
        let sp = root.join("sp");
        fs::create_dir_all(&sp).unwrap();
        fs::write(sp.join(MARKER_AI), "ok").unwrap();
        assert_eq!(marker_generation(&sp), None);
        fs::write(sp.join(MARKER_AI), "gen=0123456789abcdef").unwrap();
        assert_eq!(marker_generation(&sp).as_deref(), Some("gen=0123456789abcdef"));
    }

    #[test]
    fn a_legacy_marker_is_not_installed() {
        let (_root, sp, payload, models) = base("legacy-marker");
        fs::write(sp.join(MARKER_AI), "ok").unwrap();
        assert!(!ai_installed_in(&sp, &payload, &models));
    }

    #[test]
    fn a_stale_generation_is_not_installed() {
        let (_root, sp, payload, models) = base("stale-gen");
        fs::write(sp.join(MARKER_AI), "gen=0000000000000000").unwrap();
        assert!(!ai_installed_in(&sp, &payload, &models));
    }

    #[test]
    fn installed_requires_marker_and_model() {
        let (_root, sp, payload, models) = base("both");
        assert!(ai_installed_in(&sp, &payload, &models));
    }

    #[test]
    fn marker_without_model_is_not_installed() {
        // The bug: a deleted (or never-fetched) model must not read as
        // "installed" just because the pip marker exists.
        let (_root, sp, payload, models) = base("no-model");
        fs::remove_file(models.join("lama.onnx")).unwrap();
        assert!(!ai_installed_in(&sp, &payload, &models));
    }

    #[test]
    fn missing_marker_is_not_installed() {
        let (_root, sp, payload, models) = base("no-marker");
        fs::remove_file(sp.join(MARKER_AI)).unwrap();
        assert!(!ai_installed_in(&sp, &payload, &models));
    }

    #[test]
    fn missing_assets_spec_fails_closed() {
        // Without the spec we cannot prove which models are required, so
        // report not-installed instead of trusting the marker alone.
        let (_root, sp, payload, models) = base("no-spec");
        fs::remove_file(payload.join("backend").join("requirements-ai-assets.txt"))
            .unwrap();
        assert!(!ai_installed_in(&sp, &payload, &models));
    }

    #[test]
    fn empty_assets_spec_means_no_models_required() {
        let (_root, sp, payload, models) = base("empty-spec");
        write_spec(&payload, "# no models required\n");
        fs::write(sp.join(MARKER_AI), ai_generation(&payload)).unwrap();
        assert!(ai_installed_in(&sp, &payload, &models));
    }

    #[test]
    fn every_listed_model_must_exist() {
        let (root, sp, payload, models) = base("two-models");
        write_spec(
            &payload,
            "https://example.com/a.onnx|model-a.onnx|aaaa\n\
             https://example.com/b.onnx|model-b.onnx|bbbb\n",
        );
        fs::write(models.join("model-a.onnx"), b"onnx-bytes").unwrap();
        assert!(!ai_installed_in(&sp, &payload, &models));
        fs::write(models.join("model-b.onnx"), b"onnx-bytes").unwrap();
        fs::write(sp.join(MARKER_AI), ai_generation(&payload)).unwrap();
        assert!(ai_installed_in(&sp, &payload, &models));
        let _ = root;
    }

    #[test]
    fn stale_marker_with_uninstalled_pin_is_not_installed() {
        // The Dec-4 bug: the marker was written Nov 8 against an older
        // requirements-ai.txt (no onnxruntime pin). Marker + model existed,
        // so the badge read "installed" while `import onnxruntime` failed
        // and the disabled button left no way to repair. Every pin in the
        // payload's requirements-ai.txt must be present in site-packages.
        let (_root, sp, payload, models) = base("stale-pin");
        write_reqs(
            &payload,
            "paddleocr==3.7.0\nonnxruntime==1.23.2\n",
        );
        add_dist(&sp, "paddleocr-3.7.0");
        // Drop the pin the old marker predates: this is the exact machine
        // state from Dec 4 (marker Nov 8, onnxruntime added Nov 10).
        fs::remove_dir_all(sp.join("onnxruntime-1.23.2.dist-info")).unwrap();
        assert!(!ai_installed_in(&sp, &payload, &models));
        add_dist(&sp, "onnxruntime-1.23.2");
        assert!(ai_installed_in(&sp, &payload, &models));
    }

    #[test]
    fn missing_requirements_file_fails_closed() {
        // Same reasoning as the assets spec: without requirements-ai.txt we
        // cannot prove the pins are installed.
        let (_root, sp, payload, models) = base("no-reqs");
        fs::remove_file(payload.join("backend").join("requirements-ai.txt")).unwrap();
        assert!(!ai_installed_in(&sp, &payload, &models));
    }

    #[test]
    fn requirement_pins_are_matched_by_normalized_dist_name() {
        // pip writes dist-info with PEP 503 normalization: "scikit-learn" ->
        // scikit_learn-1.7.2.dist-info, "google-generativeai" ->
        // google_generativeai-0.8.6.dist-info.
        let (_root, sp, payload, models) = base("normalized");
        write_reqs(
            &payload,
            "scikit-learn==1.7.2\ngoogle-generativeai==0.8.6\n",
        );
        add_dist(&sp, "scikit_learn-1.7.2");
        assert!(!ai_installed_in(&sp, &payload, &models));
        add_dist(&sp, "google_generativeai-0.8.6");
        assert!(ai_installed_in(&sp, &payload, &models));
    }

    #[test]
    fn comments_and_blank_lines_in_requirements_are_ignored() {
        let (_root, sp, payload, models) = base("req-comments");
        write_reqs(
            &payload,
            "# optional AI deps\n\nonnxruntime==1.23.2  # LaMa\n",
        );
        assert!(ai_installed_in(&sp, &payload, &models));
    }

    /// The real probe is a child process; inject it so the marker logic is
    /// testable without a bundled runtime.
    fn probe_ok(_py: &Path, _cwd: &Path, _env: &[(String, String)]) -> CoreProbe {
        CoreProbe::Ok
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

        ensure_python_env_impl(&roots, &|_ev| {}, &probe_ok).expect("marker path must succeed");

        let pth = fs::read_to_string(root.join("payload/runtimes/python/python310._pth")).unwrap();
        assert!(
            pth.contains("Lib\\site-packages"),
            "python310._pth must list Lib\\site-packages even when the marker is current, got:\n{pth}"
        );
        assert!(pth.contains("import site"), "_pth must enable site, got:\n{pth}");
    }

    #[test]
    fn a_current_marker_with_broken_imports_is_discarded() {
        // The marker only records that an install completed once; it proves
        // nothing about the tree still being intact. A half-wiped
        // site-packages keeps Django's dist-info while django.apps is gone,
        // and pip --upgrade refuses to rewrite an already-satisfied version,
        // so trusting the marker leaves migrate dying with "Couldn't import
        // Django" on every launch. The probe must invalidate it.
        let root = tmp("marker-broken");
        let payload = root.join("payload");
        let py_dir = payload.join("runtimes").join("python");
        fs::create_dir_all(&py_dir).unwrap();
        fs::write(py_dir.join("python.exe"), b"stub").unwrap();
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
            site_packages: sp.clone(),
        };

        let broken = |_: &Path, _: &Path, _: &[(String, String)]| {
            CoreProbe::BackendBroken("No module named 'django.apps'".to_string())
        };
        let res = ensure_python_env_impl(&roots, &|_ev| {}, &broken);

        assert!(!res.is_ok(), "a broken environment must not report success");
        assert!(
            !sp.join(MARKER_CORE).exists(),
            "the stale marker must be removed so the next launch retries the install"
        );
    }

    #[test]
    fn a_marker_without_text_shaping_is_reused_with_fallback() {
        // Pillow imports fine but lacks Raqm: the renderer falls back to
        // arabic_reshaper + bidi, so this must NOT block startup or wipe a
        // working environment (v1.0.5 trapped users here).
        let root = tmp("marker-no-raqm");
        let payload = root.join("payload");
        let py_dir = payload.join("runtimes").join("python");
        fs::create_dir_all(&py_dir).unwrap();
        fs::write(py_dir.join("python.exe"), b"stub").unwrap();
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
            site_packages: sp.clone(),
        };

        let no_shaping = |_: &Path, _: &Path, _: &[(String, String)]| CoreProbe::ShapingMissing;
        let res = ensure_python_env_impl(&roots, &|_ev| {}, &no_shaping);

        assert!(res.is_ok(), "missing Raqm must use the fallback, not fail: {res:?}");
        assert!(
            sp.join(MARKER_CORE).exists(),
            "the working environment marker must be kept"
        );
    }

    #[test]
    fn a_marker_with_unloadable_pillow_is_discarded() {
        // A broken Pillow (native DLL missing) is not the same as missing
        // Raqm: it must invalidate the marker and trigger the repair path.
        let root = tmp("marker-pillow-broken");
        let payload = root.join("payload");
        let py_dir = payload.join("runtimes").join("python");
        fs::create_dir_all(&py_dir).unwrap();
        fs::write(py_dir.join("python.exe"), b"stub").unwrap();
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
            site_packages: sp.clone(),
        };

        let broken = |_: &Path, _: &Path, _: &[(String, String)]| {
            CoreProbe::PillowBroken("DLL load failed: _imaging".to_string())
        };
        let res = ensure_python_env_impl(&roots, &|_ev| {}, &broken);

        assert!(res.is_err(), "an unloadable Pillow must not report success");
        assert!(
            !sp.join(MARKER_CORE).exists(),
            "the stale marker must be removed so the next launch retries the install"
        );
    }

    #[test]
    fn purging_pillow_removes_all_versions_and_keeps_neighbours() {
        let root = tmp("purge-pillow");
        let sp = root.join("sp");
        fs::create_dir_all(sp.join("PIL")).unwrap();
        fs::write(sp.join("PIL").join("__init__.py"), b"old").unwrap();
        fs::create_dir_all(sp.join("pillow.libs")).unwrap();
        fs::create_dir_all(sp.join("Pillow-9.5.0.dist-info")).unwrap();
        fs::create_dir_all(sp.join("pillow-12.3.0.dist-info")).unwrap();
        fs::create_dir_all(sp.join("django-5.2.18.dist-info")).unwrap();
        fs::create_dir_all(sp.join("pillow_extra-1.0.dist-info")).unwrap();

        purge_pillow(&sp);

        assert!(!sp.join("PIL").exists(), "PIL package dir must be removed");
        assert!(!sp.join("pillow.libs").exists(), "bundled libs must be removed");
        assert!(!sp.join("Pillow-9.5.0.dist-info").exists());
        assert!(!sp.join("pillow-12.3.0.dist-info").exists());
        assert!(sp.join("django-5.2.18.dist-info").exists(), "other packages must stay");
        assert!(sp.join("pillow_extra-1.0.dist-info").exists(), "unrelated packages must stay");
    }
}
