"""Regression tests for bugs fixed in the Dec 2026 review.

Run with: python -m pytest tests -v
GUI pieces run with QT_QPA_PLATFORM=offscreen (set below).
"""

import os
import sys
import zipfile

import pytest

os.environ.setdefault("QT_QPA_PLATFORM", "offscreen")
sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))

import pymupdf
from PIL import Image

from features.utils import (
    open_pdf_reader, parse_page_range, parse_page_range_groups,
    safe_filename, same_file, unique_path,
)


# ── helpers ────────────────────────────────────────────────────────────────────

def _make_pdf(path, pages=3, title="orig", toc=True, **save_kw):
    doc = pymupdf.open()
    for i in range(pages):
        doc.new_page().insert_text((50, 50), f"page {i + 1}")
    if toc and pages >= 2:
        doc.set_toc([[1, "Start", 1], [1, "End", pages]])
    doc.set_metadata({"title": title, "author": "Bob"})
    doc.save(str(path), **save_kw)
    doc.close()
    return str(path)


@pytest.fixture(scope="module")
def qapp():
    from PySide6.QtWidgets import QApplication
    return QApplication.instance() or QApplication([])


# ── utils ──────────────────────────────────────────────────────────────────────

class TestUtils:
    @pytest.mark.parametrize("raw", ["abc", "1-x", "1, two", "-3"])
    def test_bad_page_input_gives_friendly_error(self, raw):
        with pytest.raises(ValueError, match="not a valid page"):
            parse_page_range(raw, 10)

    def test_groups_bad_input(self):
        with pytest.raises(ValueError, match="not a valid page"):
            parse_page_range_groups("1-3, x", 10)

    def test_groups_spaces_inside_range(self):
        assert parse_page_range_groups("1 - 3", 10) == [[0, 1, 2]]

    def test_safe_filename_windows_reserved_and_trailing_dot(self):
        assert safe_filename("CON") == "_CON"
        assert safe_filename("name. ") == "name"
        assert len(safe_filename("a" * 500)) == 200

    def test_unique_path(self, tmp_path):
        p = tmp_path / "a.jpg"
        assert unique_path(str(p)) == str(p)
        p.write_bytes(b"x")
        assert unique_path(str(p)) == str(tmp_path / "a (2).jpg")

    def test_same_file(self, tmp_path):
        p = tmp_path / "a.pdf"
        p.write_bytes(b"x")
        assert same_file(str(p), str(tmp_path / "." / "a.pdf"))
        assert not same_file(str(p), str(tmp_path / "b.pdf"))

    def test_open_pdf_reader_owner_password_only(self, tmp_path):
        src = _make_pdf(tmp_path / "owner.pdf", encryption=pymupdf.PDF_ENCRYPT_AES_256,
                        owner_pw="owner", user_pw="")
        assert len(open_pdf_reader(src).pages) == 3

    def test_open_pdf_reader_user_password(self, tmp_path):
        src = _make_pdf(tmp_path / "locked.pdf", encryption=pymupdf.PDF_ENCRYPT_AES_256,
                        owner_pw="owner", user_pw="secret")
        with pytest.raises(ValueError, match="password-protected"):
            open_pdf_reader(src)


# ── metadata ───────────────────────────────────────────────────────────────────

