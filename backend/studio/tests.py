"""Tests for chapter link import extraction.

Covers the stubborn-page upgrade: browser-like request headers, embedded
structured-data extraction (JSON-LD / Astro props), the MangaPlus API
adapter (protobuf), and honest error messages.
"""
import gzip
import json
import os
import tempfile
from unittest import mock

from django.core import signing
from django.test import SimpleTestCase

from . import chapter_import as ci


# ── Synthetic protobuf helpers (mirror the real MangaPlus wire format) ──────

def _varint(n: int) -> bytes:
    out = bytearray()
    while True:
        b = n & 0x7F
        n >>= 7
        out.append(b | (0x80 if n else 0))
        if not n:
            return bytes(out)


def _fld(field: int, payload: bytes) -> bytes:
    """Length-delimited field (wire type 2)."""
    return _varint((field << 3) | 2) + _varint(len(payload)) + payload


def _fld_str(field: int, value: str) -> bytes:
    return _fld(field, value.encode())


def synth_manga_page(url: str, xor_hex: str = "") -> bytes:
    """A Page message containing mangaPage{imageUrl, encryptionKey}."""
    body = _fld_str(1, url)
    if xor_hex:
        body += _fld_str(5, xor_hex)
    return _fld(1, body)  # Page.mangaPage


def synth_success(pages: list, vw_token: str = "vw-token-abc") -> bytes:
    """Response{success{mangaViewer{pages[], vwToken}}}."""
    viewer = b"".join(_fld(1, p) for p in pages) + _fld_str(19, vw_token)
    return _fld(1, _fld(9, viewer))  # Response.success, SuccessResult.mangaViewer


def synth_error(title: str = "Account Banned", detail: str = "You have been banned") -> bytes:
    """Response{error{...{title, detail}}} mirroring the captured payload."""
    message = _fld_str(1, title) + _fld_str(2, detail)
    return _fld(2, _fld(2, message))


class BrowserHeaderTests(SimpleTestCase):
    def test_default_headers_look_like_a_browser(self):
        headers = ci.BROWSER_HEADERS
        self.assertTrue(headers["User-Agent"].startswith("Mozilla/5.0"))
        self.assertIn("text/html", headers["Accept"])
        self.assertIn("Accept-Language", headers)
        self.assertEqual(headers["Accept-Encoding"], "identity")

    def test_request_headers_force_host_and_encoding(self):
        parts = ci.public_url("https://example.com/chapter/1?x=1")
        headers = ci._request_headers(parts, {"User-Agent": "CustomUA/1.0", "session-token": "abc"})
        self.assertEqual(headers["User-Agent"], "CustomUA/1.0")   # extra wins
        self.assertEqual(headers["session-token"], "abc")
        self.assertEqual(headers["Host"], "example.com")          # always derived
        self.assertEqual(headers["Accept-Encoding"], "identity")  # never overridden


class HttpErrorTests(SimpleTestCase):
    def test_403_message_says_the_site_refused(self):
        message = ci.http_error_message(403)
        self.assertIn("refused", message.lower())
        self.assertIn("403", message)

    def test_429_message_mentions_rate_limiting(self):
        self.assertIn("rate", ci.http_error_message(429).lower())

    def test_unknown_status_includes_code(self):
        self.assertIn("HTTP 500", ci.http_error_message(500))


class BodyDecodeTests(SimpleTestCase):
    def test_gzip_body_is_decompressed(self):
        raw = gzip.compress(b"hello page")
        self.assertEqual(ci.decode_body(raw, "gzip"), b"hello page")

    def test_identity_body_passes_through(self):
        self.assertEqual(ci.decode_body(b"plain", "identity"), b"plain")

    def test_unsupported_encoding_raises(self):
        with self.assertRaises(ValueError):
            ci.decode_body(b"x", "br")


class EmbeddedExtractionTests(SimpleTestCase):
    def test_json_ld_image_urls_are_found(self):
        html = (
            '<script type="application/ld+json">'
            '{"image": "https://cdn.example.com/covers/one.webp",'
            ' "url": "https://example.com/chapter/1"}'
            "</script>"
        )
        urls = ci.embedded_image_urls(html, "https://example.com/chapter/1")
        self.assertEqual(urls, ["https://cdn.example.com/covers/one.webp"])

    def test_astro_island_props_urls_are_found(self):
        # Astro serialises props HTML-escaped inside the attribute.
        html = (
            '<astro-island props="{&quot;pages&quot;:[1,[[0,{&quot;url&quot;:'
            '[0,&quot;https://cdn.asurascans.com/chapters/x/833778.webp?v=1&quot;]}]]]}">'
            "</astro-island>"
        )
        urls = ci.embedded_image_urls(html, "https://asurascans.com/chapter/1")
        self.assertEqual(urls, ["https://cdn.asurascans.com/chapters/x/833778.webp?v=1"])

    def test_non_image_urls_are_ignored(self):
        html = '<a href="https://example.com/about">about</a>'
        self.assertEqual(ci.embedded_image_urls(html, "https://example.com/"), [])

    def test_relative_urls_resolve_against_base(self):
        html = '<script type="application/ld+json">{"image": "/img/cover.png"}</script>'
        urls = ci.embedded_image_urls(html, "https://example.com/chapter/1")
        self.assertEqual(urls, ["https://example.com/img/cover.png"])


