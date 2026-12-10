use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::Mutex;
use tauri::AppHandle;

use crate::proc;

/// Bootstrap stages shown in the launcher UI. Serialized as snake_case.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    Init,
    Paths,
    Data,
    Secrets,
    Runtimes,
    PythonEnv,
    OcrHealth,
    Ready,
    Starting,
    Ports,
    Migrate,
    Backend,
    Frontend,
    App,
    Failed,
    AiInstall,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AiState {
    Unknown,
    NotInstalled,
    /// An AI install from an older version exists but does not match the
    /// current artifact generation — offer an update instead of a reinstall.
    UpdateAvailable,
    Installing,
    Installed,
}

/// Where the "Install AI" pipeline is, for the launcher's step chips.
///
/// The four steps are what a user can act on: we resolve what to fetch,
/// we move the bytes, we unpack them locally, and we prove the OCR engine
/// starts with its models. Byte counts are only known during phase 0
/// (ai_fetch probes every size up front), so `total == 0` means "unknown —
/// show the file/message instead of a byte bar".
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct AiProgress {
    /// Active step, 1..=4. 0 = not started.
    pub step: u8,
    /// Bytes downloaded so far, including files already on disk.
    pub done: u64,
    /// Total bytes for the whole install (0 = unknown).
    pub total: u64,
    /// Files finished, and how many there are in total (0 = unknown).
    pub files_done: u32,
    pub files_total: u32,
    /// Files that were already present and verified — never re-fetched.
    pub saved: u32,
    /// Files that passed their SHA-256 check during this run.
    pub verified: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file_pct: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file_done: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file_total: Option<u64>,
    /// Plain-language explanation of what is happening right now.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub comment: Option<String>,
}

/// Lifecycle of the "new version available" banner on the start screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum UpdateState {
    Available,
    Downloading,
    Ready,
    Failed,
}

/// A discovered (and optionally downloaded) release update.
#[derive(Debug, Clone, serde::Serialize)]
pub struct UpdateInfo {
    /// Tag without the leading `v`, e.g. `1.0.3`.
    pub version: String,
    /// Short release notes (first paragraph of the release body).
    pub notes: String,
    /// Direct URL of the Windows x64 installer asset.
    pub url: String,
    /// Release page, used by the "Open page" fallback button.
    pub page: String,
    /// Installer size in bytes (0 when GitHub did not report one).
    pub size: u64,
    /// Asset digest from the release API (`"sha256:<hex>"`), verified
    /// against the downloaded file before it is ever executed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub digest: Option<String>,
    pub state: UpdateState,
    pub pct: u8,
    pub done: u64,
    pub total: u64,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct Event {
    pub stage: Stage,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub progress: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<bool>,
    /// Stage-neutral payload (e.g. an OCR health reason code). `emit` never
    /// reads it, so it cannot mutate the stage or mark the snapshot failed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ai: Option<AiProgress>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub update: Option<UpdateInfo>,
}

/// Out-of-band launcher notice on `vira://notice` (spec 6.8).
///
/// Deliberately not an `Event`: `vira://event` is stage-bearing and would
/// repaint the bootstrap checklist.
#[derive(Clone, serde::Serialize)]
pub struct Notice {
    pub kind: String,
    pub message: String,
    pub restarts: u32,
}

impl Event {
    pub fn new(stage: Stage, message: impl Into<String>) -> Self {
        Self {
            stage,
            message: message.into(),
            detail: None,
            progress: None,
            error: None,
            reason: None,
            ai: None,
            update: None,
        }
    }
    pub fn detail(mut self, d: impl Into<String>) -> Self {
        self.detail = Some(d.into());
        self
    }
    pub fn progress(mut self, p: u8) -> Self {
        self.progress = Some(p);
        self
    }
    pub fn error(mut self, e: bool) -> Self {
        self.error = Some(e);
        self
    }
    pub fn reason(mut self, r: impl Into<String>) -> Self {
        self.reason = Some(r.into());
        self
    }
    pub fn ai(mut self, a: AiProgress) -> Self {
        self.ai = Some(a);
        self
    }
    pub fn update(mut self, u: UpdateInfo) -> Self {
        self.update = Some(u);
        self
    }
}

#[derive(Clone, serde::Serialize)]
pub struct Snapshot {
    pub stage: Stage,
    pub stage_message: Option<String>,
    pub ready: bool,
    pub failed: bool,
    pub app_url: Option<String>,
    pub data_dir: Option<String>,
    pub logs_dir: Option<String>,
    pub ai_state: AiState,
    pub backend_port: Option<u16>,
    pub frontend_port: Option<u16>,
    /// Set once the background release check has answered (None = still
    /// checking, or the check failed — a failed check is silent by design).
    pub update: Option<UpdateInfo>,
    /// Running build version, shown in the sidebar and the banner copy.
    pub version: String,
}

pub struct SharedState {
    pub app: AppHandle,
    pub stage: Mutex<Stage>,
    pub stage_message: Mutex<String>,
    pub failed: AtomicBool,
    pub ready: AtomicBool,
    pub app_url: Mutex<Option<String>>,
    pub payload_root: Mutex<Option<std::path::PathBuf>>,
    pub logs_dir: Mutex<Option<std::path::PathBuf>>,
    pub data_dir: Mutex<Option<std::path::PathBuf>>,
    pub vira_home: Mutex<Option<std::path::PathBuf>>,
    pub site_packages: Mutex<Option<std::path::PathBuf>>,
    pub secret_key: Mutex<String>,
    pub ai_state: Mutex<AiState>,
    /// Live "Install AI" progress for the launcher's step chips.
    pub ai_progress: Mutex<Option<AiProgress>>,
    /// Release-update banner state (see `update::check_async`).
    pub update: Mutex<Option<UpdateInfo>>,
    pub backend_port: AtomicU32,
    pub frontend_port: AtomicU32,
    /// Job object handle for all spawned children (Windows).
    pub job_handle: AtomicUsize,
    /// Child processes in tree-kill order.
    pub spawned: Mutex<Vec<proc::Tracked>>,
    /// Set by `proc::cleanup_all`: a shutting-down launcher must not restart
    /// Django. Reset by `begin_start`.
    pub stopping: AtomicBool,
    /// Bumped by `begin_start`: a supervisor from an older Start must exit.
    pub start_generation: AtomicU32,
    setup_running: AtomicBool,
    starting: AtomicBool,
}

impl SharedState {
    pub fn new(app: AppHandle) -> Self {
        Self {
            app,
            stage: Mutex::new(Stage::Init),
            stage_message: Mutex::new("Starting up…".into()),
            failed: AtomicBool::new(false),
            ready: AtomicBool::new(false),
            app_url: Mutex::new(None),
            payload_root: Mutex::new(None),
            logs_dir: Mutex::new(None),
            data_dir: Mutex::new(None),
            vira_home: Mutex::new(None),
            site_packages: Mutex::new(None),
            secret_key: Mutex::new(String::new()),
            ai_state: Mutex::new(AiState::Unknown),
            ai_progress: Mutex::new(None),
            update: Mutex::new(None),
            backend_port: AtomicU32::new(0),
            frontend_port: AtomicU32::new(0),
            job_handle: AtomicUsize::new(0),
            spawned: Mutex::new(Vec::new()),
            stopping: AtomicBool::new(false),
            start_generation: AtomicU32::new(0),
            setup_running: AtomicBool::new(false),
            starting: AtomicBool::new(false),
        }
    }

