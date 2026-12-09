"""OCR health cache/orchestration for the studio API (spec 6.5).

The checks themselves live in the Django-free CLI `backend/ocr_health.py`;
this module only runs it as a child process, caches the verdict and maps
reason codes to the Persian copy the studio shows. Never re-implement a
check here (spec section 5).
"""
from __future__ import annotations

import json
import os
import subprocess
import sys
from datetime import datetime, timezone
from pathlib import Path

CACHE_TTL_SECONDS = 30
STALE_SECONDS = 24 * 3600

BACKEND_DIR = Path(__file__).resolve().parent.parent
PROBE = BACKEND_DIR / "ocr_health.py"

PERSIAN: dict[str, str] = {
    "not_installed": "تشخیص خودکار متن هنوز نصب نیست. با نصب ابزار AI فعال می‌شود.",
    "avx_missing": "پردازندهٔ این رایانه از AVX پشتیبانی نمی‌کند و استخراج خودکار متن در دسترس نیست. می‌توانید متن حباب‌ها را دستی وارد و ترجمه کنید.",
    "paddle_import_failed": "موتور تشخیص متن (OCR) روی این سیستم اجرا نمی‌شود.",
    # ai.rs derives this code when the warmup child crashes before RESULT.
    "paddleocr_import_failed": "موتور تشخیص متن (OCR) روی این سیستم اجرا نمی‌شود.",
    "models_missing": "مدل‌های زبانی OCR دانلود نشده‌اند.",
    "python_runtime_missing": "فایل‌های برنامه آسیب دیده‌اند — برنامه را دوباره نصب کنید.",
    "unknown": "موتور تشخیص متن در دسترس نیست.",
}

FIXES: dict[str, str] = {
    "not_installed": "نصب ابزار AI",
    "avx_missing": "متن حباب‌ها را دستی وارد کنید",
    "paddle_import_failed": "تلاش دوباره",
    "paddleocr_import_failed": "تلاش دوباره",
    "models_missing": "تلاش دوباره",
    "python_runtime_missing": "نصب مجدد",
    "unknown": "تلاش دوباره",
}

_cache: dict | None = None
_cache_at: datetime | None = None


def health_file_path() -> Path | None:
    local = os.environ.get("LOCALAPPDATA")
    return Path(local) / "Vira" / "ocr-health.json" if local else None


def marker_path() -> Path | None:
    local = os.environ.get("LOCALAPPDATA")
    return Path(local) / "Vira" / "site-packages" / ".vira-ai-ok" if local else None


def _error(reason: str, detail: str = "") -> dict:
    return {
        "status": "error",
        "avx": True,
        "engine": "PP-OCRv6",
        "reason": reason,
        "detail": detail or None,
        "ai_packages": "not_installed" if reason == "not_installed" else "installed",
        "updated_at": datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
    }


def read_cache() -> dict | None:
    path = health_file_path()
    if path is None:
        return None
    try:
        data = json.loads(path.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return None
    return data if isinstance(data, dict) else None


def is_stale(data: dict, now: datetime | None = None) -> bool:
    if not isinstance(data, dict):
        return True
    try:
        ts = datetime.strptime(data["updated_at"], "%Y-%m-%dT%H:%M:%SZ") \
            .replace(tzinfo=timezone.utc)
    except (KeyError, TypeError, ValueError):
        return True
    now = now or datetime.now(timezone.utc)
    if (now - ts).total_seconds() > STALE_SECONDS:
        return True
    marker = marker_path()
    try:
        if marker is not None and marker.is_file():
            marker_mtime = datetime.fromtimestamp(marker.stat().st_mtime,
                                                  tz=timezone.utc)
            if ts < marker_mtime:
                return True
    except OSError:
        pass
    return False


def run_probe() -> dict:
    """Run the shared probe once; map every failure to an error verdict."""
    try:
        proc = subprocess.run(
            [sys.executable, str(PROBE), "--json"],
            capture_output=True, text=True, timeout=60,
            cwd=str(BACKEND_DIR),
        )
    except subprocess.TimeoutExpired:
        return _error("paddle_import_failed", "ocr_health.py timed out after 60s")
    except OSError as exc:
        return _error("python_runtime_missing", f"cannot start python: {exc}")

    for line in reversed((proc.stdout or "").splitlines()):
        line = line.strip()
        if not line:
            continue
        try:
            data = json.loads(line)
        except ValueError:
            continue
        if isinstance(data, dict):
            return data
    stderr_tail = " | ".join((proc.stderr or "").splitlines()[-3:])
    return _error("paddle_import_failed", stderr_tail[:300])


def get_health(force: bool = False) -> dict:
    """Cached health verdict. Never raises: this runs on the Extract path."""
    global _cache, _cache_at
    now = datetime.now(timezone.utc)
    if (
        not force
        and _cache is not None
        and _cache_at is not None
        and (now - _cache_at).total_seconds() < CACHE_TTL_SECONDS
    ):
        return _cache
    data = read_cache()
    if data is None or is_stale(data, now):
        try:
            data = run_probe()
        except Exception as exc:  # noqa: BLE001 - the request path must not die
            data = _error("paddle_import_failed", f"probe failed: {exc}")
    _cache, _cache_at = data, now
    return data


def preflight(health: dict) -> dict | None:
    """None when the engine can run; else a 400-ready Persian payload."""
    health = health or {}
    if health.get("status") == "ok":
        return None
    code = health.get("reason") or "paddle_import_failed"
    return {
        "error": PERSIAN.get(code, PERSIAN["unknown"]),
        "code": code,
        "fix": FIXES.get(code, FIXES["unknown"]),
        "detail": (health.get("detail") or "")[:300],
    }
