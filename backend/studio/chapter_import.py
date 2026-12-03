"""Bounded public-web chapter image discovery and staged page imports."""
import gzip
import ipaddress
import json
import re
import socket
import tempfile
import time
import uuid
import warnings
import zlib
from html import unescape as html_unescape
from html.parser import HTMLParser
from io import BytesIO
from pathlib import Path
from urllib.parse import urljoin, urlsplit, urlunsplit

import urllib3
from PIL import Image, ImageOps
from django.core import signing

MAX_PAGES = 300
MAX_IMAGE = 20 * 1024 * 1024
MAX_TOTAL = 500 * 1024 * 1024

# Request headers that mirror a real browser. Several sites (Asura Scans)
# reject requests whose User-Agent identifies a script. SSRF protections
# (pinned DNS, port allow-list, size caps) are unaffected by this.
BROWSER_HEADERS = {
    "User-Agent": ("Mozilla/5.0 (Windows NT 10.0; Win64; x64) "
                   "AppleWebKit/537.36 (KHTML, like Gecko) "
                   "Chrome/152.0.0.0 Safari/537.36"),
    "Accept": "text/html,application/xhtml+xml,application/xml;q=0.9,image/avif,image/webp,*/*;q=0.8",
    "Accept-Language": "en-US,en;q=0.9",
    "Accept-Encoding": "identity",
}


def _request_headers(parts, extra=None):
    """Browser defaults + per-request extras, with Host and encoding pinned."""
    headers = dict(BROWSER_HEADERS)
    if extra:
        headers.update(extra)
    headers["Host"] = parts.netloc
    headers["Accept-Encoding"] = "identity"
    return headers


def http_error_message(status):
    """Honest, specific error text for a non-200 response."""
    if status == 403:
        return "The website refused our request (HTTP 403). It may be blocking automated access."
    if status == 401:
        return "The website requires login (HTTP 401)."
    if status == 404:
        return "The chapter page was not found (HTTP 404)."
    if status == 429:
        return "The website is rate-limiting requests (HTTP 429). Try again in a moment."
    if 500 <= status < 600:
        return f"The website had a server error (HTTP {status}). Try again later."
    return f"The website returned HTTP {status}"


def decode_body(data, encoding):
    """Decode a response body per its Content-Encoding header."""
    enc = (encoding or "identity").strip().lower()
    if enc in ("", "identity"):
        return data
    if enc == "gzip":
        return gzip.decompress(data)
    if enc == "deflate":
        try:
            return zlib.decompress(data)
        except zlib.error:
            return zlib.decompressobj(-zlib.MAX_WBITS).decompress(data)
    raise ValueError(f"Unsupported content encoding: {enc}")


def public_url(url):
    if not isinstance(url, str) or len(url) > 2048 or any(ord(c) < 33 for c in url):
        raise ValueError("Invalid URL")
    parts = urlsplit(url)
    if parts.scheme not in ("http", "https") or not parts.hostname or parts.username or parts.password:
        raise ValueError("Use a public HTTP or HTTPS chapter URL")
    if parts.port not in (None, 80, 443):
        raise ValueError("Only standard web ports are supported")
    return parts


def fetch_public(url, limit, headers=None):
    """Pin validated DNS addresses on the connection, retaining TLS hostname checks."""
    deadline = time.monotonic() + 30
    for _ in range(5):
        parts = public_url(url)
        host = parts.hostname.encode("idna").decode("ascii")
        port = parts.port or (443 if parts.scheme == "https" else 80)
        addresses = {item[4][0] for item in socket.getaddrinfo(host, port, type=socket.SOCK_STREAM)}
        if not addresses or any(not ipaddress.ip_address(ip).is_global for ip in addresses):
            raise ValueError("Only public internet addresses are allowed")
        address = sorted(addresses)[0]
        options = {"timeout": urllib3.Timeout(connect=8, read=8), "maxsize": 1}
        if parts.scheme == "https":
            pool = urllib3.HTTPSConnectionPool(address, port, server_hostname=host,
                assert_hostname=host, cert_reqs="CERT_REQUIRED", **options)
        else:
            pool = urllib3.HTTPConnectionPool(address, port, **options)
        response = None
        try:
            path = urlunsplit(("", "", parts.path or "/", parts.query, ""))
            response = pool.urlopen("GET", path, headers=_request_headers(parts, headers),
                preload_content=False, redirect=False, retries=False)
            if response.status in (301, 302, 303, 307, 308):
                location = response.headers.get("Location")
                if not location:
                    raise ValueError("Invalid redirect")
                url = urljoin(url, location)
                continue
            if response.status != 200:
                raise ValueError(http_error_message(response.status))
            encoding = response.headers.get("Content-Encoding", "identity") or "identity"
            chunks, size = [], 0
            while True:
                if time.monotonic() > deadline:
                    raise ValueError("Download timed out")
                chunk = response.read(65536, decode_content=False)
                if not chunk:
                    break
                size += len(chunk)
                if size > limit:
                    raise ValueError("Download exceeds the size limit")
                chunks.append(chunk)
            body = decode_body(b"".join(chunks), encoding)
            if len(body) > limit:
                raise ValueError("Download exceeds the size limit")
            return body, url, response.headers.get("Content-Type", "")
        finally:
            if response:
                response.close()
            pool.close()
    raise ValueError("Too many redirects")


