# -*- coding: utf-8 -*-
"""
墨水屏阅读器点对点适配 · Studio —— 新界面路线（实验）

独立入口，不改动经典 Tkinter 版 manga_resize.py：
    "C:\\Users\\yeslo\\AppData\\Local\\Programs\\Python\\Python314\\python.exe" manga_resize_studio.py

可选参数：--devtools 打开开发者工具；--selftest <报告文件> 无头自检（供 CI / 打包验证）；
其余位置参数是要直接加入列表的文件/文件夹。
"""
import os
import sys
import traceback


def _res_dir():
    if getattr(sys, "frozen", False) and hasattr(sys, "_MEIPASS"):
        return sys._MEIPASS
    return os.path.dirname(os.path.abspath(__file__))


RES = _res_dir()
if RES not in sys.path:
    sys.path.insert(0, RES)


def _selftest(argv):
    """--selftest <报告文件>：无头检查打包产物（前端资源 / WebView2 DLL / 引擎 / 后端），不建窗口。"""
    i = argv.index("--selftest")
    out = argv[i + 1] if len(argv) > i + 1 and not argv[i + 1].startswith("--") else "selftest_studio.txt"
    L = []
    fails = []

    def add(tag, text):
        L.append("%-9s%s" % (tag, text))

    from studio import backend, preflight

    add("APP", "%s · %s v%s" % (backend.APP_NAME, backend.UI_LABEL, backend.APP_VER))
    add("frozen", str(bool(getattr(sys, "frozen", False))))
    add("exe", sys.executable)
    add("res", RES)

    # 1) 前端资源（spec 里的 studio/web）
    web = os.path.join(RES, "studio", "web")
    need_web = ("index.html", "styles.css", "app.js", "mock.js")
    missing = [n for n in need_web if not os.path.isfile(os.path.join(web, n))]
    if missing:
        add("web", "MISSING %s" % ", ".join(missing))
        fails.append("web")
    else:
        total = sum(os.path.getsize(os.path.join(web, n)) for n in need_web)
        add("web", "ok (%d files, %d bytes)" % (len(need_web), total))

    # 2) 图标与 WebView2 互操作 DLL
    icon = os.path.join(RES, "studio", "studio.ico")
    if os.path.isfile(icon) and os.path.getsize(icon) > 0:
        add("icon", "ok (%d bytes)" % os.path.getsize(icon))
    else:
        add("icon", "MISSING %s" % icon)
        fails.append("icon")

    lib = os.path.join(RES, "studio", "lib")
    libs = [
        os.path.join(lib, "Microsoft.Web.WebView2.Core.dll"),
        os.path.join(lib, "Microsoft.Web.WebView2.WinForms.dll"),
        os.path.join(lib, "runtimes", "win-x64", "native", "WebView2Loader.dll"),
    ]
    missing = [os.path.basename(p) for p in libs if not os.path.isfile(p)]
    if missing:
        add("libs", "MISSING %s" % ", ".join(missing))
        fails.append("libs")
    else:
        add("libs", "ok (3 DLLs)")

    # 3) 系统依赖与宿主（.NET / pythonnet → WinForms + WebView2）
    ok_net, detail_net = preflight.check_netfx()
    add("netfx", detail_net if ok_net else "NOT READY - %s" % detail_net)
    try:
        from studio import host
        add("host", "ok")
    except Exception as e:
        add("host", "FAILED %s: %s" % (type(e).__name__, e))
        fails.append("host")
        host = None
    if host is not None:
        try:
            ok_wv, detail_wv = host.probe_webview2()
            if ok_wv:
                add("webview2", detail_wv)
            else:
                # 运行时是系统组件，CI / 测试机没装不算打包失败；真正启动时 preflight 会弹窗说明
                add("webview2", "NOT AVAILABLE - %s" % detail_wv)
        except Exception as e:
            add("webview2", "PROBE FAILED %s: %s" % (type(e).__name__, e))

    # 4) 处理引擎与后端
    try:
        from PIL import Image
        add("pillow", Image.__version__)
    except Exception as e:
        add("pillow", "MISSING %s" % e)
        fails.append("pillow")
    try:
        import pypdfium2  # noqa: F401
        add("pdfium", "ok")
    except Exception as e:
        add("pdfium", "MISSING %s" % e)
        fails.append("pdfium")
    try:
        import resize_core as core
        api = backend.StudioApi()
        boot = api.bootstrap()
        brands = len(boot["catalog"])
        models = sum(len(v) for v in boot["catalog"].values())
        add("backend", "ok (brands=%d, models=%d, presets=%d, filters=%s)" % (
            brands, models, len(boot["presets"]), ",".join(boot["filters"])))
        add("env", "ffmpeg=%s calibre=%s pdf=%s" % (
            boot["env"].get("ffmpeg") or "none",
            boot["env"].get("calibre") or "none",
            boot["env"].get("pdf")))
        if brands < 8 or models < 80 or not boot["filters"]:
            fails.append("catalog")
            add("catalog", "UNEXPECTED brands=%d models=%d" % (brands, models))
        if not core.probe_pdf_renderer():
            fails.append("pdf")
    except Exception as e:
        add("backend", "FAILED %s: %s" % (type(e).__name__, e))
        fails.append("backend")

    add("result", "OK" if not fails else "FAIL: %s" % ", ".join(fails))
    text = "\n".join(L) + "\n"
    try:
        with open(out, "w", encoding="utf-8") as f:
            f.write(text)
    except Exception:
        pass
    try:
        sys.stdout.write(text)
    except Exception:
        pass
    return 1 if fails else 0


def main():
    if "--selftest" in sys.argv:
        return _selftest(sys.argv)
    debug = ("--devtools" in sys.argv) or ("--debug" in sys.argv)
    startup = [a for a in sys.argv[1:]
               if not a.startswith("-") and os.path.exists(a)]

    # 环境自检要放在导入 studio.host 之前：host 顶层 import clr，
    # 缺 .NET Framework 时会在导入期直接抛异常。打包成窗口化 EXE 后 stderr
    # 不可见，不拦截的话用户只会看到「双击没反应」。
    from studio import preflight

    ok, detail = preflight.check_netfx()
    if not ok:
        preflight.show_missing("netfx", detail)
        return 1

    try:
        from studio import host
    except Exception:
        preflight.show_missing("host", traceback.format_exc(limit=3))
        return 1

    ok, detail = host.probe_webview2()
    if not ok:
        preflight.show_missing("webview2", detail)
        return 1

    from studio import backend
    api = backend.StudioApi()
    index = os.path.join(RES, "studio", "web", "index.html")
    icon = os.path.join(RES, "studio", "studio.ico")
    host.run_studio(
        api, index,
        title="%s · %s" % (backend.APP_NAME, backend.UI_LABEL),
        debug=debug,
        icon=icon if os.path.isfile(icon) else "",
        startup_paths=startup,
        hidden=os.environ.get("MRZ_STUDIO_HIDDEN") == "1",
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
