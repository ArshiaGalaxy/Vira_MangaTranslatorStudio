import os
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from django.test import SimpleTestCase

from comic_translator import ocr as ocr_mod
from comic_translator.config import OCRConfig
from comic_translator.exceptions import OCRError


def _fake_models_root() -> str:
    tmp = tempfile.mkdtemp(prefix="ocr-models-")
    det = Path(tmp) / "PP-OCRv6_medium_det"
    det.mkdir(parents=True)
    (det / "inference.onnx").write_bytes(b"x")
    return tmp


class OnnxEngineTests(SimpleTestCase):
    def setUp(self):
        ocr_mod._ocr_cache.clear()

    def tearDown(self):
        ocr_mod._ocr_cache.clear()

    @mock.patch("paddleocr.PaddleOCR")
    def test_default_instance_uses_onnx_engine_and_local_dirs(self, mock_cls):
        root = _fake_models_root()
        with mock.patch.dict(os.environ, {"VIRA_OCR_MODELS": root}):
            ocr_mod._get_ocr(None)
        kwargs = mock_cls.call_args.kwargs
        self.assertEqual(kwargs["engine"], "onnxruntime")
        self.assertEqual(kwargs["device"], "cpu")
        self.assertIs(kwargs["use_textline_orientation"], False)
        self.assertEqual(kwargs["text_detection_model_dir"], str(Path(root) / "PP-OCRv6_medium_det"))
        self.assertEqual(kwargs["text_recognition_model_dir"], str(Path(root) / "PP-OCRv6_medium_rec"))
        self.assertEqual(kwargs["textline_orientation_model_dir"], str(Path(root) / "PP-LCNet_x1_0_textline_ori"))
        self.assertNotIn("lang", kwargs)
        self.assertNotIn("precision", kwargs)
        self.assertNotIn("ocr_version", kwargs)
        self.assertEqual(kwargs["text_det_limit_side_len"], 1920)
        self.assertEqual(kwargs["text_det_box_thresh"], 0.3)
        self.assertEqual(kwargs["text_det_thresh"], 0.2)
        self.assertEqual(kwargs["text_det_unclip_ratio"], 2.0)
        self.assertEqual(kwargs["text_rec_score_thresh"], 0.3)

    @mock.patch("paddleocr.PaddleOCR")
    def test_config_instance_enables_angle_cls_and_caches(self, mock_cls):
        root = _fake_models_root()
        cfg = OCRConfig()  # ocr_enable_angle_cls defaults to True
        with mock.patch.dict(os.environ, {"VIRA_OCR_MODELS": root}):
            ocr_mod._get_ocr(cfg)
            ocr_mod._get_ocr(cfg)
        self.assertEqual(mock_cls.call_count, 1)  # second call hit the cache
        kwargs = mock_cls.call_args.kwargs
        self.assertIs(kwargs["use_textline_orientation"], True)
        self.assertEqual(kwargs["text_det_limit_side_len"], int(cfg.ocr_det_limit_side_len))

    def test_env_var_disables_model_source_check(self):
        self.assertEqual(os.environ.get("PADDLE_PDX_DISABLE_MODEL_SOURCE_CHECK"), "True")

    def test_missing_models_raise_clear_error_before_construction(self):
        with mock.patch.object(ocr_mod, "ocr_models_dir", return_value=None):
            with self.assertRaises(OCRError) as ctx:
                ocr_mod._get_ocr(None)
        self.assertIn("Install AI", str(ctx.exception))

    def test_env_override_resolves_models_dir(self):
        root = _fake_models_root()
        with mock.patch.dict(os.environ, {"VIRA_OCR_MODELS": root}):
            self.assertEqual(ocr_mod.ocr_models_dir(), Path(root))