class ChapterImages(HTMLParser):
    def __init__(self, base):
        super().__init__(convert_charrefs=True)
        self.base = base
        self.images = []
        self.seen = set()
        self.total_found = 0
        self.truncated = False

    def handle_starttag(self, tag, attrs):
        if tag != "img":
            return
        attrs = dict(attrs)
        source = next((attrs.get(k, "").strip() for k in
            ("data-src", "data-lazy-src", "data-original", "data-url", "src")
            if attrs.get(k, "").strip() and not attrs[k].startswith("data:")), "")
        if not source:
            srcset = attrs.get("data-srcset") or attrs.get("srcset") or ""
            source = srcset.split(",")[-1].strip().split(" ")[0]
        if not source:
            return
        url = urljoin(self.base, source)
        try:
            public_url(url)
        except ValueError:
            return
        if url in self.seen:
            return
        self.seen.add(url)
        self.total_found += 1
        if len(self.images) < MAX_PAGES:
            self.images.append({"url": url, "label": attrs.get("alt", "")[:150]})
        else:
            self.truncated = True


# ── Honest failure messages ────────────────────────────────────────────────

def no_images_error(html):
    """Explain *why* no images were found instead of a generic failure."""
    if re.search(r'<(?:div|section)[^>]*\bid=["\'](app|root|__next|__nuxt|___gatsby)["\']',
                 html, re.IGNORECASE):
        return ("This reader renders its pages with JavaScript, which this importer "
                "does not run. Try a direct chapter/image URL or another source.")
    return ("No page images found on this page. It may require login, or the chapter "
            "images are delivered another way.")


# ── Embedded structured data (JSON-LD, Astro islands) ──────────────────────

_IMAGE_EXT = (".jpg", ".jpeg", ".png", ".webp", ".gif", ".avif", ".bmp")


def _image_candidate(candidate, base, out, seen):
    if not isinstance(candidate, str) or not candidate or len(candidate) > 2048:
        return
    if candidate.startswith(("data:", "javascript:", "blob:", "#")):
        return
    absolute = urljoin(base, candidate.strip())
    try:
        parts = urlsplit(absolute)
    except ValueError:
        return
    if parts.scheme not in ("http", "https") or not parts.path.lower().endswith(_IMAGE_EXT):
        return
    if absolute in seen:
        return
    seen.add(absolute)
    if len(out) < MAX_PAGES:
        out.append(absolute)


def _walk_json(node, base, out, seen):
    if isinstance(node, str):
        _image_candidate(node, base, out, seen)
    elif isinstance(node, dict):
        for value in node.values():
            _walk_json(value, base, out, seen)
    elif isinstance(node, list):
        for value in node:
            _walk_json(value, base, out, seen)


def embedded_image_urls(html, base):
    """Image URLs buried in JSON-LD blocks and Astro island props."""
    out, seen = [], set()
    for match in re.finditer(
            r'<script[^>]*type=["\']application/ld\+json["\'][^>]*>(.*?)</script>',
            html, re.IGNORECASE | re.DOTALL):
        try:
            data = json.loads(match.group(1))
        except (ValueError, TypeError):
            continue
        _walk_json(data, base, out, seen)
    # Astro serialises props HTML-escaped inside the attribute (quotes become &quot;).
    for match in re.finditer(r'<astro-island\b[^>]*\bprops="([^"]*)"', html, re.IGNORECASE):
        props = html_unescape(match.group(1))
        for url in re.findall(r'https?://[^\s"\'<>\\]+', props):
            _image_candidate(url, base, out, seen)
    return out


