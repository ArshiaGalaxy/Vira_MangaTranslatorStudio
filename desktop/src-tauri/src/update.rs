//! Release update check + in-launcher installer download (start screen).
//!
//! On launch a background thread asks the GitHub releases API for the
//! latest tag. When it is newer than the running build, the launcher shows
//! a banner on the start screen with three ways out: download the installer
//! here (with progress), open the release page in the browser, or ignore it
//! for this session. Nothing is ever installed without a click.
//!
//! The check is best-effort: offline, rate-limited or firewalled users get
//! silence (a log line) rather than an error box — an update prompt must
//! never stand between the user and the Start button.

use crate::paths::{append_log_line, vira_home_dir};
use crate::state::{SharedState, UpdateInfo, UpdateState};
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use tauri::{AppHandle, Manager};

const API: &str =
    "https://api.github.com/repos/ArshiaGalaxy/Vira_MangaTranslatorStudio/releases/latest";
const PAGE: &str = "https://github.com/ArshiaGalaxy/Vira_MangaTranslatorStudio/releases";
const UA: &str = "Vira-updater/1.0";
/// Bytes read per chunk while pulling the installer.
const CHUNK: usize = 64 * 1024;
/// Minimum gap between progress events so the webview is not flooded.
const EMIT_EVERY_MS: u128 = 200;

/// Guards against two clicks starting two downloads of the same file.
static DOWNLOADING: AtomicBool = AtomicBool::new(false);

// ── Pure helpers (unit-tested) ──────────────────────────────────────────────

/// `"v1.0.3"`, `"1.0.3"`, `"1.0.3-rc.1"` → `(1, 0, 3)`.
///
/// Anything unparsable returns `None`, which the caller treats as "no
/// update info" — a malformed tag must never crash the launcher.
pub fn parse_version(tag: &str) -> Option<(u64, u64, u64)> {
    let t = tag.trim();
    let t = t.strip_prefix('v').or_else(|| t.strip_prefix('V')).unwrap_or(t);
    let core = t.split(['-', '+']).next().unwrap_or("");
    let mut it = core.split('.');
    let major: u64 = it.next()?.trim().parse().ok()?;
    let minor: u64 = it.next().map_or(Ok(0), |s| s.trim().parse()).unwrap_or(0);
    let patch: u64 = it.next().map_or(Ok(0), |s| s.trim().parse()).unwrap_or(0);
    Some((major, minor, patch))
}

/// True only when the released tag is strictly ahead of the running build.
pub fn is_newer(latest: (u64, u64, u64), current: (u64, u64, u64)) -> bool {
    latest > current
}

/// One entry of a release's `assets` array.
#[derive(Debug, Clone)]
pub struct Asset {
    pub name: String,
    pub url: String,
    pub size: u64,
}

/// The Windows x64 NSIS installer among a release's assets.
///
/// Releases also carry models (`*.onnx`), other architectures and source
/// archives — installing any of those would be wrong, so the name has to
/// match the exact shape `build-app.ps1` produces.
pub fn pick_installer(assets: &[Asset]) -> Option<&Asset> {
    assets.iter().find(|a| {
        let n = a.name.to_ascii_lowercase();
        n.starts_with("vira_") && n.ends_with("-setup.exe") && n.contains("x64")
    })
}

/// Overall percent, saturating at 100 and staying 0 when unknown.
pub fn pct(done: u64, total: u64) -> u8 {
    if total == 0 {
        return 0;
    }
    ((done.saturating_mul(100) / total).min(100)) as u8
}

// ── Public entry points ─────────────────────────────────────────────────────

/// Kick off the release check on a worker thread (fire-and-forget).
pub fn check_async(app: AppHandle) {
    std::thread::spawn(move || match check_once(&app) {
        Ok(Some(info)) => {
            append_log_line(&format!(
                "update available: {} (running {})",
                info.version,
                app.package_info().version
            ));
            let state = app.state::<Mutex<SharedState>>();
            let guard = state.lock().unwrap();
            guard.emit_update(info);
        }
        Ok(None) => {}
        Err(e) => append_log_line(&format!("update check skipped: {e}")),
    });
}