class MangaPlusDetectionTests(SimpleTestCase):
    def test_viewer_url_yields_chapter_id(self):
        self.assertEqual(
            ci.mangaplus_chapter_id("https://mangaplus.shueisha.co.jp/viewer/1030387"),
            "1030387",
        )

    def test_viewer_url_with_query_and_slash(self):
        self.assertEqual(
            ci.mangaplus_chapter_id("https://mangaplus.shueisha.co.jp/viewer/1030387/?lang=en"),
            "1030387",
        )

    def test_other_sites_return_none(self):
        self.assertIsNone(ci.mangaplus_chapter_id("https://asurascans.com/comics/x/chapter/1"))
        self.assertIsNone(ci.mangaplus_chapter_id("https://mangaplus.shueisha.co.jp/titles/1"))
        self.assertIsNone(ci.mangaplus_chapter_id("not a url"))

    def test_api_url_carries_expected_params(self):
        url = ci.mangaplus_api_url("123")
        self.assertIn("manga_viewer_v3", url)
        self.assertIn("chapter_id=123", url)
        self.assertIn("clang=eng", url)
        self.assertIn("img_quality=high", url)


class MangaPlusProtobufTests(SimpleTestCase):
    def test_success_payload_yields_pages_and_token(self):
        payload = synth_success([
            synth_manga_page("https://cdn.example.com/p1.webp"),
            synth_manga_page("https://cdn.example.com/p2.webp", xor_hex="0a1b"),
        ], vw_token="tok-1")
        pages, token = ci.parse_manga_viewer(payload)
        self.assertEqual(token, "tok-1")
        self.assertEqual(pages[0], {"url": "https://cdn.example.com/p1.webp", "xor": ""})
        self.assertEqual(pages[1], {"url": "https://cdn.example.com/p2.webp", "xor": "0a1b"})

    def test_banner_only_pages_are_skipped(self):
        banner_page = _fld(2, _fld_str(1, "https://ads.example.com/x"))  # Page.bannerList
        payload = synth_success([synth_manga_page("https://cdn.example.com/p1.webp"), banner_page])
        pages, _ = ci.parse_manga_viewer(payload)
        self.assertEqual([p["url"] for p in pages], ["https://cdn.example.com/p1.webp"])

    def test_error_payload_raises_with_site_message(self):
        with self.assertRaises(ValueError) as ctx:
            ci.parse_manga_viewer(synth_error("Account Banned"))
        self.assertIn("Account Banned", str(ctx.exception))

    def test_garbage_payload_raises_unrecognized(self):
        with self.assertRaises(ValueError):
            ci.parse_manga_viewer(b"\x67\x68garbage-not-protobuf")


class MangaPlusAdapterTests(SimpleTestCase):
    def test_adapter_builds_page_entries_with_metadata(self):
        payload = synth_success([
            synth_manga_page("https://cdn.example.com/p1.webp", xor_hex="0a1b"),
            synth_manga_page("https://cdn.example.com/p2.webp"),
        ], vw_token="tok-9")
        with mock.patch.object(ci, "fetch_public", return_value=(payload, "api-url", "application/x-protobuf")) as fake:
            pages = ci.mangaplus_pages("https://mangaplus.shueisha.co.jp/viewer/1030387")
        # Adapter called the API once, after detecting the viewer URL.
        self.assertEqual(fake.call_count, 1)
        api_url = fake.call_args[0][0]
        self.assertIn("chapter_id=1030387", api_url)
        self.assertEqual(pages[0]["label"], "Page 1")
        self.assertEqual(pages[0]["xor"], "0a1b")
        self.assertIn("Plus-Vw-Token", pages[0]["headers"])
        self.assertEqual(pages[0]["headers"]["Plus-Vw-Token"], "tok-9")
        self.assertEqual(pages[1]["label"], "Page 2")
        self.assertNotIn("xor", pages[1])  # no key → no xor entry

    def test_adapter_propagates_site_refusal(self):
        with mock.patch.object(ci, "fetch_public", return_value=(synth_error("Account Banned"), "api", "application/x-protobuf")):
            with self.assertRaises(ValueError) as ctx:
                ci.mangaplus_pages("https://mangaplus.shueisha.co.jp/viewer/1030387")
        self.assertIn("Account Banned", str(ctx.exception))

    def test_adapter_returns_none_for_non_viewer_urls(self):
        self.assertIsNone(ci.mangaplus_pages("https://example.com/chapter/1"))


