//! Child process spawning with logging + job-object supervision.

use crate::jobobj;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;

/// A spawned child we may need to terminate by PID tree.
pub struct Tracked {
    pub pid: u32,
    pub label: String,
    handle: usize,
    exited: Mutex<bool>,
}

impl Tracked {
    pub fn new(pid: u32, label: &str) -> Self {
        Self { pid, label: label.to_string(), handle: 0, exited: Mutex::new(false) }
    }

    pub fn kill_tree(&self) {
        let mut exited = self.exited.lock().unwrap();
        if *exited {
            return;
        }
        // Preferred: force-kill the exact tree by PID (taskkill /T), scoped to
        // the PIDs Vira spawned itself. The Job Object below is a belt-and-
        // braces guarantee (children that outlive taskkill races).
        #[cfg(windows)]
        {
            let _ = Command::new("taskkill")
                .args(["/PID", &self.pid.to_string(), "/T", "/F"])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
            // Explicit handle close is implicit on drop of the raw handle.
        }
        *exited = true;
    }
}

/// Spawn options: working dir, env, and per-process label for logging.
pub struct SpawnSpec {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    pub env: Vec<(String, String)>,
    pub label: String,
}

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
#[cfg(windows)]
const CREATE_SUSPENDED: u32 = 0x0000_0004;

/// Resume every thread of a process created with CREATE_SUSPENDED.
/// `std::process::Child` only exposes the process handle, and ResumeThread
/// needs a thread handle — so enumerate the process's threads with
/// Toolhelp32, open them with THREAD_SUSPEND_RESUME and resume them.
#[cfg(windows)]
fn resume_process_threads(pid: u32) -> bool {
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct ThreadEntry32 {
        dw_size: u32,
        cnt_usage: u32,
        th32_thread_id: u32,
        th32_owner_process_id: u32,
        tp_base_priority: i32,
        tp_delta_priority: i32,
        dw_flags: u32,
    }
    extern "system" {
        fn CreateToolhelp32Snapshot(flags: u32, pid: u32) -> isize;
        fn Thread32First(snap: isize, entry: *mut ThreadEntry32) -> i32;
        fn Thread32Next(snap: isize, entry: *mut ThreadEntry32) -> i32;
        fn OpenThread(access: u32, inherit: i32, tid: u32) -> isize;
        fn ResumeThread(handle: isize) -> u32;
        fn CloseHandle(handle: isize) -> i32;
    }
    const TH32CS_SNAPTHREAD: u32 = 0x0000_0004;
    const THREAD_SUSPEND_RESUME: u32 = 0x0002;
    const INVALID_HANDLE_VALUE: isize = -1;

    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
        if snap == 0 || snap == INVALID_HANDLE_VALUE {
            return false;
        }
        let mut entry: ThreadEntry32 = std::mem::zeroed();
        entry.dw_size = std::mem::size_of::<ThreadEntry32>() as u32;
        let mut resumed = false;
        if Thread32First(snap, &mut entry) != 0 {
            loop {
                if entry.th32_owner_process_id == pid {
                    let thread = OpenThread(THREAD_SUSPEND_RESUME, 0, entry.th32_thread_id);
                    if thread != 0 {
                        if ResumeThread(thread) != 0xFFFF_FFFF {
                            resumed = true;
                        }
                        CloseHandle(thread);
                    }
                }
                if Thread32Next(snap, &mut entry) == 0 {
                    break;
                }
            }
        }
        CloseHandle(snap);
        resumed
    }
}

/// Spawn a hidden child process assigned to Vira's job object, and stream
/// (prefix, stdout+stderr lines) to `on_line` as they arrive.
/// Returns Ok(child) once the process is running (already resumed).
pub fn spawn_tracked(
    spec: &SpawnSpec,
    on_line: impl Fn(String) + Send + 'static,
) -> std::io::Result<Child> {
    let mut cmd = Command::new(&spec.program);
    cmd.args(&spec.args)
        .current_dir(&spec.cwd)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .env_remove("PYTHONDONTWRITEBYTECODE");
    for (k, v) in &spec.env {
        cmd.env(k, v);
    }

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_SUSPENDED: the process exists but cannot have spawned
        // grandchildren before we attach it to the job object.
        cmd.creation_flags(CREATE_NO_WINDOW | CREATE_SUSPENDED);
    }

    let mut child = cmd.spawn()?;

    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        let handle = child.as_raw_handle() as usize;
        if !jobobj::assign_to_job(handle) {
            // Fall through: process runs un-supervised but is still killed
            // explicitly via taskkill on exit.
        }
        // ResumeThread must be given a *thread* handle, not the process
        // handle (which is what Child exposes). Enumerate the process's
        // threads via the Toolhelp snapshot and resume them — a freshly
        // created suspended process has exactly one (the main thread).
        if !resume_process_threads(child.id()) {
            log(format!(
                "[{}] warning: could not resume main thread after CREATE_SUSPENDED spawn",
                spec.label
            ));
        }
    }

    // Drain stdout/stderr on separate threads sharing the same line sink.
    // Arc<Mutex<F>> lets both reader threads own a handle without requiring
    // the callback to be Sync (only Send, which the bound already guarantees).
    let on_line = std::sync::Arc::new(std::sync::Mutex::new(on_line));
    let label = spec.label.clone();
    if let Some(stdout) = child.stdout.take() {
        let cb = std::sync::Arc::clone(&on_line);
        std::thread::spawn(move || {
            drain_lines(stdout, |l| (*cb.lock().unwrap())(format!("[{label}] {l}")));
        });
    }
    let label = spec.label.clone();
    if let Some(stderr) = child.stderr.take() {
        std::thread::spawn(move || {
            drain_lines(stderr, |l| (*on_line.lock().unwrap())(format!("[{label}:err] {l}")));
        });
    }

    Ok(child)
}

