//! OCR engine health: run the Django-free probe and turn its verdict into a
//! checklist line (spec 6.4). A warning never blocks Start.

use crate::proc;
use std::path::Path;

/// One verdict from `backend/ocr_health.py --json`.
pub struct Health {
    pub status: String,
    pub reason: String,
    pub detail: String,
}

/// Checklist line for every reason code the probe can return (spec 6.4).
///
/// `paddleocr_import_failed` is the code ai.rs derives when the warmup child
/// crashes before printing RESULT; it means the same thing as
/// `paddle_import_failed` to the user.
pub fn health_line(reason: &str) -> String {
    match reason {
        "ok" => "OCR engine: ready".to_string(),
        "not_installed" => "OCR engine: not installed".to_string(),
        "avx_missing" => "OCR engine: unavailable — CPU lacks AVX".to_string(),
        "models_missing" => {
            "OCR engine: broken (models missing — details in log)".to_string()
        }
        "paddle_import_failed" | "paddleocr_import_failed" => {
            "OCR engine: broken (details in log)".to_string()
        }
        "python_runtime_missing" => {
            "OCR engine: broken (Python runtime missing)".to_string()
        }
        _ => "OCR engine: broken (details in log)".to_string(),
    }
}

fn one_line(text: &str, limit: usize) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() <= limit {
        line
    } else {
        line.chars().take(limit.saturating_sub(1)).collect::<String>() + "…"
    }
}

/// Parse the probe's JSON line out of stdout. The probe may emit other lines
/// (native import banners), so scan from the end for the last parseable object.
fn verdict_from(stdout: &[u8]) -> Option<Health> {
    let text = String::from_utf8_lossy(stdout);
    for line in text.lines().rev() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let Ok(value) = serde_json::from_str::<serde_json::Value>(line) else {
            continue;
        };
        let field = |key: &str| {
            value
                .get(key)
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string()
        };
        let status = field("status");
        let mut reason = field("reason");
        if reason.is_empty() && status == "ok" {
            reason = "ok".to_string();
        }
        return Some(Health {
            status,
            reason,
            detail: field("detail"),
        });
    }
    None
}

/// Run the probe with a bounded timeout; never panics, never fails bootstrap.
///
/// Spawn failure => `python_runtime_missing`; timeout (60 s, child killed) =>
/// `paddle_import_failed` with a "timed out" detail; unparseable stdout =>
/// `python_runtime_missing` with the stderr tail.
pub fn run(py: &Path, backend_dir: &Path, env: &[(String, String)]) -> Health {
    let outcome = proc::run_oneshot_timeout(
        py,
        &["ocr_health.py", "--json"],
        backend_dir,
        env,
        "ocr-health",
        60,
    );
    match outcome {
        Err(e) => Health {
            status: "error".to_string(),
            reason: "python_runtime_missing".to_string(),
            detail: one_line(&format!("cannot start python: {e}"), 300),
        },
        Ok(None) => Health {
            status: "error".to_string(),
            reason: "paddle_import_failed".to_string(),
            detail: "ocr_health.py timed out after 60s".to_string(),
        },
        Ok(Some(out)) => {
            if let Some(health) = verdict_from(&out.stdout) {
                return health;
            }
            let stderr = String::from_utf8_lossy(&out.stderr);
            let tail: Vec<&str> = stderr
                .lines()
                .rev()
                .take(3)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect();
            Health {
                status: "error".to_string(),
                reason: "python_runtime_missing".to_string(),
                detail: one_line(&tail.join(" | "), 300),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_reason_code_has_a_checklist_line() {
        for code in ["ok", "not_installed", "paddle_import_failed",
                     "paddleocr_import_failed", "models_missing",
                     "python_runtime_missing", "avx_missing", "something_new"] {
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
}
