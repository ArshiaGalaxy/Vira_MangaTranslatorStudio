"""Prepare and verify the PP-OCRv6 OCR model set (Install AI final phase).

Protocol (parsed by desktop/src-tauri/src/ai.rs):
    CHECK <name> OK|FAIL <detail>
    RESULT OK
    RESULT FAIL <reason_code> <detail>
Exit code 0 on success, 2 on failure.
"""

from __future__ import annotations

import ctypes
import os
import sys
from pathlib import Path

REQUIRED_MODELS = (
    "PP-OCRv6_medium_det",
    "PP-OCRv6_medium_rec",
    "PP-LCNet_x1_0_textline_ori",
)
REQUIRED_FILES = ("inference.json", "inference.pdiparams")


def _one_line(text: object, limit: int = 300) -> str:
    line = " | ".join(str(text).splitlines()).strip()
    return line if len(line) <= limit else line[: limit - 1] + "…"


def _configure_stdio() -> None:
    """Windows pipes give Python the ANSI code page. A detail outside it
    (e.g. a Persian user-profile path) would raise inside the error handler
    and swallow the CHECK/RESULT lines, so force UTF-8 with replacement."""
    for stream in (sys.stdout, sys.stderr):
        try:
            stream.reconfigure(encoding="utf-8", errors="replace")
        except (AttributeError, OSError):
            pass


def _check(name: str, ok: bool, detail: str = "") -> None:
    print(f"CHECK {name} {'OK' if ok else 'FAIL'} {_one_line(detail)}".rstrip(), flush=True)


def _result(code: str = "", detail: str = "") -> None:
    if code:
        print(f"RESULT FAIL {code} {_one_line(detail)}".rstrip(), flush=True)
    else:
        print("RESULT OK", flush=True)


def avx_available() -> bool:
    if os.environ.get("VIRA_FORCE_NO_AVX"):
        return False
    if sys.platform == "win32":
        # PF_AVX_INSTRUCTIONS_AVAILABLE = 39
        return bool(ctypes.windll.kernel32.IsProcessorFeaturePresent(39))
    return True


def paddlex_models_dir() -> Path:
    cache = os.environ.get("PADDLE_PDX_CACHE_HOME") or (Path.home() / ".paddlex")
    return Path(cache) / "official_models"


def missing_model_files(models_dir: Path) -> list[str]:
    missing: list[str] = []
    for name in REQUIRED_MODELS:
        for file in REQUIRED_FILES:
            path = models_dir / name / file
            if not path.is_file() or path.stat().st_size == 0:
                missing.append(f"{name}/{file}")
    return missing


def model_failure_detail(exc: BaseException, models_dir: Path) -> str:
    """One-line failure text that always names the model files still missing.

    PaddleX's download error is often generic ("No model source is
    available"), so the on-disk check is what tells the user which model
    failed.
    """
    detail = f"{type(exc).__name__}: {exc}"
    missing = missing_model_files(models_dir)
    if missing:
        detail += " | missing: " + ", ".join(missing)
    return detail


def warm_up() -> None:
    import numpy as np
    from paddleocr import PaddleOCR

    ocr = PaddleOCR(
        lang="en",
        device="cpu",
        ocr_version="PP-OCRv6",
        use_doc_orientation_classify=False,
        use_doc_unwarping=False,
        use_textline_orientation=True,
        text_det_limit_side_len=960,
        text_det_limit_type="max",
        precision="fp16",
    )
    image = np.full((96, 320, 3), 255, dtype=np.uint8)
    image[30:60, 40:280] = 0
    list(ocr.predict(image))


def main() -> int:
    _configure_stdio()
    if not avx_available():
        _check("avx", False, "this CPU does not support AVX")
        _result("avx_missing", "PaddlePaddle requires a CPU with AVX support")
        return 2
    _check("avx", True)

    for module in ("paddle", "paddleocr", "onnxruntime"):
        try:
            __import__(module)
        except Exception as exc:  # noqa: BLE001 - any import failure is fatal
            _check(f"{module}_import", False, exc)
            _result("paddle_import_failed", f"{module}: {exc}")
            return 2
        _check(f"{module}_import", True)

    try:
        warm_up()
    except Exception as exc:  # noqa: BLE001
        detail = model_failure_detail(exc, paddlex_models_dir())
        _check("models", False, detail)
        _result("models_missing", detail)
        return 2

    missing = missing_model_files(paddlex_models_dir())
    if missing:
        _check("models", False, ", ".join(missing))
        _result("models_missing", "missing: " + ", ".join(missing))
        return 2

    _check("models", True)
    _result()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