class TestMetadata:
    def test_pdf_write_keeps_pages_and_bookmarks(self, tmp_path):
        from features.metadata_feature import _write_pdf_metadata, _read_pdf_metadata
        src = _make_pdf(tmp_path / "a.pdf", pages=5)
        _write_pdf_metadata(src, {"title": "New"})
        doc = pymupdf.open(src)
        assert doc.page_count == 5
        assert len(doc.get_toc()) == 2
        doc.close()
        meta = _read_pdf_metadata(src)
        assert meta["title"] == "New"
        assert meta["author"] == "Bob"          # untouched key preserved

    def test_pdf_empty_value_removes_field(self, tmp_path):
        from features.metadata_feature import _write_pdf_metadata, _read_pdf_metadata
        src = _make_pdf(tmp_path / "a.pdf")
        _write_pdf_metadata(src, {"author": ""})
        assert _read_pdf_metadata(src)["author"] is None

    def test_pdf_repeated_writes_do_not_grow(self, tmp_path):
        from features.metadata_feature import _write_pdf_metadata
        src = _make_pdf(tmp_path / "a.pdf")
        _write_pdf_metadata(src, {"title": "x"})
        size = os.path.getsize(src)
        for _ in range(3):
            _write_pdf_metadata(src, {"title": "x"})
        assert os.path.getsize(src) <= size * 1.05

    def test_pdf_encrypted_refused_not_silently_decrypted(self, tmp_path):
        from features.metadata_feature import _write_pdf_metadata
        src = _make_pdf(tmp_path / "e.pdf", encryption=pymupdf.PDF_ENCRYPT_AES_256,
                        owner_pw="o", user_pw="")
        before = open(src, "rb").read()
        with pytest.raises(ValueError, match="Encrypted"):
            _write_pdf_metadata(src, {"title": "x"})
        assert open(src, "rb").read() == before

    def test_no_temp_files_left(self, tmp_path):
        from features.metadata_feature import _write_pdf_metadata
        src = _make_pdf(tmp_path / "a.pdf")
        _write_pdf_metadata(src, {"title": "x"})
        assert sorted(os.listdir(tmp_path)) == ["a.pdf"]

    def test_ooxml_write_and_remove(self, tmp_path):
        from openpyxl import Workbook, load_workbook
        from features.metadata_feature import _write_ooxml_metadata, _read_ooxml_metadata
        path = str(tmp_path / "b.xlsx")
        wb = Workbook()
        wb.properties.title = "T"
        wb.properties.creator = "Me"
        wb.save(path)
        _write_ooxml_metadata(path, {"title": "New T", "author": ""})
        meta = _read_ooxml_metadata(path)
        assert meta["title"] == "New T"
        assert meta["author"] is None
        load_workbook(path)  # file is still valid

    def test_ooxml_external_entity_not_resolved(self, tmp_path):
        from features.metadata_feature import _read_ooxml_metadata
        secret = tmp_path / "secret.txt"
        secret.write_text("TOP-SECRET")
        core = (
            f'<?xml version="1.0"?><!DOCTYPE x [<!ENTITY s SYSTEM "{secret.as_uri()}">]>'
            '<cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/'
            'metadata/core-properties" xmlns:dc="http://purl.org/dc/elements/1.1/">'
            '<dc:title>&s;</dc:title></cp:coreProperties>'
        )
        path = tmp_path / "x.docx"
        with zipfile.ZipFile(path, "w") as z:
            z.writestr("docProps/core.xml", core)
        try:
            title = _read_ooxml_metadata(str(path)).get("title")
        except Exception:
            title = None
        assert "TOP-SECRET" not in (title or "")

    def test_image_exif_xp_and_date_taken(self, tmp_path):
        from features.metadata_feature import _read_image_metadata
        img = Image.new("RGB", (8, 8))
        exif = img.getexif()
        exif[0x010F] = "Canon"
        exif[0x9C9B] = "Hello".encode("utf-16-le")
        exif.get_ifd(0x8769)[0x9003] = "2024:01:01 10:00:00"
        path = str(tmp_path / "c.jpg")
        img.save(path, exif=exif)
        meta = _read_image_metadata(path)
        assert meta["image_make"] == "Canon"
        assert meta["title"] == "Hello"
        assert meta["image_dt"] == "2024:01:01 10:00:00"

    def test_metadata_values_shown_as_text_not_html(self, qapp):
        from PySide6.QtWidgets import QLabel
        from features.metadata_feature import _EditRow
        row = _EditRow("title", "Title", "<b>bold</b><img src='x'>")
        texts = [lbl.text() for lbl in row.findChildren(QLabel)]
        assert any("&lt;b&gt;" in t for t in texts)
        assert not any("<img" in t for t in texts)

    def test_checked_empty_field_means_remove(self, qapp):
        from features.metadata_feature import _EditRow
        row = _EditRow("title", "Title", "Old")
        row._input.setText("")
        assert row.value() == ""
        row._chk.setChecked(False)
        assert row.value() is None