# ── MangaPlus adapter (JS-only SPA reader) ─────────────────────────────────
#
# mangaplus.shueisha.co.jp serves an empty <div id="app"> shell; chapter pages
# come from the manga_viewer_v3 protobuf API. The wire format (extracted from
# the site's own bundle) is:
#   Response { 1: SuccessResult success, 2: ErrorResult error }
#   SuccessResult { 9: MangaViewer mangaViewer }
#   MangaViewer { 1: repeated Page pages, 19: string vwToken }
#   Page { oneof: 1: MangaPage, 2: BannerList, ... }
#   MangaPage { 1: string imageUrl, 5: string encryptionKey }
# Page images may be XOR-encrypted with encryptionKey (hex); the viewer fetches
# them with a Plus-Vw-Token header carrying vwToken.

def mangaplus_chapter_id(url):
    """Chapter id from a /viewer/<id> URL, or None for other sites."""
    try:
        parts = public_url(url)
    except ValueError:
        return None
    if parts.hostname != "mangaplus.shueisha.co.jp":
        return None
    match = re.fullmatch(r"/viewer/(\d+)/?", parts.path)
    return match.group(1) if match else None


def mangaplus_api_url(chapter_id):
    return ("https://jumpg-webapi.tokyo-cdn.com/api/manga_viewer_v3"
            f"?avif_enable=yes&chapter_id={chapter_id}"
            "&split=yes&img_quality=high&clang=eng")


def _read_varint(buf, pos):
    value = shift = 0
    while True:
        if pos >= len(buf) or shift > 63:
            raise ValueError("bad varint")
        byte = buf[pos]
        pos += 1
        value |= (byte & 0x7F) << shift
        if not byte & 0x80:
            return value, pos
        shift += 7


def _proto_fields(buf):
    """Yield (field_number, wire_type, value) from a protobuf message."""
    pos, end = 0, len(buf)
    while pos < end:
        tag, pos = _read_varint(buf, pos)
        field, wire = tag >> 3, tag & 7
        if wire == 0:
            value, pos = _read_varint(buf, pos)
        elif wire == 1:
            if pos + 8 > end:
                raise ValueError("truncated fixed64")
            value, pos = buf[pos:pos + 8], pos + 8
        elif wire == 2:
            length, pos = _read_varint(buf, pos)
            if length < 0 or pos + length > end:
                raise ValueError("truncated length-delimited field")
            value, pos = buf[pos:pos + length], pos + length
        elif wire == 5:
            if pos + 4 > end:
                raise ValueError("truncated fixed32")
            value, pos = buf[pos:pos + 4], pos + 4
        else:
            raise ValueError(f"unsupported wire type {wire}")
        yield field, wire, value


def _mangaplus_error_message(buf):
    """Pull the site's own title/detail out of an ErrorResult payload."""
    strings = []
    try:
        for field, wire, value in _proto_fields(buf):
            if field == 2 and wire == 2:  # ErrorResult.message {1: title, 2: detail}
                try:
                    for inner_field, inner_wire, inner in _proto_fields(value):
                        if inner_field in (1, 2) and inner_wire == 2:
                            strings.append(inner.decode("utf-8", "replace").strip())
                except ValueError:
                    pass
    except ValueError:
        pass
    if not strings:  # unexpected shape — fall back to printable runs
        strings = [m.decode("ascii") for m in re.findall(rb"[\x20-\x7e]{6,}", buf)]
    title = strings[0] if strings else "request refused"
    detail = " ".join(strings[1:]).strip()
    return f"{title}: {detail}" if detail else title


def _parse_manga_page(buf):
    """Page message → {"url", "xor"} for mangaPage entries, else None."""
    try:
        inner = next((value for field, wire, value in _proto_fields(buf)
                      if field == 1 and wire == 2), None)
        if inner is None:
            return None  # banner / ad / last-page entry — not a chapter image
        url = xor_hex = ""
        for field, wire, value in _proto_fields(inner):
            if field == 1 and wire == 2:
                url = value.decode("utf-8", "replace")
            elif field == 5 and wire == 2:
                xor_hex = value.decode("ascii", "replace")
    except ValueError:
        return None
    if not url.startswith(("http://", "https://")):
        return None
    return {"url": url, "xor": xor_hex}


