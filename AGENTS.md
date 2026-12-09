# AGENTS.md

This file provides guidance to AI coding agents when working with code in this repository.

## Commands

```bash
# Dev
python -m venv .venv && .venv\Scripts\activate   # Windows
pip install -r requirements.txt
python main.py

# Build (single-file exe)
pyinstaller MyFileLab.spec
```

Tests use `pytest`. Run with `python -m pytest tests -v` (on headless Linux set `QT_QPA_PLATFORM=offscreen`). CI runs them on every push (`.github/workflows/tests.yml`) and release builds depend on them. No linter is configured. Planned work and the Rust assessment are in `ROADMAP.md`.

Shared helpers to reuse: `open_pdf_reader` (handles owner-password PDFs, clear error for locked ones), `unique_path`, `same_file` in `features/utils.py`. `run_with_dialog` returns True on success and accepts a callable for a success message computed after the work.

## Architecture

**Feature plugin pattern** — `main.py` holds `_FEATURE_SPECS` and `_LEGAL_SPECS` lists. Each entry is `(module_path, class_name, nav_name)`, loaded lazily via `importlib.import_module`. Adding a feature means creating `features/your_feature.py`, subclassing `BaseFeature`, setting `NAV_NAME`, and appending to `_FEATURE_SPECS`. Features beyond the first are deferred with `QTimer.singleShot` so the window paints before heavy imports run.

**Sidebar** — functional `FEATURES` appear first, then a thin separator line (`QFrame.HLine`), then `LEGAL_FEATURES` (License, Terms). Legal nav buttons use `#LegalNav` style (smaller, muted) and are distinct from functional ones.

**`BaseFeature`** (`features/base_feature.py`) is the root every feature inherits from. Key methods to reuse:
- `run_with_dialog(fn, success_msg)` — runs `fn` in a `QThread`, shows the spinner dialog, then a success/error `QMessageBox`. Use this for every blocking operation.
- `primary_button(label, on_click)` — standard cyan action button.
- File/folder dialog helpers: `open_file_dialog`, `open_files_dialog`, `folder_dialog`, `save_dialog`.
- `wrap_with_back_button(widget, back_label, accent, on_back)` — wraps a widget with a "← Back" header bar. Used by `PdfToolsFeature` and `ImageToolsFeature` for their sub-panel navigation.

**`AppCard`** — pass `on_click=None` to render it as a "Coming Soon" greyed-out card with no hover behaviour.

**Two PDF libraries coexist intentionally:**
- `pypdf` — merge, split, delete pages (pure Python, page-level manipulation)
- `PyMuPDF` (`fitz`) — compress, render, and the Markdown→PDF `fitz.Story` pipeline

**Asset resolution** — `_resource(relative)` in `main.py` resolves paths correctly in both dev and PyInstaller frozen builds via `sys._MEIPASS`. Use this for any bundled file (icons, binaries). Bundled data files must be listed in `MyFileLab.spec` under `datas` to be included in the exe.

**Media downloader workers** — two-phase: `_VideoFetchWorker` calls yt-dlp with `skip_download=True` to enumerate quality options, then `_VideoDownloadWorker` does the actual download. FFmpeg is sourced from `imageio_ffmpeg.get_ffmpeg_exe()` — no system FFmpeg required.

**Metadata Editor** (`features/metadata_feature.py`) — single-table layout with 4 columns per row:
- Checkbox | Field Name | Current Value (read-only) | Edit Value (editable input)
- Only checked fields are written on Apply; unchecked fields are left untouched.
- Formats: PDF (pypdf read/write), OOXML (docx/xlsx/pptx via `lxml` + zipfile), Images (Pillow EXIF read-only)
- PDF writing preserves all unmodified metadata keys by reading originals first, then merging.
- OOXML writing is surgical: opens the ZIP, only modifies targeted elements in `docProps/core.xml`/`docProps/app.xml`, leaves everything else intact.
- `_FIELD_DEFS` defines the display order; `_CORE_MAP_DICT`/`_APP_MAP_DICT`/`_PDF_KEY_MAP` map field keys to format-specific paths.
- `_EditRow` is a custom `QFrame` widget with all 4 columns: checkbox toggles edit input between editable (cyan border) and disabled (grey).
- Image metadata writing is not yet implemented; the Apply button shows "coming soon" for image files.

**Shared utilities** (`features/utils.py`):
- `parse_page_range` — parses comma-separated page specs (`1-3, 5, 7-9`) into 0-based index lists
- `parse_page_range_groups` — same but returns separate groups for split feature
- `safe_filename` — sanitizes a string for use as a filename

**Legal viewer** (`features/legal_feature.py`) — renders LICENSE and TERMS_OF_USE.md as styled HTML in a `QLabel` via Python-Markdown, wrapped in a `QScrollArea`. `QLabel` is purely static (no navigation engine) — `linkActivated` handles external URLs and cross-tab navigation. A `_LegalViewerBase` class handles the shared logic; `LicenseFeature` and `TermsOfUseFeature` are thin subclasses. Both files must be listed in `MyFileLab.spec` under `datas` for exe bundling.
