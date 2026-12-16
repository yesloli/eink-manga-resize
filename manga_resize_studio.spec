# -*- mode: python ; coding: utf-8 -*-
"""
Studio 新界面路线的 PyInstaller 打包配置（实验，独立于经典版 manga_resize.spec）。

用法（在仓库根目录）：
    "C:\\Users\\yeslo\\AppData\\Local\\Programs\\Python\\Python314\\python.exe" ^
        -m PyInstaller --noconfirm --clean manga_resize_studio.spec

产物：dist/墨水屏阅读器点对点适配 Studio.exe（单文件、无控制台窗口）。
内置：前端页面 studio/web、WebView2 互操作 DLL（studio/lib）、pythonnet 运行时、
pypdfium2（PDF 支持）；ffmpeg / Calibre 仍是可选的系统级外部工具，不打包。
"""
import os
from PyInstaller.utils.hooks import collect_all

root = os.path.abspath(os.getcwd())

datas = [
    ("studio/web", "studio/web"),
    ("studio/lib", "studio/lib"),
    ("studio/studio.ico", "studio"),
]
binaries = []
hiddenimports = [
    "clr_loader",
    "clr_loader.netfx",
    "clr_loader.ffi",
    "clr_loader.ffi.netfx",
    "clr_loader.util.runtime_spec",
    "pythonnet",
    "clr",
    "cffi",
    "_cffi_backend",
    "studio.backend",
    "studio.host",
    "studio.preflight",
]

# PDF 渲染（与原版一致只带 pypdfium2）
for pkg in ("pypdfium2",):
    d, b, h = collect_all(pkg)
    datas += d
    binaries += b
    hiddenimports += h

EXCLUDES = [
    # Studio 不建 Tk 窗口，也不需要 pywebview（WebView2 DLL 已随包在 studio/lib）
    "tkinter", "_tkinter", "tkinterdnd2", "webview",
    "PyQt5", "PyQt6", "PySide2", "PySide6",
    # 避免把 pymupdf / 数据科学全家桶拖进来
    "fitz", "pymupdf", "pymupdf4llm", "pymupdf_layout",
    "onnxruntime", "numpy", "networkx", "psutil", "flatbuffers",
    "tabulate", "protobuf", "tqdm", "yaml",
    "matplotlib", "scipy", "pandas", "IPython", "pytest",
    "setuptools", "pip", "wheel",
    # 离线工具用不到 AVIF 图片与 TLS（IMG_EXT 只含 jpg/png/webp/gif/bmp）；
    # 去掉它们能省约 6 MB，不影响任何现有功能
    "PIL.AvifImagePlugin", "PIL._avif",
    "ssl", "_ssl", "hashlib", "_hashlib",
]

a = Analysis(
    ["manga_resize_studio.py"],
    pathex=[root],
    binaries=binaries,
    datas=datas,
    hiddenimports=hiddenimports,
    hookspath=[],
    hooksconfig={},
    runtime_hooks=[],
    excludes=EXCLUDES,
    noarchive=False,
)

# Pillow 的二进制扩展是 hook 直接收的，不会走 EXCLUDES，这里按文件名再筛一遍
_DROP_BINS = ("_avif", "libcrypto-3", "libssl-3", "_ssl.", "_hashlib.")
a.binaries = [x for x in a.binaries
              if not any(k in os.path.basename(x[0]).lower() for k in _DROP_BINS)]

pyz = PYZ(a.pure)

exe = EXE(
    pyz,
    a.scripts,
    a.binaries,
    a.datas,
    [],
    name="墨水屏阅读器点对点适配 Studio",
    debug=False,
    bootloader_ignore_signals=False,
    strip=False,
    upx=False,
    runtime_tmpdir=None,
    console=False,
    disable_windowed_traceback=False,
    icon="studio/studio.ico",
)