def parse_manga_viewer(payload):
    """Decode a manga_viewer_v3 response → ([{url, xor}], vw_token)."""
    if not payload:
        raise ValueError("Unrecognized response from MangaPlus")
    try:
        top = list(_proto_fields(bytes(payload)))
    except ValueError as exc:
        raise ValueError("Unrecognized response from MangaPlus") from exc
    error = next((value for field, wire, value in top if field == 2 and wire == 2), None)
    if error is not None:
        raise ValueError("MangaPlus refused the request: "
                         + _mangaplus_error_message(error))
    success = next((value for field, wire, value in top if field == 1 and wire == 2), None)
    if success is None:
        raise ValueError("Unrecognized response from MangaPlus")
    try:
        viewer = next(value for field, wire, value in _proto_fields(success)
                      if field == 9 and wire == 2)
    except (StopIteration, ValueError) as exc:
        raise ValueError("Unrecognized response from MangaPlus") from exc
    pages, token = [], ""
    try:
        for field, wire, value in _proto_fields(viewer):
            if field == 1 and wire == 2:
                page = _parse_manga_page(value)
                if page:
                    pages.append(page)
            elif field == 19 and wire == 2:
                token = value.decode("utf-8", "replace")
    except ValueError as exc:
        raise ValueError("Unrecognized response from MangaPlus") from exc
    return pages, token


def mangaplus_pages(url):
    """Adapter entry point: viewer URL → page entries, or None if not MangaPlus."""
    chapter_id = mangaplus_chapter_id(url)
    if not chapter_id:
        return None
    api_headers = {
        "Accept": "application/json, text/plain, */*",
        "Origin": "https://mangaplus.shueisha.co.jp",
        "Referer": "https://mangaplus.shueisha.co.jp/",
        "session-token": str(uuid.uuid1()),
    }
    data, _, _ = fetch_public(mangaplus_api_url(chapter_id), 4 * 1024 * 1024,
                              headers=api_headers)
    pages, token = parse_manga_viewer(data)
    entries = []
    for index, page in enumerate(pages, 1):
        entry = {"label": f"Page {index}", "url": page["url"]}
        if page.get("xor"):
            entry["xor"] = page["xor"]
        if token:
            entry["headers"] = {"Plus-Vw-Token": token,
                                "Referer": "https://mangaplus.shueisha.co.jp/"}
        entries.append(entry)
    return entries


def discover_chapter(url, project=None):
    """Preview-first discovery: no project required.

    When `project` is given (workspace Link modal), the token is bound to
    that project id as before. When None (Add Project modal), the token
    carries only the page list so it can be used after the project is
    created — avoiding the chicken-egg double-fetch.
    """
    public_url(url)
    data, final_url, content_type = fetch_public(url, 2 * 1024 * 1024)
    if "html" not in content_type.lower():
        raise ValueError("Expected a chapter webpage containing images")
    html = data.decode("utf-8", errors="replace")
    parser = ChapterImages(final_url)
    parser.feed(html)
    images = list(parser.images)
    truncated, total_found = parser.truncated, parser.total_found
    if not images:
        # Images may live in embedded structured data rather than <img> tags.
        images = [{"url": found, "label": ""} for found in embedded_image_urls(html, final_url)]
    if not images:
        # Last resort: site-specific adapters for JS-only readers.
        images = mangaplus_pages(final_url) or []
    if not images:
        raise ValueError(no_images_error(html))
    for index, image in enumerate(images, 1):
        if not image.get("label"):
            image["label"] = f"Page {index}"
    pages = []
    for image in images:
        entry = {"url": image["url"], "label": image["label"]}
        if image.get("xor"):
            entry["xor"] = image["xor"]
        if image.get("headers"):
            entry["headers"] = image["headers"]
        pages.append(entry)
    payload: dict = {"pages": pages}
    if project is not None:
        payload["project"] = str(project.pk)
    token = signing.dumps(payload, salt="chapter-pages", compress=True)
    result: dict = {"images": images, "token": token}
    if truncated:
        result["truncated"] = True
        result["total_found"] = total_found
    return result


def discover(project, url):
    return discover_chapter(url, project=project)