/// Read a child pipe line by line, lossily decoding invalid UTF-8: one bad
/// byte (a Windows code-page character) must not stop the reader and drop
/// every later line.
fn drain_lines<R: std::io::Read>(reader: R, mut sink: impl FnMut(String)) {
    let mut reader = BufReader::new(reader);
    let mut buf = Vec::new();
    loop {
        buf.clear();
        match reader.read_until(b'\n', &mut buf) {
            Ok(0) => break,
            Ok(_) => {
                let line = String::from_utf8_lossy(&buf);
                sink(line.trim_end_matches(['\r', '\n']).to_string());
            }
            Err(_) => break,
        }
    }
}

/// Run a short one-shot command to completion, returning captured output.
pub fn run_oneshot(
    program: &Path,
    args: &[&str],
    cwd: &Path,
    env: &[(String, String)],
    label: &str,
) -> std::io::Result<std::process::Output> {
    let mut cmd = Command::new(program);
    cmd.args(args)
        .current_dir(cwd)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (k, v) in env {
        cmd.env(k, v);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let out = cmd.output();
    match &out {
        Ok(_) => {}
        Err(e) => log(format!("{label} spawn failed: {e}")),
    }
    out
}

/// Run a short one-shot command with a hard time budget, returning captured
/// output. `Ok(None)` means the child overran the budget and was killed and
/// reaped. Stdout/stderr are drained on reader threads so a chatty child can
/// never fill a pipe and deadlock.
pub fn run_oneshot_timeout(
    program: &Path,
    args: &[&str],
    cwd: &Path,
    env: &[(String, String)],
    label: &str,
    timeout_secs: u64,
) -> std::io::Result<Option<std::process::Output>> {
    use std::sync::Arc;

    let mut cmd = Command::new(program);
    cmd.args(args)
        .current_dir(cwd)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for (k, v) in env {
        cmd.env(k, v);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = match cmd.spawn() {
        Ok(child) => child,
        Err(e) => {
            log(format!("{label} spawn failed: {e}"));
            return Err(e);
        }
    };

    let stdout_buf = Arc::new(Mutex::new(Vec::<u8>::new()));
    let stderr_buf = Arc::new(Mutex::new(Vec::<u8>::new()));
    let stdout_thread = child.stdout.take().map(|pipe| {
        let buf = Arc::clone(&stdout_buf);
        std::thread::spawn(move || {
            let mut pipe = pipe;
            let mut tmp = Vec::new();
            let _ = pipe.read_to_end(&mut tmp);
            buf.lock().unwrap().extend_from_slice(&tmp);
        })
    });
    let stderr_thread = child.stderr.take().map(|pipe| {
        let buf = Arc::clone(&stderr_buf);
        std::thread::spawn(move || {
            let mut pipe = pipe;
            let mut tmp = Vec::new();
            let _ = pipe.read_to_end(&mut tmp);
            buf.lock().unwrap().extend_from_slice(&tmp);
        })
    });

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(timeout_secs);
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => {
                if std::time::Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    // Readers are not joined on timeout: a grandchild may still
                    // hold the pipe's write end; they finish on their own at EOF.
                    log(format!("{label} timed out after {timeout_secs}s and was killed"));
                    break None;
                }
                std::thread::sleep(std::time::Duration::from_millis(200));
            }
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                log(format!("{label} wait failed: {e}"));
                return Err(e);
            }
        }
    };

    let Some(status) = status else {
        return Ok(None);
    };
    if let Some(t) = stdout_thread {
        let _ = t.join();
    }
    if let Some(t) = stderr_thread {
        let _ = t.join();
    }
    let stdout = std::mem::take(&mut *stdout_buf.lock().unwrap());
    let stderr = std::mem::take(&mut *stderr_buf.lock().unwrap());
    Ok(Some(std::process::Output { status, stdout, stderr }))
}

pub fn log(msg: impl AsRef<str>) {
    // Logging is wired by state/log.rs at call sites via with_log_file; this
    // appends to the launcher log best-effort.
    crate::paths::append_log_line(msg.as_ref());
}

pub fn track(
    state: &crate::state::SharedState,
    pid: u32,
    label: &str,
    handle: usize,
    exited: bool,
) {
    let mut spawned = state.spawned.lock().unwrap();
    spawned.push(Tracked {
        pid,
        label: label.to_string(),
        handle,
        exited: Mutex::new(exited),
    });
}

/// Kill every tracked child (by PID tree) and terminate the job object.
pub fn cleanup_all(state: &Mutex<crate::state::SharedState>) {
    let guard = state.lock().unwrap();
    // Tell any supervisor that this shutdown is deliberate: it must not
    // restart Django after we killed it.
    guard.stopping.store(true, std::sync::atomic::Ordering::SeqCst);
    {
        let spawned = guard.spawned.lock().unwrap();
        for t in spawned.iter() {
            t.kill_tree();
        }
    }
    jobobj::terminate_job();
    guard.spawned.lock().unwrap().clear();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_utf8_does_not_stop_the_reader() {
        let mut out: Vec<String> = Vec::new();
        drain_lines(std::io::Cursor::new(b"one\n\xff\xfe\ntwo\n"), |l| out.push(l));
        assert_eq!(out.len(), 3, "a bad byte must not drop the lines after it");
        assert_eq!(out[0], "one");
        assert!(out[1].contains('\u{FFFD}'));
        assert_eq!(out[2], "two");
    }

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
}
