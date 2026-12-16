# -*- coding: utf-8 -*-
"""
Studio 窗口宿主：WinForms + WebView2（pythonnet 直连），不依赖 pywebview 的 JS 桥。

为什么不用 pywebview：
- 在 Python 3.14 + pythonnet 3.2.1 环境里，它的 evaluate_js 会在注入桥接脚本时
  卡死（loaded 事件永远不触发），窗口起不来；
- 前端只需要「JS 调 Python 方法」和「拖放拿真实路径」两件事，直接用
  WebView2 的 chrome.webview.postMessage 做一层极简 JSON-RPC 更可控。

对前端暴露的接口与 pywebview 一致：
    window.pywebview.api.<method>(...args) -> Promise
    启动完成后派发 window 的 'pywebviewready' 事件
"""
from __future__ import annotations

import ctypes
import json
import os
import sys
import threading
import traceback

BG_LIGHT = "#eef2fb"
BG_DARK = "#0b0d17"


def _dlog(*a):
    if os.environ.get("MRZ_STUDIO_DEBUG") == "1":
        try:
            sys.stderr.write("[host] " + " ".join(str(x) for x in a) + "\n")
            sys.stderr.flush()
        except Exception:
            pass


def _find_webview_lib() -> str:
    """定位 Microsoft.Web.WebView2 的互操作 DLL（优先用 studio/lib，其次 pywebview 自带的那份）。"""
    here = os.path.dirname(os.path.abspath(__file__))
    candidates = [os.path.join(here, "lib")]
    try:
        import importlib.util
        spec = importlib.util.find_spec("webview")
        if spec and spec.submodule_search_locations:
            candidates.append(os.path.join(list(spec.submodule_search_locations)[0], "lib"))
    except Exception:
        pass
    for d in candidates:
        if os.path.isfile(os.path.join(d, "Microsoft.Web.WebView2.WinForms.dll")):
            return d
    return ""


_LIB_DIR = _find_webview_lib()
if _LIB_DIR:
    for _p in (_LIB_DIR, os.path.join(_LIB_DIR, "runtimes", "win-x64", "native")):
        if os.path.isdir(_p) and _p not in os.environ.get("PATH", "").split(os.pathsep):
            os.environ["PATH"] = _p + os.pathsep + os.environ.get("PATH", "")

import clr  # noqa: E402

if _LIB_DIR:
    clr.AddReference(os.path.join(_LIB_DIR, "Microsoft.Web.WebView2.Core.dll"))
    clr.AddReference(os.path.join(_LIB_DIR, "Microsoft.Web.WebView2.WinForms.dll"))
else:
    clr.AddReference("Microsoft.Web.WebView2.Core")
    clr.AddReference("Microsoft.Web.WebView2.WinForms")
clr.AddReference("System.Windows.Forms")
clr.AddReference("System.Drawing")
clr.AddReference("System")

from System import Action  # noqa: E402
from System.Drawing import ColorTranslator, Icon, Size  # noqa: E402
from System.Threading import ApartmentState, Thread, ThreadStart  # noqa: E402
from System.Windows.Forms import (  # noqa: E402
    Application, DialogResult, DockStyle, FolderBrowserDialog, Form,
    FormStartPosition, OpenFileDialog, SaveFileDialog,
)
from Microsoft.Web.WebView2.Core import CoreWebView2Environment  # noqa: E402
from Microsoft.Web.WebView2.WinForms import CoreWebView2CreationProperties, WebView2  # noqa: E402


def probe_webview2():
    """检测 WebView2 Runtime 是否可用：返回 (是否可用, 版本号或原因)。

    必须在 import clr / 加载 studio/lib 的 WebView2 DLL 成功之后调用。
    缺 Runtime 时 GetAvailableBrowserVersionString 会抛
    WebView2RuntimeNotFoundException；系统里装了但被策略禁用等情况也会抛。
    """
    try:
        ver = str(CoreWebView2Environment.GetAvailableBrowserVersionString() or "").strip()
    except Exception as e:
        return False, "%s: %s" % (type(e).__name__, str(e).strip()[:300])
    if not ver:
        return False, "系统未安装 Microsoft Edge WebView2 Runtime。"
    return True, ver