# ── converter ──────────────────────────────────────────────────────────────────

class TestConverter:
    def test_excel_strips_control_characters(self, tmp_path):
        from features.pdf_export_feature import _do_excel
        src = str(tmp_path / "ctrl.pdf")
        doc = pymupdf.open()
        doc.new_page().insert_text((50, 50), "abc\x02def")
        doc.save(src)
        doc.close()
        dest = str(tmp_path / "out.xlsx")
        _do_excel(src, dest)          # used to raise IllegalCharacterError
        assert os.path.exists(dest)

    def test_images_to_pdf_bad_file_names_the_file(self, tmp_path):
        from features.pdf_export_feature import _do_images_to_pdf
        bad = tmp_path / "broken.png"
        bad.write_bytes(b"not an image")
        with pytest.raises(ValueError, match="broken.png"):
            _do_images_to_pdf([str(bad)], str(tmp_path / "o.pdf"))


# ── images ─────────────────────────────────────────────────────────────────────

class TestImages:
    def test_enhance_keeps_transparency(self, tmp_path):
        from features.image_tools_feature import _enhance, _load_image
        path = str(tmp_path / "t.png")
        Image.new("RGBA", (4, 4), (255, 0, 0, 0)).save(path)
        out = _enhance(_load_image(path), 1.5, 1.2, 1.0, 1.0)
        assert out.mode == "RGBA"
        assert out.getpixel((0, 0))[3] == 0

    def test_flatten_uses_white_not_black(self):
        from features.image_tools_feature import _flatten
        img = Image.new("RGBA", (2, 2), (0, 0, 0, 0))
        assert _flatten(img).getpixel((0, 0)) == (255, 255, 255)

    def test_exif_rotation_applied(self, tmp_path):
        from features.image_tools_feature import _load_image
        img = Image.new("RGB", (40, 20))
        exif = img.getexif()
        exif[0x0112] = 6  # rotate 90°
        path = str(tmp_path / "r.jpg")
        img.save(path, exif=exif)
        assert _load_image(path).size == (20, 40)


# ── media downloader helpers ───────────────────────────────────────────────────

class TestDownloaderHelpers:
    def test_only_web_urls_accepted(self):
        from features.video_downloader_feature import _is_web_url
        assert _is_web_url("https://youtu.be/abc")
        for bad in ("file:///etc/passwd", "javascript:alert(1)", "http://", "C:\\x.mp4", ""):
            assert not _is_web_url(bad)

    def test_vimeo_host_check(self):
        from features.video_downloader_feature import _is_vimeo
        assert _is_vimeo("https://vimeo.com/1")
        assert _is_vimeo("https://player.vimeo.com/video/1")
        assert not _is_vimeo("https://example.com/?r=vimeo.com")

    def test_out_template_escapes_percent(self):
        from features.video_downloader_feature import _out_template
        assert _out_template("/x/100% fun.mp4") == "/x/100%% fun.%(ext)s"

    def test_ensure_mp4_converts_webm(self, tmp_path):
        import subprocess
        import imageio_ffmpeg
        from features.video_downloader_feature import _ensure_mp4
        ff = imageio_ffmpeg.get_ffmpeg_exe()
        src = str(tmp_path / "clip.webm")
        subprocess.run([ff, "-loglevel", "error", "-y", "-f", "lavfi", "-i",
                        "testsrc=size=64x64:rate=5", "-t", "1", "-c:v", "libvpx", src],
                       check=True)
        dest = str(tmp_path / "clip.mp4")
        _ensure_mp4(src, dest, ff)
        assert os.path.exists(dest) and not os.path.exists(src)
        with open(dest, "rb") as f:
            assert b"ftyp" in f.read(64)
