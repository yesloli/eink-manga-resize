# -*- coding: utf-8 -*-
"""Studio 启动前环境自检与原生提示框。

Studio 依赖两样系统组件：
- .NET Framework 4.7.2 及以上（pythonnet 跑 WinForms 宿主所需）
- Microsoft Edge WebView2 Runtime（页面渲染所需）

经典 Tkinter 版两样都不需要，所以缺组件时的提示里会顺带给出替代方案。
本模块只用标准库（ctypes / winreg / os / sys），保证在 .NET 与 WebView2
都不可用时也能弹出原生 Win32 MessageBox，把原因和下载链接告诉用户——
打包成窗口化 EXE 后 stderr 不可见，否则用户只会看到「双击没反应」。
"""
from __future__ import annotations

import ctypes
import os
import sys

APP_TITLE = "墨水屏阅读器点对点适配 · Studio"

# pythonnet 3.x 的 Python.Runtime.dll 针对 netstandard2.0，要求 .NET Framework 4.7.2+。
# Release 值对应关系（官方文档）：4.7.2 = 461808，4.8 = 528040，4.8.1 = 533320。
NETFX_MIN_RELEASE = 461808
NETFX_URL = "https://dotnet.microsoft.com/zh-cn/download/dotnet-framework"
WEBVIEW2_URL = "https://developer.microsoft.com/zh-cn/microsoft-edge/webview2/"

_MB_OK = 0x0
_MB_YESNO = 0x4
_MB_ICONERROR = 0x10
_MB_ICONWARNING = 0x30
_MB_TOPMOST = 0x40000
_MB_SETFOREGROUND = 0x10000
_IDYES = 6

NO_DIALOG_ENV = "MRZ_STUDIO_NO_GUI_DIALOG"


# ---------------------------------------------------------------------------
# .NET Framework 4.x 检测
# ---------------------------------------------------------------------------

def netfx_release():
    """读取 .NET Framework 4.x 的 Release 值；未安装或读不到返回 None。"""
    try:
        import winreg
    except Exception:
        return None
    path = r"SOFTWARE\Microsoft\NET Framework Setup\NDP\v4\Full"
    for flags in (winreg.KEY_READ | winreg.KEY_WOW64_64KEY, winreg.KEY_READ):
        try:
            with winreg.OpenKey(winreg.HKEY_LOCAL_MACHINE, path, 0, flags) as k:
                val, _typ = winreg.QueryValueEx(k, "Release")
                return int(val)
        except Exception:
            continue
    return None


def netfx_label(release: int) -> str:
    """把 Release 数值翻成人类可读的版本号。"""
    table = (
        (533320, "4.8.1"), (528040, "4.8"), (461808, "4.7.2"), (461308, "4.7.1"),
        (460798, "4.7"), (394802, "4.6.2"), (394254, "4.6.1"), (393295, "4.6"),
        (379893, "4.5.2"), (378675, "4.5.1"), (378389, "4.5"),
    )
    for rel, name in table:
        if release >= rel:
            return name
    return "低于 4.5"


def check_netfx():
    """返回 (是否满足, 说明文字)。"""
    rel = netfx_release()
    if rel is None:
        return False, "没有在注册表里找到 .NET Framework 4.x 的安装记录。"
    if rel < NETFX_MIN_RELEASE:
        return False, "检测到 .NET Framework %s（Release %d），低于需要的 4.7.2。" % (
            netfx_label(rel), rel)
    return True, "%s（Release %d）" % (netfx_label(rel), rel)


# ---------------------------------------------------------------------------
# 原生提示框
# ---------------------------------------------------------------------------

def _dpi_aware():
    try:
        ctypes.windll.shcore.SetProcessDpiAwareness(2)
    except Exception:
        try:
            ctypes.windll.user32.SetProcessDPIAware()
        except Exception:
            pass


def _messagebox(text: str, caption: str, flags: int) -> int:
    """原生 Win32 MessageBoxW。独立成函数便于单测替换。"""
    _dpi_aware()
    try:
        return int(ctypes.windll.user32.MessageBoxW(None, text, caption, flags))
    except Exception:
        try:
            sys.stderr.write("[%s] %s\n" % (caption, text))
        except Exception:
            pass
        return 0


