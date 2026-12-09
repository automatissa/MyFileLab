# MyFileLab Roadmap

Last updated: December 2026

This file has two parts: what to build next, and whether MyFileLab should be rewritten in Rust.

---

## 1. Should MyFileLab be rewritten in Rust?

**Short answer: not as one big rewrite. Do it step by step, and only where it pays off.**

### Where the time actually goes today

| Task | What does the heavy work | Written in |
|---|---|---|
| Compress PDF, Markdown → PDF, Images → PDF | MuPDF (via PyMuPDF) | C |
| Merge / split / delete pages | pypdf | Python |
| Image enhance / export | Pillow | C |
| Video / audio download | network + FFmpeg | C |
| PDF → Word / Excel | pdf2docx, pdfplumber | Python |

Most heavy lifting already happens in C libraries. Rewriting the Python glue in Rust would not make
those parts noticeably faster. The places where Rust **would** help users:

- **Startup time and download size.** The PyInstaller one-file exe unpacks Python, Qt and every
  library to a temp folder on each launch. A Rust app is usually a much smaller binary that opens
  instantly. This is the biggest visible win.
- **pypdf on very large PDFs.** Merge/split of thousands of pages is pure Python. Rust crates such as
  [lopdf](https://docs.rs/lopdf) handle this well.
- **Memory safety in our own parsing code** (metadata, ZIP/XML for Office files).

### What Rust cannot replace

- **yt-dlp** has no Rust equivalent. It must stay, shipped as a separate helper program ("sidecar").
- **PDF → Word** (pdf2docx) and **table extraction** (pdfplumber) have no mature Rust equivalent.
- **FFmpeg, PDFium/MuPDF** stay C libraries whatever language calls them. So the security gain is
  smaller than it sounds: untrusted files are still parsed by C code.

### About security

The real security problems found in this review were logic issues, not memory bugs (see
"Done in this release" below). Rust would not have prevented them. The highest-value security work is:
keep dependencies pinned and updated, sign the release builds, and keep tests in CI.

### Recommended path

1. **Measure first.** Add a small benchmark script (startup time, merge of a 1,000-page PDF,
   compress of a 100 MB PDF) so every change is judged on numbers.
2. **Rust core as a command-line tool** (`mfl-core`): PDF merge/split/delete/metadata with lopdf,
   rendering with [pdfium-render](https://docs.rs/pdfium-render), images with the `image` crate,
   Office metadata with `zip` + `quick-xml`. The current Python app calls it. Each feature can be
   switched over one at a time and checked against the existing tests.
3. **New UI with [Tauri 2](https://v2.tauri.app/blog/tauri-20/)** once the core covers the PDF and
   image tools. yt-dlp, FFmpeg and (if kept) a small Python helper for PDF → Word/Excel ship as
   sidecar binaries.
4. Keep the Python version alive until the Rust version matches every feature.

Rough effort: steps 1 and 2 are weeks, step 3 is months for one developer.

### Progress (branch `rust-core`)

- [x] Benchmark script (step 1): Rust is ~10x faster on PDF merge/delete, ~5.6x on split,
      ~1.8x on enhance, ~1.2x on batch convert (2-core VM). Details in
      [rust/mfl-core/README.md](rust/mfl-core/README.md).
- [x] `mfl` binary (step 2): PDF info/merge/split/delete/metadata, image convert/enhance,
      Office metadata. Enhance output is pixel-identical to Pillow.
- [x] The app uses it for PDF merge/split/delete, with automatic fallback to Python.
- [x] CI: fmt, clippy, unit tests and a cross-check against the Python app on Linux, Windows, macOS.
- [ ] Use it for metadata and image tools in the app.
- [ ] Encrypted PDFs written by MuPDF-based tools (inline encryption dictionary): fix upstream in lopdf.
- [ ] Keep bookmarks when merging.
- [ ] Compress PDF (needs PDFium or MuPDF bindings).

---

## 2. Feature roadmap

### v1.1: stability and polish (next)

- [ ] **Cancel button** for long jobs (compress, convert, downloads).
- [ ] **Remember last folder** and a default output folder in a small Settings page.
- [ ] **Drag and drop** on every tool, not only Merge.
- [ ] **Password-protected PDFs:** ask for the password instead of refusing.
- [ ] **Error log file** (`%APPDATA%/MyFileLab/log.txt` or equivalent) to make bug reports easier.
- [ ] **Update check** on launch (GitHub Releases), off by default, opt-in.
- [ ] **yt-dlp self-update** button, since sites break often and the bundled copy ages.

### v1.2: privacy tools

- [ ] **Image metadata writing** (currently read-only).
- [ ] **"Remove all metadata" in one click** for PDF, Office and images (GPS, author, camera...).
- [ ] **Show GPS location** found in photos as a warning before sharing.
- [ ] **Add / remove PDF password**, set permissions (print, copy).

### v1.3: more PDF tools

- [ ] Rotate pages, reorder pages with **thumbnails**.
- [ ] PDF → images (PNG/JPEG per page).
- [ ] Add page numbers, watermark text/image.
- [ ] **OCR** for scanned PDFs (Tesseract, fully offline), makes them searchable.
- [ ] Fill and flatten PDF forms.
- [ ] Compare two PDFs (text diff).

### v1.4: media and images

- [ ] **Local video tools** with the bundled FFmpeg: trim, convert, extract audio, compress.
- [ ] Downloader: **playlists**, subtitles, thumbnail, choose audio format (MP3/M4A/OPUS).
- [ ] Images: resize, crop, rotate, HEIC/AVIF input, batch rename.
- [ ] Background removal with a local model (no cloud).

### v2.0: platform

- [ ] **Rust core + Tauri UI** (see part 1).
- [ ] **French and English interface** (i18n), more languages later.
- [ ] Command-line mode for automation: `myfilelab merge a.pdf b.pdf -o out.pdf`.
- [ ] Batch "recipes": chain steps (e.g. images → PDF → compress → strip metadata).

### Engineering (ongoing)

- [ ] **Code signing:** Windows Authenticode, macOS notarization (removes the "unidentified developer" warning).
- [ ] Pin GitHub Actions to commit SHAs and enable Dependabot for pip and Actions.
- [ ] Add `ruff` (lint/format) and run it in CI.
- [ ] Smaller builds: exclude unused Qt modules (WebEngine, PDF) in `MyFileLab.spec`.
- [ ] Move the theme colors (repeated in every feature file) to one shared `theme.py`.

---

## Done in this release (Dec 2026 review)

Bugs:
- **Metadata Editor could not save PDFs at all** with current pypdf (crash in `clone_reader_document_root`). Fixed with `PdfWriter(clone_from=...)`.
- PDF → Excel crashed on PDFs whose text has control characters.
- Media Downloader: single-stream videos (e.g. WebM) were saved with a `.mp4` name but WebM
  content. They are now converted to a real MP4 (fast copy when possible, re-encode otherwise).
- Media Downloader: a failed audio/video job re-enabled "Download" while the other job was still
  running; clicking it again could crash the app. Also used the old link if the URL was edited after Fetch.
- Images: transparent PNGs got a black background; phone photos lost their rotation; Batch Export
  could overwrite files with the same name (including the source file).
- Split PDF and Delete Pages failed silently or showed raw errors on damaged/password-protected PDFs.
  PDFs with only an "owner" password (can open, can't edit) now work in Merge/Split/Delete.
- Compress PDF failed when saving over the original file.
- Typing letters in a page range showed a cryptic Python error.
- Pressing Esc closed the "Processing" dialog while work was still running.
- One tool failing to load no longer crashes the whole app.
- Image EXIF: Windows title/author tags and "Date Taken" were not read correctly.
- Metadata Editor: you can now clear a field (check it, empty the box, Apply).

Security:
- Metadata values read from a file were shown as HTML (a crafted file could inject markup into the UI). Now escaped.
- Office XML parsed with entity resolution, DTD loading and network access all disabled.
- Encrypted PDFs are no longer silently re-saved without their encryption by the Metadata Editor.
- Downloader only accepts `http(s)://` links; Vimeo detection checks the real host name.
- Metadata saves are atomic (temp file next to the original, then swapped in).
- Dependencies now have version ranges; Pillow ≥ 10.3 for CVE-2024-28219.
- Tests run in CI on every push and pull request; release builds only run if tests pass.