/// Start downloading the installer for the update currently in state.
pub fn download_async(app: AppHandle) {
    if DOWNLOADING
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return; // a download is already running
    }
    std::thread::spawn(move || {
        let result = download_run(&app);
        DOWNLOADING.store(false, Ordering::SeqCst);
        match result {
            Ok(_) => {}
            Err(e) => {
                append_log_line(&format!("update download failed: {e}"));
                push_update(&app, |i| {
                    i.state = UpdateState::Failed;
                    i.pct = 0;
                });
            }
        }
    });
}

/// Launch the downloaded installer and leave before it replaces our files.
pub fn run(app: AppHandle) -> Result<(), String> {
    let info = current_update(&app).ok_or("no update is ready to install")?;
    let path = installer_path(&info)?;
    if !path.is_file() {
        return Err(
            "the downloaded installer is missing — press \"Download\" again".into(),
        );
    }
    std::process::Command::new(&path)
        .spawn()
        .map_err(|e| format!("could not start the installer: {e}"))?;
    // The NSIS installer overwrites the running executable, so tear the
    // child services down ourselves instead of racing it for file locks.
    let state = app.state::<Mutex<SharedState>>();
    crate::proc::cleanup_all(&state);
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(500));
        app.exit(0);
    });
    Ok(())
}

// ── Check ───────────────────────────────────────────────────────────────────

fn check_once(app: &AppHandle) -> Result<Option<UpdateInfo>, String> {
    let current = parse_version(&app.package_info().version.to_string()).unwrap_or((0, 0, 0));
    let resp = agent()
        .get(API)
        .set("User-Agent", UA)
        .set("Accept", "application/vnd.github+json")
        .call()
        .map_err(|e| format!("request failed: {e}"))?;
    let body = resp
        .into_string()
        .map_err(|e| format!("response read failed: {e}"))?;
    let v: serde_json::Value =
        serde_json::from_str(&body).map_err(|e| format!("unexpected response: {e}"))?;

    let tag = v.get("tag_name").and_then(|x| x.as_str()).unwrap_or("");
    let Some(latest) = parse_version(tag) else {
        return Ok(None);
    };
    if !is_newer(latest, current) {
        return Ok(None);
    }
    // Bind the asset list so the picked borrow outlives this statement.
    let assets = assets_from(&v);
    let Some(installer) = pick_installer(&assets) else {
        append_log_line(&format!("update {tag}: release has no x64 installer asset"));
        return Ok(None);
    };
    Ok(Some(UpdateInfo {
        version: tag
            .trim()
            .trim_start_matches(['v', 'V'])
            .to_string(),
        notes: notes_from(&v),
        url: installer.url.clone(),
        page: PAGE.to_string(),
        size: installer.size,
        state: UpdateState::Available,
        pct: 0,
        done: 0,
        total: installer.size,
    }))
}

