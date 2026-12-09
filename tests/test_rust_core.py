"""Tests for the Rust bridge (features/rust_core.py) and the PDF tools using it.

Tests that need the `mfl` binary are skipped when it hasn't been built
(cd rust/mfl-core && cargo build --release).
"""

import os
import sys

import pytest

os.environ.setdefault("QT_QPA_PLATFORM", "offscreen")
sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))

import pymupdf

from features import rust_core

needs_rust = pytest.mark.skipif(not rust_core.available(), reason="mfl binary not built")


def _pdf(path, n=4, **save_kw):
    doc = pymupdf.open()
    for i in range(n):
        doc.new_page().insert_text((50, 50), f"page {i + 1}")
    doc.save(str(path), **save_kw)
    doc.close()
    return str(path)


def _texts(path):
    with pymupdf.open(path) as d:
        return [p.get_text().strip() for p in d]


@pytest.fixture(scope="module")
def qapp():
    from PySide6.QtWidgets import QApplication
    return QApplication.instance() or QApplication([])


@pytest.fixture
def ui(monkeypatch, qapp):
    """Auto-answer dialogs; collect message boxes."""
    from PySide6.QtWidgets import QMessageBox
    from features import base_feature
    msgs = []
    for kind in ("information", "warning", "critical"):
        monkeypatch.setattr(QMessageBox, kind,
                            staticmethod(lambda p, t, m, *a, k=kind: msgs.append((k, m))))
    answers = {}

    def answer(**kw):
        for name, value in kw.items():
            answers[name] = value
            monkeypatch.setattr(base_feature.BaseFeature, name, lambda self, *a, _v=value: _v)
    return answer, msgs


def test_missing_binary_means_python(monkeypatch):
    monkeypatch.setenv("MFL_DISABLE_RUST", "1")
    assert not rust_core.available()
    assert rust_core.run_or_fallback(["pdf", "info", "x"], lambda: "python") == "python"


@needs_rust
def test_run_returns_json(tmp_path):
    src = _pdf(tmp_path / "a.pdf", 3)
    assert rust_core.run("pdf", "info", src)["pages"] == 3


@needs_rust
def test_normal_errors_are_shown_not_hidden(tmp_path):
    src = _pdf(tmp_path / "a.pdf", 3)
    with pytest.raises(ValueError, match="not a valid page"):
        rust_core.run("pdf", "delete", src, "--pages=x", "-o", str(tmp_path / "o.pdf"))


@needs_rust
def test_unsupported_encryption_falls_back(tmp_path):
    # MuPDF writes the /Encrypt dictionary inline, which lopdf can't read yet.
    src = _pdf(tmp_path / "enc.pdf", 3, encryption=pymupdf.PDF_ENCRYPT_AES_256,
               owner_pw="o", user_pw="")
    with pytest.raises(rust_core.RustUnavailable):
        rust_core.run("pdf", "info", src)
    assert rust_core.run_or_fallback(["pdf", "info", src], lambda: "python") == "python"


@needs_rust
def test_merge_panel_uses_rust(tmp_path, ui, monkeypatch):
    from features import pdf_tools_feature as pt
    answer, msgs = ui
    a, b = _pdf(tmp_path / "a.pdf", 3), _pdf(tmp_path / "b.pdf", 2)
    calls = []
    real_run = rust_core.run
    monkeypatch.setattr(rust_core, "run", lambda *a, **k: calls.append(a) or real_run(*a, **k))
    panel = pt._MergePanel()
    panel._drop_zone.add_file(a)
    panel._drop_zone.add_file(b)
    panel._drop_zone._rows[0]._pages.setText("2-3")
    out = str(tmp_path / "m.pdf")
    answer(save_dialog=out)
    panel._merge()
    assert msgs == [("information", "Merge completed successfully!")]
    assert calls and calls[0][1] == "merge"
    assert _texts(out) == ["page 2", "page 3", "page 1", "page 2"]


@needs_rust
def test_merge_with_inline_encrypted_file_falls_back_to_python(tmp_path, ui):
    from features import pdf_tools_feature as pt
    answer, msgs = ui
    a = _pdf(tmp_path / "a.pdf", 2)
    enc = _pdf(tmp_path / "enc.pdf", 2, encryption=pymupdf.PDF_ENCRYPT_AES_256,
               owner_pw="o", user_pw="")
    panel = pt._MergePanel()
    panel._drop_zone.add_file(a)
    panel._drop_zone.add_file(enc)
    out = str(tmp_path / "m.pdf")
    answer(save_dialog=out)
    panel._merge()
    assert msgs == [("information", "Merge completed successfully!")]
    assert _texts(out) == ["page 1", "page 2", "page 1", "page 2"]


@needs_rust
def test_split_and_delete_panels(tmp_path, ui):
    from features import pdf_tools_feature as pt
    answer, msgs = ui
    src = _pdf(tmp_path / "doc.pdf", 5)
    sp = pt._SplitPanel()
    answer(open_file_dialog=src, folder_dialog=str(tmp_path))
    sp._browse()
    sp._mode_combo.setCurrentIndex(1)
    sp._range_input.setText("1-2, 5")
    sp._split()
    assert _texts(tmp_path / "doc_p1-2.pdf") == ["page 1", "page 2"]
    assert _texts(tmp_path / "doc_p5.pdf") == ["page 5"]

    dp = pt._DeletePanel()
    dp._file_input.setText(src)
    dp._pages_input.setText("2-4")
    out = str(tmp_path / "del.pdf")
    answer(save_dialog=out)
    dp._delete()
    assert _texts(out) == ["page 1", "page 5"]
    assert all(kind == "information" for kind, _ in msgs), msgs


@needs_rust
def test_merge_error_message_reaches_user(tmp_path, ui):
    from features import pdf_tools_feature as pt
    answer, msgs = ui
    locked = _pdf(tmp_path / "locked.pdf", 1)
    import pypdf
    w = pypdf.PdfWriter(clone_from=locked)
    w.encrypt(user_password="u", owner_password="o", algorithm="AES-256")
    w.write(locked)
    panel = pt._MergePanel()
    panel._drop_zone.add_file(_pdf(tmp_path / "a.pdf", 1))
    panel._drop_zone.add_file(locked)
    answer(save_dialog=str(tmp_path / "m.pdf"))
    panel._merge()
    assert msgs and msgs[0][0] == "critical" and "password-protected" in msgs[0][1]
    assert not os.path.exists(tmp_path / "m.pdf")