# 注入到页面里的最小桥接：与 pywebview 的 window.pywebview.api 形状一致
BRIDGE_SHIM = r"""
(function () {
  try {
    if (window.__studioBridge) {
      window.dispatchEvent(new Event('pywebviewready'));
      return;
    }
    window.__studioBridge = true;
    var seq = 0, pending = {};
    window.chrome.webview.addEventListener('message', function (e) {
      var d = e.data;
      if (typeof d === 'string') {
        try { d = JSON.parse(d); } catch (_) { return; }
      }
      if (!d || d.kind !== 'result') return;
      var p = pending[d.id];
      if (!p) return;
      delete pending[d.id];
      if (d.error) p.reject(new Error(d.error)); else p.resolve(d.value);
    });
    // WebView2 专属：把拖放进来的 File 对象交给宿主换真实路径
    window.addEventListener('drop', function (e) {
      try {
        var dt = e.dataTransfer;
        if (dt && dt.files && dt.files.length && window.chrome && window.chrome.webview &&
            window.chrome.webview.postMessageWithAdditionalObjects) {
          window.chrome.webview.postMessageWithAdditionalObjects('FilesDropped', dt.files);
        }
      } catch (_) {}
    }, true);
    window.pywebview = {
      api: new Proxy({}, {
        get: function (_, name) {
          // 别把 API 对象变成 thenable：await / Promise.resolve 会去读 .then
          if (typeof name !== 'string' || name === 'then' || name === 'catch' ||
              name === 'finally' || name === 'toJSON') return undefined;
          return function () {
            var args = Array.prototype.slice.call(arguments);
            return new Promise(function (resolve, reject) {
              var id = ++seq;
              pending[id] = { resolve: resolve, reject: reject };
              try {
                window.chrome.webview.postMessage(JSON.stringify({
                  kind: 'call', id: id, method: String(name), args: args
                }));
              } catch (err) {
                delete pending[id];
                reject(err);
              }
            });
          };
        }
      })
    };
    window.dispatchEvent(new Event('pywebviewready'));
  } catch (e) { console.error('bridge shim failed', e); }
})();
"""


def _make_filter(file_types) -> str:
    parts = []
    for ft in (file_types or ()):
        s = str(ft).strip()
        if "(" in s and s.endswith(")"):
            desc, pat = s.split("(", 1)
            desc = desc.strip() or "文件"
            pat = pat[:-1].strip()
        else:
            desc, pat = "文件", "*.*"
        parts.append("%s (%s)|%s" % (desc, pat, pat))
    return "|".join(parts) if parts else "所有文件 (*.*)|*.*"


def _file_uri(path: str) -> str:
    """Windows 绝对路径 → file:/// URI。

    自己拼而不用 pathlib.as_uri()：Python 3.14 里 as_uri 会 import urllib.request，
    后者顶层又 import hashlib/ssl，会把约 2.6 MB 的 OpenSSL 拖进 EXE；
    离线工具完全用不到 TLS，自己按 RFC 8089 拼同样合法。
    """
    from urllib.parse import quote
    p = os.path.abspath(path).replace("\\", "/")
    if not p.startswith("/"):
        p = "/" + p
    return "file://" + quote(p, safe="/:")