fn assets_from(v: &serde_json::Value) -> Vec<Asset> {
    v.get("assets")
        .and_then(|a| a.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|a| {
                    Some(Asset {
                        name: a.get("name")?.as_str()?.to_string(),
                        url: a.get("browser_download_url")?.as_str()?.to_string(),
                        size: a.get("size").and_then(|s| s.as_u64()).unwrap_or(0),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// First non-empty line of the release body, trimmed to one short line.
fn notes_from(v: &serde_json::Value) -> String {
    let body = v.get("body").and_then(|b| b.as_str()).unwrap_or("");
    let line = body
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty() && !l.starts_with('!'))
        .unwrap_or("");
    let mut s: String = line.chars().take(180).collect();
    if line.chars().count() > 180 {
        s.push('…');
    }
    s
}

// ── Download ────────────────────────────────────────────────────────────────

fn download_run(app: &AppHandle) -> Result<PathBuf, String> {
    let info = current_update(app).ok_or("no update selected")?;
    let dest = installer_path(&info)?;
    // A previous run may have finished — never re-download 130 MB.
    if info.size > 0 {
        if let Ok(md) = std::fs::metadata(&dest) {
            if md.len() == info.size {
                mark_ready(app, info.size);
                return Ok(dest);
            }
        }
    }

    let part = dest.with_extension("exe.part");
    let mut resume_from = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
    if resume_from > 0 && info.size > 0 && resume_from >= info.size {
        // A complete (or corrupt-oversized) partial is useless as a base.
        let _ = std::fs::remove_file(&part);
        resume_from = 0;
    }

    push_update(app, |i| {
        i.state = UpdateState::Downloading;
        i.done = resume_from;
        i.total = info.size;
        i.pct = pct(resume_from, info.size);
    });

    // Resume with a Range header; if the server refuses (416) or ignores
    // it (200), fall back to a clean full download rather than fail.
    let mut attempt_resume = resume_from > 0;
    let (reader, mut done) = loop {
        let mut req = agent().get(&info.url).set("User-Agent", UA);
        if attempt_resume {
            req = req.set("Range", &format!("bytes={resume_from}-"));
        }
        match req.call() {
            Ok(resp) => {
                let resumed = attempt_resume && resp.status() == 206;
                let base = if resumed { resume_from } else { 0 };
                break (resp.into_reader(), base);
            }
            Err(_) if attempt_resume => {
                let _ = std::fs::remove_file(&part);
                attempt_resume = false;
                resume_from = 0;
            }
            Err(e) => return Err(format!("download failed: {e}")),
        }
    };

    let mut reader = reader;
    let mut file = if done > 0 {
        std::fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(&part)
            .map_err(|e| format!("cannot resume {}: {e}", part.display()))?
    } else {
        std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(&part)
            .map_err(|e| format!("cannot write {}: {e}", part.display()))?
    };

    // Content-Length covers only the bytes still on the wire, so the
    // installer's advertised size (info.size) is the grand total.
    let mut buf = vec![0u8; CHUNK];
    let mut total = info.size;
    let mut last_emit = std::time::Instant::now();
    loop {
        let n = reader
            .read(&mut buf)
            .map_err(|e| format!("connection lost after {} MB: {e}", mb(done)))?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n])
            .map_err(|e| format!("cannot write the installer: {e}"))?;
        done += n as u64;
        if last_emit.elapsed().as_millis() >= EMIT_EVERY_MS {
            last_emit = std::time::Instant::now();
            let (d, t) = (done, total);
            push_update(app, move |i| {
                i.done = d;
                if t > 0 {
                    i.total = t;
                }
                i.pct = pct(d, if t > 0 { t } else { i.size });
            });
        }
    }
    file.flush()
        .map_err(|e| format!("cannot flush the installer: {e}"))?;
    drop(file);

    if total == 0 {
        total = done;
    }
    if total > 0 && done < total {
        return Err(format!(
            "incomplete download ({done} of {total} bytes) — the partial file is kept, press Download again to resume"
        ));
    }

    std::fs::rename(&part, &dest)
        .map_err(|e| format!("cannot finalise {}: {e}", dest.display()))?;
    mark_ready(app, done);
    Ok(dest)
}

fn mark_ready(app: &AppHandle, done: u64) {
    push_update(app, |i| {
        i.state = UpdateState::Ready;
        i.done = done;
        i.total = done.max(i.size);
        i.pct = 100;
    });
}

// ── State plumbing ──────────────────────────────────────────────────────────

fn current_update(app: &AppHandle) -> Option<UpdateInfo> {
    let state = app.state::<Mutex<SharedState>>();
    let guard = state.lock().unwrap();
    // Bind before the tail so the MutexGuard temporary drops first.
    let found = guard.update.lock().unwrap().clone();
    found
}

fn push_update(app: &AppHandle, f: impl FnOnce(&mut UpdateInfo)) {
    let state = app.state::<Mutex<SharedState>>();
    let guard = state.lock().unwrap();
    // Scope the inner guard so `emit_update` can take it again.
    let next = {
        let mut slot = guard.update.lock().unwrap();
        match slot.as_mut() {
            Some(info) => {
                f(info);
                Some(info.clone())
            }
            None => None,
        }
    };
    if let Some(info) = next {
        guard.emit_update(info);
    }
}

fn installer_path(info: &UpdateInfo) -> Result<PathBuf, String> {
    let dir = vira_home_dir().join("updates");
    std::fs::create_dir_all(&dir)
        .map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    Ok(dir.join(format!("Vira_{}_x64-setup.exe", info.version)))
}

/// HTTP client that honours the same proxy environment the AI installer
/// propagates — otherwise a user behind a local proxy client gets a
/// silent "no update" simply because api.github.com is unreachable.
fn agent() -> ureq::Agent {
    let mut builder = ureq::AgentBuilder::new()
        .timeout_connect(std::time::Duration::from_secs(15));
    for key in ["HTTPS_PROXY", "https_proxy", "HTTP_PROXY", "http_proxy"] {
        if let Ok(raw) = std::env::var(key) {
            let v = raw.trim();
            if v.is_empty() {
                continue;
            }
            let url = if v.contains("://") {
                v.to_string()
            } else {
                format!("http://{v}")
            };
            if let Ok(proxy) = ureq::Proxy::new(&url) {
                builder = builder.proxy(proxy);
            }
            break;
        }
    }
    builder.build()
}

fn mb(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / 1_048_576.0)
}

// ── Tests ───────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_release_tags() {
        assert_eq!(parse_version("v1.0.3"), Some((1, 0, 3)));
        assert_eq!(parse_version("1.0.3"), Some((1, 0, 3)));
        assert_eq!(parse_version("V2.10.0"), Some((2, 10, 0)));
        assert_eq!(parse_version("1.0.3-rc.1"), Some((1, 0, 3)));
        assert_eq!(parse_version("  v1.0.2 "), Some((1, 0, 2)));
    }

    #[test]
    fn rejects_tags_that_are_not_versions() {
        assert_eq!(parse_version(""), None);
        assert_eq!(parse_version("latest"), None);
        assert_eq!(parse_version("nightly-build"), None);
    }

    #[test]
    fn only_a_strictly_newer_tag_counts() {
        assert!(is_newer((1, 0, 3), (1, 0, 2)));
        assert!(is_newer((1, 1, 0), (1, 0, 9)));
        assert!(is_newer((2, 0, 0), (1, 9, 9)));
        // Same or older: never prompt.
        assert!(!is_newer((1, 0, 2), (1, 0, 2)));
        assert!(!is_newer((1, 0, 1), (1, 0, 2)));
        assert!(!is_newer((0, 9, 9), (1, 0, 0)));
    }

    #[test]
    fn picks_the_x64_setup_installer() {
        let assets = vec![
            Asset { name: "comic_text_mask.onnx".into(), url: "u1".into(), size: 57_312_337 },
            Asset { name: "Vira_1.0.3_arm64-setup.exe".into(), url: "u2".into(), size: 100 },
            Asset { name: "Vira_1.0.3_x64.zip".into(), url: "u3".into(), size: 100 },
            Asset { name: "Vira_1.0.3_x64-setup.exe".into(), url: "u4".into(), size: 138_936_276 },
        ];
        let picked = pick_installer(&assets).expect("x64 installer should be found");
        assert_eq!(picked.url, "u4");
        assert_eq!(picked.size, 138_936_276);
    }

    #[test]
    fn returns_none_without_an_installer() {
        assert!(pick_installer(&[]).is_none());
        let assets = vec![Asset {
            name: "lama.onnx".into(),
            url: "u".into(),
            size: 10,
        }];
        assert!(pick_installer(&assets).is_none());
        // Source archives from "Source code (zip)" style entries.
        let src = vec![Asset {
            name: "v1.0.3.zip".into(),
            url: "u".into(),
            size: 10,
        }];
        assert!(pick_installer(&src).is_none());
    }

    #[test]
    fn percent_saturates_and_handles_unknown_totals() {
        assert_eq!(pct(0, 1000), 0);
        assert_eq!(pct(500, 1000), 50);
        assert_eq!(pct(1000, 1000), 100);
        assert_eq!(pct(2000, 1000), 100); // never render > 100%
        assert_eq!(pct(123, 0), 0); // unknown total → 0, UI hides the bar
    }
}