    /// Build the real state once AppHandle is available (called in setup hook).
    pub fn bootstrap(app: AppHandle) -> Self {
        Self::new(app)
    }

    pub fn snapshot(state: &tauri::State<'_, Mutex<SharedState>>) -> Snapshot {
        let guard = state.lock().unwrap();
        // Bind to a local so the temporary MutexGuards inside the literal are
        // dropped before `guard` goes out of scope.
        let snap = Snapshot {
            stage: *guard.stage.lock().unwrap(),
            stage_message: Some(guard.stage_message.lock().unwrap().clone()),
            ready: guard.ready.load(Ordering::SeqCst),
            failed: guard.failed.load(Ordering::SeqCst),
            app_url: guard.app_url.lock().unwrap().clone(),
            data_dir: guard.data_dir.lock().unwrap().as_ref().map(|p| p.display().to_string()),
            logs_dir: guard.logs_dir.lock().unwrap().as_ref().map(|p| p.display().to_string()),
            ai_state: *guard.ai_state.lock().unwrap(),
            backend_port: { let p = guard.backend_port.load(Ordering::SeqCst); if p == 0 { None } else { Some(p as u16) } },
            frontend_port: { let p = guard.frontend_port.load(Ordering::SeqCst); if p == 0 { None } else { Some(p as u16) } },
            update: guard.update.lock().unwrap().clone(),
            version: guard.app.package_info().version.to_string(),
        };
        snap
    }

    pub fn emit(&self, ev: &Event) {
        *self.stage.lock().unwrap() = ev.stage;
        *self.stage_message.lock().unwrap() = ev.message.clone();
        if ev.error == Some(true) {
            self.failed.store(true, Ordering::SeqCst);
        }
        if ev.stage == Stage::Ready {
            self.ready.store(true, Ordering::SeqCst);
        }
        self.dispatch(ev.clone());
    }