def open_url(url: str):
    """用系统默认浏览器打开链接。"""
    try:
        os.startfile(url)
        return True
    except Exception:
        try:
            import webbrowser
            return bool(webbrowser.open(url))
        except Exception:
            return False


_TEXT = {
    "netfx": (
        "无法启动 Studio：缺少 .NET Framework 4.7.2 或更高版本。",
        "Studio 的新界面依赖 .NET Framework 4.x 运行"
        "（经典版「墨水屏阅读器点对点适配」不需要）。",
        "解决办法：\n"
        "1. 安装 .NET Framework 4.8（Windows 10 1903 及以上的正常系统一般已自带）\n"
        "2. 或改用经典版「墨水屏阅读器点对点适配」（不依赖 WebView2 与 .NET）",
        NETFX_URL,
    ),
    "webview2": (
        "无法启动 Studio：缺少 Microsoft Edge WebView2 运行时。",
        "Studio 的新界面需要 WebView2 来渲染页面"
        "（经典版「墨水屏阅读器点对点适配」不需要）。",
        "解决办法：\n"
        "1. 安装 Microsoft Edge WebView2 Runtime（Evergreen 版即可；\n"
        "   正常的 Windows 10/11 一般已随 Edge 一起安装）\n"
        "2. 或改用经典版「墨水屏阅读器点对点适配」（不依赖 WebView2 与 .NET）",
        WEBVIEW2_URL,
    ),
    "init": (
        "Studio 界面初始化失败：WebView2 无法正常创建。",
        "系统里可能装有 WebView2 Runtime，但被损坏或被系统策略禁用。",
        "解决办法：\n"
        "1. 重新安装 Microsoft Edge WebView2 Runtime 后再试\n"
        "2. 或改用经典版「墨水屏阅读器点对点适配」",
        WEBVIEW2_URL,
    ),
    "host": (
        "无法启动 Studio：界面组件加载失败。",
        "可能是 .NET Framework 4.x 安装不完整，或文件被安全软件拦截。",
        "解决办法：\n"
        "1. 安装 / 修复 .NET Framework 4.7.2 或更高版本后再试\n"
        "2. 或改用经典版「墨水屏阅读器点对点适配」",
        NETFX_URL,
    ),
}


def _shorten(text: str, limit: int = 360) -> str:
    s = " ".join(str(text or "").split())
    if len(s) > limit:
        s = s[:limit].rstrip() + "…"
    return s


def build_message(kind: str, detail: str = ""):
    """生成 (正文, 下载链接)。"""
    head, why, how, url = _TEXT.get(kind, _TEXT["host"])
    parts = [head, "", why]
    if detail:
        parts += ["", "详细信息：%s" % _shorten(detail)]
    parts += ["", how]
    if url:
        parts += ["", "是否现在打开下载页面？（点「是」用默认浏览器打开）"]
    return "\n".join(parts), url


def show_missing(kind: str, detail: str = "", caption: str = APP_TITLE) -> None:
    """弹出缺失组件的说明框；用户点「是」时打开对应下载页。

    kind: "netfx" | "webview2" | "init" | "host"
    """
    text, url = build_message(kind, detail)
    cap = caption or APP_TITLE
    if os.environ.get(NO_DIALOG_ENV) == "1":
        # 自动化测试用：不弹窗，把内容写到 stderr 供断言
        try:
            sys.stderr.write("[preflight:%s] %s\n" % (kind, text.replace("\n", " | ")))
            sys.stderr.flush()
        except Exception:
            pass
        return
    flags = _MB_TOPMOST | _MB_SETFOREGROUND
    if url:
        flags |= _MB_YESNO | _MB_ICONWARNING
    else:
        flags |= _MB_OK | _MB_ICONERROR
    res = _messagebox(text, cap, flags)
    if url and res == _IDYES:
        open_url(url)
