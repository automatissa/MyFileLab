import os
import re


def _to_int(text: str, token: str) -> int:
    try:
        return int(text)
    except ValueError:
        raise ValueError(f"'{token}' is not a valid page number or range.") from None


# ── Page range parser (shared across merge, split, delete) ─────────────────────

def parse_page_range(raw: str, total_pages: int, zero_based: bool = True) -> list:
    """Parse a comma-separated page spec like '1-3, 5, 7-9' into a list of page indices.

    Args:
        raw: The raw string input (e.g. '1-3, 5').
        total_pages: Total number of pages in the document.
        zero_based: If True, returned indices are 0-based (for PdfReader).
                    If False, pages are 1-based (for display).

    Returns:
        List of int indices sorted ascending with duplicates removed.
    """
    if not raw.strip():
        return list(range(total_pages))
    indices = []
    for part in raw.replace(" ", "").split(","):
        if not part:
            continue
        if "-" in part:
            a_str, b_str = part.split("-", 1)
            a, b = _to_int(a_str, part), _to_int(b_str, part)
            if a < 1 or b > total_pages or a > b:
                raise ValueError(f"Range '{part}' is out of bounds (1–{total_pages}).")
            if zero_based:
                indices.extend(range(a - 1, b))
            else:
                indices.extend(range(a, b + 1))
        else:
            val = _to_int(part, part)
            if val < 1 or val > total_pages:
                raise ValueError(f"Page {val} is out of bounds (1–{total_pages}).")
            if zero_based:
                indices.append(val - 1)
            else:
                indices.append(val)
    return sorted(set(indices))


def parse_page_range_groups(raw: str, total_pages: int) -> list:
    """Parse specs like '1-3, 5, 7-9' into separate groups: [[0,1,2], [4], [6,7,8]].

    Each comma-separated token becomes its own group (preserving its internal range
    as a contiguous list). This is used for the Split feature to create separate PDFs
    per token.
    """
    groups = []
    for token in raw.split(","):
        token = token.strip()
        if not token:
            continue
        if "-" in token:
            a_str, b_str = token.split("-", 1)
            start, end = _to_int(a_str.strip(), token), _to_int(b_str.strip(), token)
        else:
            start = end = _to_int(token, token)
        if start < 1 or end > total_pages or start > end:
            raise ValueError(f"Range '{token}' is out of bounds (1–{total_pages}).")
        groups.append(list(range(start - 1, end)))
    return groups


# ── Safe filename ──────────────────────────────────────────────────────────────

_WIN_RESERVED = {"CON", "PRN", "AUX", "NUL",
                 *(f"COM{i}" for i in range(1, 10)), *(f"LPT{i}" for i in range(1, 10))}


def safe_filename(title: str) -> str:
    name = re.sub(r'[<>:"/\\|?*\x00-\x1f]', "_", title).strip().rstrip(". ")
    if not name:
        return "video"
    if name.split(".")[0].upper() in _WIN_RESERVED:
        name = "_" + name
    return name[:200]


def unique_path(path: str) -> str:
    """Return `path`, or `name (2).ext`, `name (3).ext`... if it already exists."""
    if not os.path.exists(path):
        return path
    stem, ext = os.path.splitext(path)
    n = 2
    while os.path.exists(f"{stem} ({n}){ext}"):
        n += 1
    return f"{stem} ({n}){ext}"


def same_file(a: str, b: str) -> bool:
    """True if two paths point to the same file (case/symlink aware)."""
    try:
        return os.path.exists(a) and os.path.exists(b) and os.path.samefile(a, b)
    except OSError:
        return os.path.normcase(os.path.abspath(a)) == os.path.normcase(os.path.abspath(b))


def open_pdf_reader(path: str):
    """Open a PDF with pypdf. Unlocks PDFs that only have an owner password;
    raises a clear error for PDFs that need a password to open."""
    from pypdf import PdfReader
    reader = PdfReader(path)
    if reader.is_encrypted and not reader.decrypt(""):
        raise ValueError(
            f"'{os.path.basename(path)}' is password-protected. "
            "Remove the password first, then try again."
        )
    return reader

