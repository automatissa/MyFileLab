# mfl-core

The Rust core of MyFileLab: PDF, image and Office-metadata tools in one small
binary (`mfl`). This is step 2 of the plan in [ROADMAP.md](../../ROADMAP.md).

The Python app already uses it for **PDF merge, split and delete** when the
binary is present (`features/rust_core.py`). If the binary is missing, crashes,
or meets a file it can't read yet, the app falls back to the Python code, so
users never get a worse result. Set `MFL_DISABLE_RUST=1` to force Python.

## Build

```bash
cd rust/mfl-core
cargo build --release        # -> target/release/mfl (mfl.exe on Windows)
cargo test
```

Requires Rust 1.89 or newer. `pyinstaller MyFileLab.spec` bundles the binary
automatically when it has been built.

## Commands

Every command prints one JSON object: `{"ok": true, ...}` or
`{"ok": false, "error": "message"}` (exit code 1).

```bash
mfl pdf info file.pdf
mfl pdf merge -o out.pdf a.pdf b.pdf --pages="1-3" --pages=""   # one --pages per file, or none
mfl pdf split file.pdf -d out_folder                  # one file per page
mfl pdf split file.pdf -d out_folder --ranges="1-3, 5"
mfl pdf delete file.pdf --pages="2, 4-6" -o out.pdf
mfl pdf meta get file.pdf
mfl pdf meta set file.pdf --set title=Hello --set author=     # empty value = remove
mfl image convert a.png b.webp -d out_folder --format jpeg --quality 90
mfl image enhance photo.jpg -o out.jpg --brightness 1.2 --contrast 1.1 --sharpness 1.5 --color 1.0
mfl office get report.docx
mfl office set report.docx --set title=Report --set company=ACME
```

## Speed vs the current Python code

Same jobs and same code paths as the app (pypdf, Pillow), median of 3 runs on a 2-core cloud VM:

| Job | Python | Rust | Faster |
|---|---|---|---|
| Merge 5 PDFs (2,000 pages) | 0.39 s | 0.04 s | ~10x |
| Split a 400-page PDF into pages | 0.29 s | 0.05 s | ~5.6x |
| Delete 1,401 of 2,000 pages | 0.21 s | 0.02 s | ~9x |
| Enhance a 12 MP photo | 1.36 s | 0.75 s | ~1.8x |
| Convert 20 photos PNG → JPEG | 1.63 s | 1.35 s | ~1.2x |

Image jobs use every CPU core, so they should gain more on a typical 4–8 core PC.
The binary is about 9 MB.

## Correctness

`tests/crosscheck.py` runs the binary against the Python app and two independent
PDF readers (PyMuPDF, pypdf strict mode): page text, page size, rotation and
images must match page by page, on generated files and real-world PDFs.
Enhance output is pixel-identical to Pillow's `ImageEnhance`.

```bash
python rust/mfl-core/tests/crosscheck.py   # after cargo build --release
```

## Known limits (why the Python fallback stays)

- **Encrypted PDFs written by MuPDF-based tools** keep the encryption
  dictionary inline; lopdf 0.48 can't read that layout. The core reports
  `UNSUPPORTED_ENCRYPTION` and the app uses Python. PDFs encrypted the usual way
  (by Acrobat, pypdf...) work, including owner-password-only files.
- **Merge drops bookmarks** of the merged files (the Python version does too).
- **WebP output is lossless**: the pure-Rust encoder has no quality setting.
- Not ported yet: compress, PDF → Word/Excel, Markdown → PDF, the downloader.
  See the roadmap for what stays in Python and why.