    /// Push update-banner state WITHOUT touching the bootstrap stage.
    ///
    /// The release check runs alongside setup; folding its events into
    /// `stage`/`stage_message` would overwrite "Ready" (or whatever the
    /// launcher is showing) with update chatter.
    pub fn emit_update(&self, info: UpdateInfo) {
        let stage = *self.stage.lock().unwrap();
        let message = self.stage_message.lock().unwrap().clone();
        *self.update.lock().unwrap() = Some(info.clone());
        self.dispatch(Event::new(stage, message).update(info));
    }

    fn dispatch(&self, payload: Event) {
        let app = self.app.clone();
        // Emit from a short-lived task; emit itself is cheap and thread-safe.
        std::thread::spawn(move || {
            use tauri::Emitter;
            let _ = app.emit("vira://event", payload);
        });
    }

    pub fn log_dir() -> Option<std::path::PathBuf> {
        dirs_local()
    }

    pub fn begin_setup(&self) -> bool {
        self.setup_running.compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst).is_ok()
    }
    pub fn end_setup(&self) {
        self.setup_running.store(false, Ordering::SeqCst);
    }
    pub fn begin_start(&self) -> bool {
        let began = self.starting.compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst).is_ok();
        if began {
            // A new Start owns a new supervisor generation; the stopping flag
            // from the previous session must not end it immediately.
            self.stopping.store(false, Ordering::SeqCst);
            self.start_generation.fetch_add(1, Ordering::SeqCst);
        }
        began
    }
    pub fn end_start(&self) {
        self.starting.store(false, Ordering::SeqCst);
    }
}

/// `%LOCALAPPDATA%` without the `dirs` crate: resolve via env with a shell-folder
/// fallback (same approach backend/settings.py uses).
pub fn dirs_local() -> Option<std::path::PathBuf> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStringExt;
        if let Some(v) = std::env::var_os("LOCALAPPDATA") {
            let s = std::path::PathBuf::from(v);
            if s.is_absolute() {
                return Some(s);
            }
        }
        // Fallback: read the User Shell Folders registry value (REG_EXPAND_SZ).
        const KEY_PATH: &[u8] = b"Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\User Shell Folders";
        const VALUE: &[u8] = b"Local AppData";
        let key_path: Vec<u16> = KEY_PATH.iter().chain(std::iter::once(&0u8)).map(|&b| b as u16).collect();
        let value_name: Vec<u16> = VALUE.iter().chain(std::iter::once(&0u8)).map(|&b| b as u16).collect();
        #[repr(C)]
        struct RegKeyH(u64);
        extern "system" {
            fn RegOpenKeyExW(h: usize, sub: *const u16, opt: u32, access: u32, result: *mut usize) -> i32;
            fn RegQueryValueExW(h: usize, name: *const u16, res: *mut u32, typ: *mut u32, data: *mut u8, len: *mut u32) -> i32;
            fn RegCloseKey(h: usize) -> i32;
        }
        unsafe {
            let mut key = 0usize;
            if RegOpenKeyExW(0x8000_0000u32 as usize /* HKEY_CURRENT_USER */, key_path.as_ptr(), 0, 0x20019 /* KEY_READ */, &mut key) != 0 {
                return None;
            }
            let mut ty = 0u32;
            let mut buf = vec![0u8; 1024];
            let mut len = buf.len() as u32;
            let ok = RegQueryValueExW(key, value_name.as_ptr(), std::ptr::null_mut(), &mut ty, buf.as_mut_ptr(), &mut len);
            let _ = RegCloseKey(key);
            if ok != 0 || len < 2 {
                return None;
            }
            let wide: Vec<u16> = buf[..(len as usize) & !1]
                .chunks_exact(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .collect();
            let s = std::ffi::OsString::from_wide(&wide);
            let expanded = expand_env(&s.to_string_lossy());
            let p = std::path::PathBuf::from(expanded.trim_end_matches('\0'));
            if p.is_absolute() { Some(p) } else { None }
        }
    }
    #[cfg(not(windows))]
    {
        std::env::var_os("LOCALAPPDATA").map(std::path::PathBuf::from)
    }
}

#[cfg(windows)]
fn expand_env(s: &str) -> String {
    let mut out = String::new();
    let mut chars = s.char_indices().peekable();
    while let Some((_, ch)) = chars.next() {
        if ch == '%' {
            let mut name = String::new();
            let mut closed = false;
            let mut copy = chars.clone();
            while let Some((_, c2)) = copy.next() {
                if c2 == '%' {
                    chars = copy;
                    closed = true;
                    break;
                }
                name.push(c2);
            }
            if closed && !name.is_empty() {
                if let Ok(v) = std::env::var(&name) {
                    out.push_str(&v);
                    continue;
                }
            }
            out.push('%');
        }
        out.push(ch);
    }
    out
}