class StudioHost:
    """既是窗口宿主，也是 StudioApi 的文件对话框 / 拖放适配器。"""

    def __init__(self, api, index_html: str, title: str, *, debug=False,
                 icon: str = "", hidden: bool = False,
                 width: int = 1284, height: int = 944,
                 min_size=(1040, 680)):
        self.api = api
        self.index_uri = _file_uri(index_html)
        self.title = title
        self.debug = bool(debug)
        self.icon = icon or ""
        self.hidden = bool(hidden)
        self.width = width
        self.height = height
        self.min_size = min_size
        self.form = None
        self.webview = None
        self.theme = "light"
        self._retried_sandbox = False
        self._retry_needed = False
        self._force_no_sandbox = os.environ.get("MRZ_STUDIO_NO_SANDBOX") == "1"
        self._dbg_msgs = 0

    # ---------- 给 backend 用的文件对话框 ----------

    def create_file_dialog(self, kind, directory="", allow_multiple=False,
                           save_filename="", file_types=()):
        form = self.form
        init = directory if (directory and os.path.isdir(directory)) else ""
        try:
            if kind == "OPEN":
                dlg = OpenFileDialog()
                dlg.Title = "选择文件"
                dlg.Multiselect = bool(allow_multiple)
                dlg.Filter = _make_filter(file_types)
                if init:
                    dlg.InitialDirectory = init
                dlg.RestoreDirectory = True
                if dlg.ShowDialog(form) == DialogResult.OK:
                    return tuple(str(f) for f in dlg.FileNames)
                return None
            if kind == "SAVE":
                dlg = SaveFileDialog()
                dlg.Title = "保存为"
                dlg.Filter = _make_filter(file_types)
                dlg.FileName = save_filename or ""
                if init:
                    dlg.InitialDirectory = init
                dlg.RestoreDirectory = True
                if dlg.ShowDialog(form) == DialogResult.OK:
                    return (str(dlg.FileName),)
                return None
            if kind == "FOLDER":
                dlg = FolderBrowserDialog()
                dlg.Description = "选择文件夹"
                if init:
                    dlg.SelectedPath = init
                if dlg.ShowDialog(form) == DialogResult.OK:
                    return (str(dlg.SelectedPath),)
                return None
        except Exception:
            traceback.print_exc()
        return None

    # ---------- 主题同步 ----------

    def set_theme(self, theme):
        """由前端调用：同步窗口底色、WebView2 底色与 Windows 标题栏深浅。"""
        self.theme = "dark" if str(theme) == "dark" else "light"
        form = self.form
        if form is None:
            return
        try:
            form.BeginInvoke(Action(self._apply_theme))
        except Exception:
            try:
                self._apply_theme()
            except Exception:
                pass

    def _apply_theme(self):
        dark = self.theme == "dark"
        try:
            col = ColorTranslator.FromHtml(BG_DARK if dark else BG_LIGHT)
        except Exception:
            return
        try:
            if self.form is not None:
                self.form.BackColor = col
        except Exception:
            pass
        try:
            if self.webview is not None:
                self.webview.DefaultBackgroundColor = col
        except Exception:
            pass
        try:
            hwnd_obj = self.form.Handle
            hwnd = int(hwnd_obj.ToInt64()) if hasattr(hwnd_obj, "ToInt64") else int(hwnd_obj)
            val = ctypes.c_int(1 if dark else 0)
            dwm = ctypes.windll.dwmapi
            dwm.DwmSetWindowAttribute.argtypes = [
                ctypes.c_void_p, ctypes.c_uint, ctypes.c_void_p, ctypes.c_uint]
            dwm.DwmSetWindowAttribute.restype = ctypes.c_long
            # DWMWA_USE_IMMERSIVE_DARK_MODE：Win10 20H1+/Win11 为 20，早期 1809–1903 为 19
            for attr in (20, 19):
                try:
                    dwm.DwmSetWindowAttribute(
                        ctypes.c_void_p(hwnd), attr, ctypes.byref(val), ctypes.sizeof(val))
                except Exception:
                    pass
            # Win11 起支持 DWMWA_CAPTION_COLOR(35)：标题栏底色与内容底色对齐，玻璃风更整体；
            # 旧系统不支持时该调用只返回错误码，忽略即可。
            try:
                hexcol = (BG_DARK if dark else BG_LIGHT).lstrip("#")
                r, g, b = (int(hexcol[i:i + 2], 16) for i in (0, 2, 4))
                cap = ctypes.c_uint(r | (g << 8) | (b << 16))
                dwm.DwmSetWindowAttribute(
                    ctypes.c_void_p(hwnd), 35, ctypes.byref(cap), ctypes.sizeof(cap))
            except Exception:
                pass
        except Exception:
            pass

    # ---------- WinForms 生命周期 ----------

    def run(self):
        # WebView2 必须活在一个 STA 线程里；Python 主线程已被 CLR 初始化成 MTA，
        # 直接建窗会报 RPC_E_CHANGED_MODE (0x80010106)，所以放到专门的 .NET STA 线程跑。
        # 如果受限环境里 WebView2 沙箱起不来（导航 ConnectionAborted），关窗换 --no-sandbox 重来一轮。
        _dlog("run() start, lib=", _LIB_DIR, "uri=", self.index_uri)
        while True:
            self._retry_needed = False
            thread = Thread(ThreadStart(self._run_ui))
            thread.SetApartmentState(ApartmentState.STA)
            thread.Start()
            thread.Join()
            if not self._retry_needed:
                break
            self._force_no_sandbox = True
            self._retried_sandbox = True
            _dlog("re-launching UI with --no-sandbox")

    def _run_ui(self):
        _dlog("STA ui thread start")
        Application.EnableVisualStyles()
        Application.SetCompatibleTextRenderingDefault(False)

        form = Form()
        form.Text = self.title
        form.Width = self.width
        form.Height = self.height
        form.MinimumSize = Size(self.min_size[0], self.min_size[1])
        form.StartPosition = FormStartPosition.CenterScreen
        form.BackColor = ColorTranslator.FromHtml(BG_DARK if self.theme == "dark" else BG_LIGHT)
        if self.icon and os.path.isfile(self.icon):
            try:
                form.Icon = Icon(self.icon)
            except Exception:
                pass
        form.FormClosed += self._on_closed
        form.Shown += lambda *_: _dlog("form shown")
        self.form = form

        try:
            self._install_webview(extra_no_sandbox=self._force_no_sandbox)
        except Exception:
            traceback.print_exc()

        if self.hidden:
            form.ShowInTaskbar = False
            form.Opacity = 0.0
        _dlog("starting message loop; hidden=", self.hidden)
        Application.Run(form)

    def _install_webview(self, extra_no_sandbox=False):
        form = self.form
        wv = WebView2()
        wv.Dock = DockStyle.Fill
        try:
            wv.DefaultBackgroundColor = ColorTranslator.FromHtml(
                BG_DARK if self.theme == "dark" else BG_LIGHT)
        except Exception:
            pass
        try:
            wv.AllowExternalDrop = True
        except Exception:
            pass

        props = CoreWebView2CreationProperties()
        storage = os.environ.get("MRZ_STUDIO_STORAGE") or os.path.join(
            os.environ.get("LOCALAPPDATA") or os.path.expanduser("~"),
            "MangaResize", "studio_webview2")
        if extra_no_sandbox:
            # 上一轮沙箱失败的 WebView2 进程可能还占着原数据目录，换一个避免 INVALID_STATE
            storage = storage + "_nosb"
        try:
            os.makedirs(storage, exist_ok=True)
        except Exception:
            pass
        props.UserDataFolder = storage
        try:
            props.set_IsInPrivateModeEnabled(False)
        except Exception:
            pass
        args = "--disable-features=ElasticOverscroll"
        if extra_no_sandbox:
            # 受限环境（例如被沙箱包裹的调试会话）里 WebView2 的进程沙箱起不来，
            # 导航会被 ConnectionAborted；关掉沙箱后本地页面可正常渲染。
            args += " --no-sandbox"
        dbg_port = os.environ.get("MRZ_STUDIO_DEBUG_PORT")
        if dbg_port:
            args += " --remote-debugging-port=%s" % dbg_port
        try:
            props.AdditionalBrowserArguments = args
        except Exception:
            pass
        wv.CreationProperties = props

        wv.CoreWebView2InitializationCompleted += self._on_init
        wv.NavigationCompleted += self._on_nav
        wv.WebMessageReceived += self._on_msg
        form.Controls.Add(wv)
        try:
            wv.BringToFront()
        except Exception:
            pass
        self.webview = wv
        _dlog("webview installed, args=", args)
        wv.EnsureCoreWebView2Async(None)

    def _on_closed(self, sender, args):
        Application.Exit()

    def _on_init(self, sender, args):
        _dlog("_on_init IsSuccess=", getattr(args, "IsSuccess", "?"))
        try:
            if not args.IsSuccess:
                try:
                    err = str(args.InitializationException)
                except Exception:
                    err = ""
                sys.stderr.write("WebView2 初始化失败: %s\n" % err)
                self._fail_init(err)
                return
            core = sender.CoreWebView2
            try:
                st = core.Settings
                st.AreDefaultContextMenusEnabled = self.debug
                st.AreDevToolsEnabled = self.debug
                st.IsStatusBarEnabled = False
                st.IsZoomControlEnabled = False
                st.AreBrowserAcceleratorKeysEnabled = self.debug
                st.IsScriptEnabled = True
                st.IsWebMessageEnabled = True
            except Exception:
                pass
            core.Navigate(self.index_uri)
        except Exception:
            traceback.print_exc()

    def _fail_init(self, err: str):
        """WebView2 初始化失败：给用户可见提示并关窗，别留一个空白窗口。"""
        if not self.hidden:
            try:
                from studio import preflight
                preflight.show_missing("init", err)
            except Exception:
                traceback.print_exc()
        try:
            self.form.BeginInvoke(Action(self.form.Close))
        except Exception:
            try:
                self.form.Close()
            except Exception:
                pass

    def _on_nav(self, sender, args):
        ok = bool(getattr(args, "IsSuccess", False))
        status = str(getattr(args, "WebErrorStatus", ""))
        _dlog("_on_nav source=", getattr(sender, "Source", "?"), "success=", ok, "status=", status)
        if not ok:
            if status == "ConnectionAborted" and not self._force_no_sandbox \
                    and not self._retried_sandbox:
                _dlog("WebView2 sandbox likely blocked; will re-launch UI with --no-sandbox")
                self._retry_needed = True
                try:
                    self.form.BeginInvoke(Action(self.form.Close))
                except Exception:
                    traceback.print_exc()
            return
        try:
            sender.ExecuteScriptAsync(BRIDGE_SHIM)
        except Exception:
            traceback.print_exc()

    def _post(self, payload: dict):
        try:
            self.webview.CoreWebView2.PostWebMessageAsJson(json.dumps(payload, ensure_ascii=False))
        except Exception:
            traceback.print_exc()

    def _handle_drop(self, args):
        paths = []
        try:
            objs = args.AdditionalObjects
        except Exception:
            objs = None
        try:
            if objs is None:
                objs = args.get_AdditionalObjects()
        except Exception:
            pass
        if objs is not None:
            for ob in objs:
                try:
                    if "CoreWebView2File" in str(type(ob)):
                        p = str(ob.Path)
                        if p:
                            paths.append(p)
                except Exception:
                    pass
        if paths:
            _dlog("drop paths:", paths)
            threading.Thread(target=self.api.add_paths, args=(paths,), daemon=True).start()

    def _on_msg(self, sender, args):
        try:
            raw = None
            try:
                raw = str(args.WebMessageAsJson)
            except Exception:
                try:
                    raw = str(args.get_WebMessageAsJson())
                except Exception:
                    raw = None
            if raw is None:
                return
            if self._dbg_msgs < 5:
                self._dbg_msgs += 1
                _dlog("msg", raw[:160])
            if raw == '"FilesDropped"':
                self._handle_drop(args)
                return
            msg = json.loads(raw)
            if isinstance(msg, str):
                msg = json.loads(msg)
            if not isinstance(msg, dict) or msg.get("kind") != "call":
                return
            mid = msg.get("id")
            method = str(msg.get("method") or "")
            args_list = msg.get("args") or []
            if method.startswith("_") or not isinstance(args_list, list):
                self._post({"kind": "result", "id": mid, "error": "非法调用"})
                return
            fn = getattr(self.api, method, None)
            if not callable(fn):
                self._post({"kind": "result", "id": mid, "error": "未知方法：%s" % method})
                return
            try:
                value = fn(*args_list)
                self._post({"kind": "result", "id": mid, "value": value})
            except Exception as e:
                traceback.print_exc()
                self._post({"kind": "result", "id": mid,
                            "error": "%s: %s" % (type(e).__name__, e)})
        except Exception:
            traceback.print_exc()


def run_studio(api, index_html: str, title: str, *, debug=False, icon="",
               startup_paths=None, hidden=False):
    # 让 WebView2 按真实 DPI 渲染，避免高分屏上被系统位图放大发虚
    try:
        import ctypes
        try:
            ctypes.windll.shcore.SetProcessDpiAwareness(2)
        except Exception:
            ctypes.windll.user32.SetProcessDPIAware()
    except Exception:
        pass
    host = StudioHost(api, index_html, title, debug=debug, icon=icon, hidden=hidden)
    api.attach(host, startup_paths)
    host.run()
    return host
