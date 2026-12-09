"""OCR engine health probe — the single source of OCR checks (spec 6.4/6.5).

Django-free on purpose: the launcher runs it in a child process during the
bootstrap checklist, the backend runs it in a child process when its cached
health is stale, and a native OCR crash must not take either down.

Protocol:
    python ocr_health.py --json     -> one JSON line on stdout, always writes
                                       the health file, exit 0 = healthy / 2 = not.
    The health file path is `%LOCALAPPDATA%\\Vira\\ocr-health.json` (override
    with VIRA_HEALTH_OUT) — the exact file `ai.rs::write_health` writes after
    Install AI, so both writers share one schema.

Reason codes: `ok`, `not_installed`, `paddle_import_failed`, `models_missing`,
`python_runtime_missing`. `paddleocr_import_failed` is never produced here, but
ai.rs writes it when the warmup child crashes before printing RESULT, so
consumers of the health file must treat it like `paddle_import_failed`.

Test hook: VIRA_HEALTH_FORCE = ok | not_installed | paddle_import_failed |
models_missing short-circuits check() so the CLI can be tested under forced
conditions (spec section 8) without damaging a real install.

Note: AVX is recorded as information only — the owner removed AVX gating in
commit 8fd136e ("paddle runs without it"); it never fails a check here.
"""
from __future__ import annotations

import ctypes
import importlib.util
import json
import os
import sys
from datetime import datetime, timezone
from pathlib import Path

# The embeddable interpreter runs with a ._pth file, which can leave the
# script's directory out of sys.path; ai_warmup lives next to this file.
_HERE = str(Path(__file__).resolve().parent)
if _HERE not in sys.path:
    sys.path.append(_HERE)

from ai_warmup import missing_model_files, ocr_models_dir  # noqa: E402

FRESH_SECONDS = 24 * 3600
REASON_OK = "ok"


def _one_line(text: object, limit: int = 300) -> str:
    line = " | ".join(str(text).splitlines()).strip()
    return line if len(line) <= limit else line[: limit - 1] + "…"


def avx_present() -> bool:
    """Informational only (see module docstring) — never gates a check."""
    if sys.platform == "win32":
        try:
            return bool(ctypes.windll.kernel32.IsProcessorFeaturePresent(39))
        except Exception:  # noqa: BLE001
            return True
    return True


def health_file_path(env: dict | None = None) -> Path | None:
    env = os.environ if env is None else env
    override = env.get("VIRA_HEALTH_OUT")
    if override:
        return Path(override)
    local = env.get("LOCALAPPDATA")
    return Path(local) / "Vira" / "ocr-health.json" if local else None


def marker_path(env: dict | None = None) -> Path | None:
    local = (os.environ if env is None else env).get("LOCALAPPDATA")
    return Path(local) / "Vira" / "site-packages" / ".vira-ai-ok" if local else None


def _result(status: str, reason: str, detail: str = "", env: dict | None = None) -> dict:
    installed = "not_installed" if reason == "not_installed" else "installed"
    return {
        "status": status,
        "avx": avx_present(),
        "engine": "PP-OCRv6",
        "reason": reason,
        "detail": detail or None,
        "ai_packages": installed,
        "updated_at": datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
    }


def check(env: dict | None = None) -> dict:
    env = os.environ if env is None else env
    forced = (env.get("VIRA_HEALTH_FORCE") or "").strip().lower()
    if forced == "ok":
        return _result("ok", "ok", "", env)
    if forced in ("not_installed", "paddle_import_failed", "models_missing"):
        detail = {"not_installed": "",
                  "paddle_import_failed": "forced by VIRA_HEALTH_FORCE",
                  "models_missing": "forced by VIRA_HEALTH_FORCE"}[forced]
        return _result("error", forced, detail, env)

    if importlib.util.find_spec("paddleocr") is None:
        return _result("error", "not_installed", "", env)

    for module in ("paddleocr", "onnxruntime"):
        try:
            __import__(module)
        except Exception as exc:  # noqa: BLE001 - any import failure is fatal
            return _result("error", "paddle_import_failed", f"{module}: {_one_line(exc)}", env)

    root = ocr_models_dir()
    if root is None:
        return _result("error", "models_missing", "models dir not found", env)
    missing = missing_model_files(root)
    if missing:
        return _result("error", "models_missing", "missing: " + ", ".join(missing), env)
    return _result("ok", "ok", "", env)


def is_fresh(data: dict, now: datetime | None = None, env: dict | None = None) -> bool:
    """Fast path: a recent file whose AI-package state still matches the marker."""
    env = os.environ if env is None else env
    try:
        ts = datetime.strptime(data["updated_at"], "%Y-%m-%dT%H:%M:%SZ") \
            .replace(tzinfo=timezone.utc)
    except (KeyError, TypeError, ValueError):
        return False
    now = now or datetime.now(timezone.utc)
    if (now - ts).total_seconds() > FRESH_SECONDS:
        return False
    marker = marker_path(env)
    if marker is None:
        return True
    says_installed = data.get("ai_packages") == "installed"
    return says_installed == marker.is_file()


def main(argv: list[str] | None = None) -> int:
    argv = sys.argv[1:] if argv is None else argv
    for stream in (sys.stdout, sys.stderr):
        try:
            stream.reconfigure(encoding="utf-8", errors="replace")
        except (AttributeError, OSError):
            pass

    path = health_file_path()
    if "--fast" in argv and path is not None and path.is_file():
        try:
            cached = json.loads(path.read_text(encoding="utf-8"))
        except (OSError, ValueError):
            cached = None
        if cached and is_fresh(cached):
            if "--json" in argv:
                print(json.dumps(cached, ensure_ascii=False), flush=True)
            return 0 if cached.get("status") == "ok" else 2

    data = check()
    if path is not None:
        try:
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(json.dumps(data, ensure_ascii=False), encoding="utf-8")
        except OSError:
            pass
    if "--json" in argv:
        print(json.dumps(data, ensure_ascii=False), flush=True)
    return 0 if data["status"] == "ok" else 2


if __name__ == "__main__":
    raise SystemExit(main())
