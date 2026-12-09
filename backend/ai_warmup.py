"""Prepare and verify the PP-OCRv6 ONNX OCR model set (Install AI final phase).

Protocol (parsed by desktop/src-tauri/src/ai.rs):
    CHECK <name> OK|FAIL <detail>
    RESULT OK
    RESULT FAIL <reason_code> <detail>
Exit code 0 on success, 2 on failure.
"""

from __future__ import annotations

import os
import sys
from pathlib import Path

REQUIRED_MODELS = (
    "PP-OCRv6_medium_det",
    "PP-OCRv6_medium_rec",
    "PP-LCNet_x1_0_textline_ori",
)
REQUIRED_FILES = ("inference.onnx", "inference.yml")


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


def ocr_models_dir() -> Path | None:
    # Keep in sync with comic_translator.ocr.ocr_models_dir — source of truth.
    candidates = []
    env = os.environ.get("VIRA_OCR_MODELS")
    if env:
        candidates.append(Path(env))
    candidates.append(Path(__file__).resolve().parent / "studio_engine" / "models" / "ocr")
    candidates.append(Path(os.environ.get("LOCALAPPDATA", "")) / "Vira Translator Studio" / "models" / "ocr")
    for cand in candidates:
        if (cand / "PP-OCRv6_medium_det" / "inference.onnx").is_file():
            return cand
    return None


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

    Construction errors are often generic, so the on-disk check is what
    tells the user which model failed.
    """
    detail = f"{type(exc).__name__}: {exc}"
    missing = missing_model_files(models_dir)
    if missing:
        detail += " | missing: " + ", ".join(missing)
    return detail


def warm_up(root: Path) -> None:
    import numpy as np
    from paddleocr import PaddleOCR

    ocr = PaddleOCR(
        text_detection_model_name="PP-OCRv6_medium_det",
        text_detection_model_dir=str(root / "PP-OCRv6_medium_det"),
        text_recognition_model_name="PP-OCRv6_medium_rec",
        text_recognition_model_dir=str(root / "PP-OCRv6_medium_rec"),
        textline_orientation_model_name="PP-LCNet_x1_0_textline_ori",
        textline_orientation_model_dir=str(root / "PP-LCNet_x1_0_textline_ori"),
        engine="onnxruntime",
        device="cpu",
        use_doc_orientation_classify=False,
        use_doc_unwarping=False,
        use_textline_orientation=True,
        text_det_limit_side_len=960,
        text_det_limit_type="max",
    )
    image = np.full((96, 320, 3), 255, dtype=np.uint8)
    image[30:60, 40:280] = 0
    list(ocr.predict(image))


def main() -> int:
    _configure_stdio()
    os.environ.setdefault("PADDLE_PDX_DISABLE_MODEL_SOURCE_CHECK", "True")

    for module in ("paddleocr", "onnxruntime"):
        try:
            __import__(module)
        except Exception as exc:  # noqa: BLE001 - any import failure is fatal
            _check(f"{module}_import", False, exc)
            # Legacy code string mapped by ai.rs ("paddle_import_failed" arm) —
            # kept verbatim though paddle is no longer checked.
            _result("paddle_import_failed", f"{module}: {exc}")
            return 2
        _check(f"{module}_import", True)

    root = ocr_models_dir()
    if root is None:
        _check("models", False, "models dir not found")
        _result("models_missing", "models dir not found")
        return 2

    try:
        warm_up(root)
    except Exception as exc:  # noqa: BLE001
        detail = model_failure_detail(exc, root)
        _check("models", False, detail)
        _result("models_missing", detail)
        return 2

    missing = missing_model_files(root)
    if missing:
        _check("models", False, ", ".join(missing))
        _result("models_missing", "missing: " + ", ".join(missing))
        return 2

    _check("models", True)
    _result()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
