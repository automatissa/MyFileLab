"""Bridge to the Rust core (`mfl` binary from rust/mfl-core).

The app uses the Rust core when the binary is available and falls back to the
Python implementation when it isn't, when it crashes, or when it reports a file
it can't handle yet (UNSUPPORTED_ENCRYPTION). Users never get a worse result.

Set MFL_DISABLE_RUST=1 to force the Python code paths, or MFL_BIN to point at
a specific binary.
"""

import json
import os
import subprocess
import sys

_EXE = "mfl.exe" if os.name == "nt" else "mfl"
_REPO = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))


class RustUnavailable(Exception):
    """The Rust core can't do this job; use the Python code instead."""


def find_binary():
    if os.environ.get("MFL_DISABLE_RUST"):
        return None
    candidates = [os.environ.get("MFL_BIN")]
    if getattr(sys, "frozen", False):
        candidates.append(os.path.join(sys._MEIPASS, _EXE))
    candidates.append(os.path.join(_REPO, "rust", "mfl-core", "target", "release", _EXE))
    for path in candidates:
        if path and os.path.isfile(path) and os.access(path, os.X_OK):
            return path
    return None


def available() -> bool:
    return find_binary() is not None


def run(*args, timeout: int = 3600) -> dict:
    """Run `mfl` and return its JSON result.

    Raises ValueError with a user-facing message when the job fails for a
    normal reason (bad range, locked PDF...), and RustUnavailable when the
    Python code should take over.
    """
    exe = find_binary()
    if not exe:
        raise RustUnavailable("Rust core not found")
    try:
        proc = subprocess.run(
            [exe, *map(str, args)],
            capture_output=True, text=True, encoding="utf-8", timeout=timeout,
            creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0),
        )
        result = json.loads(proc.stdout)
    except (OSError, ValueError, subprocess.TimeoutExpired) as e:
        raise RustUnavailable(f"Rust core failed: {e}") from e
    if not isinstance(result, dict):
        raise RustUnavailable("Rust core returned unexpected output")
    if result.get("ok"):
        return result
    error = str(result.get("error") or "Unknown error")
    if error.startswith("UNSUPPORTED_ENCRYPTION"):
        raise RustUnavailable(error)
    raise ValueError(error)


def run_or_fallback(args, fallback):
    """Run `mfl args`; if the Rust core can't do it, call `fallback()` instead."""
    try:
        return run(*args)
    except RustUnavailable:
        return fallback()
