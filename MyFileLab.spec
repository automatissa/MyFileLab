# -*- mode: python ; coding: utf-8 -*-
import os

# Bundle the Rust core if it has been built (cd rust/mfl-core && cargo build --release).
# Without it the app still works, using the Python code paths.
_mfl = os.path.join('rust', 'mfl-core', 'target', 'release', 'mfl.exe' if os.name == 'nt' else 'mfl')
_binaries = [(_mfl, '.')] if os.path.exists(_mfl) else []


a = Analysis(
    ['main.py'],
    pathex=[],
    binaries=_binaries,
    datas=[
        ('LICENSE', '.'),
        ('TERMS_OF_USE.md', '.'),
        ('icon_autopdf.ico', '.'),
    ],
    hiddenimports=[
        'certifi',
        'curl_cffi',
        'yt_dlp.compat._legacy',
        'features',
        'features.base_feature',
        'features.pdf_tools_feature',
        'features.pdf_export_feature',
        'features.image_tools_feature',
        'features.video_downloader_feature',
        'features.metadata_feature',
        'features.legal_feature',
        'features.utils',
        'features.rust_core',
    ],
    hookspath=[],
    hooksconfig={},
    runtime_hooks=[],
    excludes=[],
    noarchive=False,
    optimize=0,
)
pyz = PYZ(a.pure)

exe = EXE(
    pyz,
    a.scripts,
    a.binaries,
    a.datas,
    [],
    name='MyFileLab',
    debug=False,
    bootloader_ignore_signals=False,
    strip=False,
    upx=True,
    upx_exclude=[],
    runtime_tmpdir=None,
    console=False,
    disable_windowed_traceback=False,
    argv_emulation=False,
    target_arch=None,
    codesign_identity=None,
    entitlements_file=None,
    icon=['icon_autopdf.ico'],
)