class DiscoverTests(SimpleTestCase):
    SHELL_HTML = '<html><body><div id="app"></div><script src="/js/app.js"></script></body></html>'

    def test_adapter_used_when_html_has_no_images(self):
        api_payload = synth_success([synth_manga_page("https://cdn.example.com/p1.webp")])
        with mock.patch.object(ci, "fetch_public", side_effect=[
            (self.SHELL_HTML.encode(), "https://mangaplus.shueisha.co.jp/viewer/1030387", "text/html"),
            (api_payload, "https://jumpg-webapi.tokyo-cdn.com/api/manga_viewer_v3", "application/x-protobuf"),
        ]):
            result = ci.discover_chapter("https://mangaplus.shueisha.co.jp/viewer/1030387")
        self.assertEqual(result["images"][0]["url"], "https://cdn.example.com/p1.webp")
        payload = signing.loads(result["token"], salt="chapter-pages")
        self.assertEqual(payload["pages"][0]["url"], "https://cdn.example.com/p1.webp")
        self.assertEqual(payload["pages"][0]["label"], "Page 1")

    def test_js_shell_without_adapter_raises_javascript_error(self):
        with mock.patch.object(ci, "fetch_public", return_value=(self.SHELL_HTML.encode(), "https://example.com/x", "text/html")):
            with self.assertRaises(ValueError) as ctx:
                ci.discover_chapter("https://example.com/x")
        self.assertIn("JavaScript", str(ctx.exception))

    def test_plain_page_still_discovered_with_labels(self):
        html = b'<img src="https://cdn.example.com/1.jpg" alt="Page 1"><img src="https://cdn.example.com/2.jpg">'
        with mock.patch.object(ci, "fetch_public", return_value=(html, "https://example.com/c/1", "text/html")):
            result = ci.discover_chapter("https://example.com/c/1")
        self.assertEqual(len(result["images"]), 2)
        self.assertEqual(result["images"][0]["label"], "Page 1")
        payload = signing.loads(result["token"], salt="chapter-pages")
        self.assertEqual([p["url"] for p in payload["pages"]],
                         ["https://cdn.example.com/1.jpg", "https://cdn.example.com/2.jpg"])


class SelectedUrlsTests(SimpleTestCase):
    class Project:
        pk = 7

    def test_new_pages_token_roundtrip(self):
        token = signing.dumps({"pages": [{"url": "https://x/1.jpg", "label": "Page 1"}]}, salt="chapter-pages")
        pages = ci.selected_urls(self.Project(), token, [0])
        self.assertEqual(pages, [{"url": "https://x/1.jpg", "label": "Page 1"}])

    def test_legacy_urls_token_still_accepted(self):
        token = signing.dumps({"urls": ["https://x/1.jpg"]}, salt="chapter-pages")
        pages = ci.selected_urls(self.Project(), token, [0])
        self.assertEqual(pages, [{"url": "https://x/1.jpg", "label": ""}])

    def test_out_of_range_index_rejected(self):
        token = signing.dumps({"pages": [{"url": "https://x/1.jpg"}]}, salt="chapter-pages")
        with self.assertRaises(ValueError):
            ci.selected_urls(self.Project(), token, [3])


class ImportHelpersTests(SimpleTestCase):
    def test_normalize_entry_wraps_plain_urls(self):
        self.assertEqual(ci.normalize_entry("https://x/1.jpg"), {"url": "https://x/1.jpg"})

    def test_normalize_entry_passes_dicts_through(self):
        entry = {"url": "https://x/1.jpg", "xor": "0a1b"}
        self.assertIs(ci.normalize_entry(entry), entry)

    def test_xor_decrypt_roundtrip(self):
        key_hex = "0a1b2c"
        plain = b"\x89PNG\r\n\x1a\n some image bytes"
        key = bytes.fromhex(key_hex)
        encrypted = bytes(b ^ key[i % len(key)] for i, b in enumerate(plain))
        self.assertEqual(ci.xor_decrypt(encrypted, key_hex), plain)

    def test_xor_decrypt_rejects_malformed_key(self):
        with self.assertRaises(ValueError):
            ci.xor_decrypt(b"data", "zz-not-hex")


class NoImagesErrorTests(SimpleTestCase):
    def test_app_shell_message_mentions_javascript(self):
        message = ci.no_images_error('<html><body><div id="app"></div></body></html>')
        self.assertIn("JavaScript", message)

    def test_plain_page_keeps_login_hint(self):
        message = ci.no_images_error("<html><body><p>hello</p></body></html>")
        self.assertIn("No page images found", message)

class OcrVersionNormalizationTests(SimpleTestCase):
    def test_legacy_ocr_version_in_config_is_ignored(self):
        from comic_translator.config import load_config

        with tempfile.NamedTemporaryFile(
            "w", suffix=".json", delete=False, encoding="utf-8"
        ) as f:
            json.dump({"ocr": {"ocr_version": "PP-OCRv3"}}, f)
            path = f.name
        try:
            self.assertEqual(load_config(path).ocr.ocr_version, "PP-OCRv6")
        finally:
            os.unlink(path)