def selected_urls(project, token, indices):
    try:
        data = signing.loads(token, salt="chapter-pages", max_age=1800)
    except signing.BadSignature as exc:
        raise ValueError("Page selection expired; load the link again") from exc
    # Tokens minted by the global preview flow carry no project binding —
    # accept them for any project. Project-bound tokens must still match.
    if data.get("project") is not None and data["project"] != str(project.pk):
        raise ValueError("Page selection belongs to another project")
    if "pages" in data:
        entries = data["pages"]
    elif "urls" in data:  # legacy tokens minted before per-page metadata
        entries = [{"url": found, "label": ""} for found in data["urls"]]
    else:
        raise ValueError("Page selection expired; load the link again")
    if not indices or len(indices) > MAX_PAGES or len(set(indices)) != len(indices):
        raise ValueError("Select unique page images")
    if any(not isinstance(i, int) or i < 0 or i >= len(entries) for i in indices):
        raise ValueError("Invalid page selection")
    return [dict(entries[i]) for i in indices]


def _original_extension(data: bytes, url: str, pil_format: str | None) -> str:
    """Best-effort original extension so archival copies keep their type."""
    fmt = (pil_format or "").upper()
    if fmt in ("JPEG", "JPG"):
        return ".jpg"
    if fmt in ("PNG", "WEBP", "GIF"):
        return "." + fmt.lower()
    low = url.split("?")[0].lower()
    for ext in (".jpg", ".jpeg", ".png", ".webp", ".gif"):
        if low.endswith(ext):
            return ".jpg" if ext == ".jpeg" else ext
    # Magic-byte fallback when URL and PIL disagree.
    if data[:3] == b"\xff\xd8\xff":
        return ".jpg"
    if data[:8] == b"\x89PNG\r\n\x1a\n":
        return ".png"
    if data[:4] == b"RIFF" and data[8:12] == b"WEBP":
        return ".webp"
    if data[:6] in (b"GIF87a", b"GIF89a"):
        return ".gif"
    return ".jpg"


def normalize_entry(entry):
    """Accept both legacy plain-URL strings and per-page metadata dicts."""
    if isinstance(entry, dict):
        return entry
    return {"url": entry}


def xor_decrypt(data, key_hex):
    """Reverse MangaPlus's per-image XOR obfuscation (hex key from the API)."""
    key = bytes.fromhex(key_hex)  # raises ValueError on malformed keys
    if not key:
        return data
    return bytes(byte ^ key[index % len(key)] for index, byte in enumerate(data))


def run_import_pages(ctx):
    from .page_sources import append_pages
    total = 0
    deadline = time.monotonic() + 600
    entries = [normalize_entry(item) for item in ctx.job.params["urls"]]
    with tempfile.TemporaryDirectory() as stage:
        files = []
        originals = []
        for index, entry in enumerate(entries):
            ctx.progress(index / len(entries) * .9, f"Downloading page {index + 1}/{len(entries)}")
            if time.monotonic() > deadline:
                raise ValueError("Chapter import timed out")
            data, _, _ = fetch_public(entry["url"], MAX_IMAGE, headers=entry.get("headers"))
            if entry.get("xor"):
                data = xor_decrypt(data, entry["xor"])
            total += len(data)
            if total > MAX_TOTAL:
                raise ValueError("Chapter exceeds 500 MB")
            with warnings.catch_warnings():
                warnings.simplefilter("error", Image.DecompressionBombWarning)
                with Image.open(BytesIO(data)) as image:
                    if image.format not in ("JPEG", "PNG", "WEBP", "GIF") or image.width * image.height > 40_000_000:
                        raise ValueError("Unsupported or oversized page image")
                    pil_format = image.format
                    image.load()
                    image = ImageOps.exif_transpose(image).convert("RGB")
                    image.thumbnail((4000, 16000), Image.Resampling.LANCZOS)
                    path = Path(stage) / f"{index}.jpg"
                    image.save(path, quality=95)
                    files.append(path)
            # Keep the exact source bytes alongside the standardized JPG so
            # the project preserves original quality for download/export.
            ext = _original_extension(data, entry["url"], pil_format)
            opath = Path(stage) / f"{index}_original{ext}"
            opath.write_bytes(data)
            originals.append(opath)
        ctx.check_cancelled()
        pages = append_pages(ctx.job.project, files, originals)
    return {"imported": pages}
