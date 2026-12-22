"""Visible-window smoke for node 35 extras: taskbar progress + tray icon/notifications.

User-confirmed (2026-12-21 17:58 "你做冒烟"). Runs against the packaged
release EXE with an isolated APPDATA (real %APPDATA%\\MangaResize\\config.json
is never touched), a real visible window, real mouse/keyboard input, and
screenshots of the whole primary screen (plus taskbar/bottom-right crops):

- fresh launch logs `托盘图标已就绪…` / `任务栏进度已就绪`
- tray icon present in the notification area (overflow opened by clicking
  the taskbar chevron and captured in a screenshot)
- left click callback restores a minimized window (WM_APP+0x51/WM_LBUTTONUP)
- right click callback opens the tray menu (real TrackPopupMenu, screenshot)
  and keyboard Down+Enter activates `显示主窗口`
- taskbar button shows a green determinate progress bar while processing a
  synthetic 200-image comic (processed by the built-in encoder), turns yellow when
  `停止` is clicked, and clears after the stopped run finishes
- background (window not foreground) completion raises a tray balloon
  (`NIF_INFO`) captured in a screenshot
- tray menu `退出` closes the app with exit code 0 and empty stderr
"""
import ctypes
import ctypes.wintypes as wt
import json
import os
import shutil
import subprocess
import sys
import tempfile
import time
import zipfile
from pathlib import Path

from PIL import ImageGrab

SCRIPT_DIR = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, SCRIPT_DIR)
import wlib

ROOT = str(Path(__file__).resolve().parents[2])
def _default_exe():
    dist = os.path.join(ROOT, "dist")
    if os.path.isdir(dist):
        for name in sorted(os.listdir(dist), reverse=True):
            cand = os.path.join(dist, name, "mrz-gui.exe")
            if name.startswith("mrz-portable-win64-") and os.path.isfile(cand):
                return cand
    return os.path.join(ROOT, "target", "release", "mrz-gui.exe")


EXE = os.environ.get("MRZ_GUI_EXE") or _default_exe()
RUN = os.path.abspath(os.environ.get("MRZ_SMOKE_TRAY_RUN") or os.path.join(tempfile.gettempdir(), "mrz_visible_smoke_tray"))
SHOTS = os.path.abspath(os.environ.get("MRZ_SMOKE_TRAY_SHOTS") or os.path.join(RUN, "shots"))
APP_TITLE = "墨水屏阅读器点对点适配"
WM_TRAY = 0x8000 + 0x51
WM_LBUTTONUP = 0x0202
WM_RBUTTONUP = 0x0205
SW_MINIMIZE = 6

checks = []
notes = []
u = wlib.u


def check(name, ok, detail=""):
    checks.append((name, bool(ok), detail))
    print(("PASS " if ok else "FAIL ") + name + ((" | " + str(detail)) if detail else ""), flush=True)


def release_modifiers():
    for vk in (0x10, 0x11, 0x12, 0x5B, 0x5C):
        try:
            wlib.key_up(vk)
        except Exception:
            pass


def shot_full(name):
    path = os.path.join(SHOTS, name)
    ImageGrab.grab(all_screens=False).save(path)
    print("  shot", name, flush=True)
    return path


def taskbar_colors(path):
    """Count green/yellow pixels in the bottom taskbar strip (progress overlay)."""
    from PIL import Image
    im = Image.open(path).convert("RGB")
    w, h = im.size
    strip = im.crop((0, h - 60, w, h))
    px = strip.load()
    green = yellow = 0
    for yy in range(strip.height):
        for xx in range(strip.width):
            r, g, b = px[xx, yy]
            if g >= 110 and g - r >= 35 and g - b >= 35:
                green += 1
            if r >= 160 and g >= 120 and b <= 90 and r - b >= 80:
                yellow += 1
    return green, yellow


def crop(src, box, name):
    from PIL import Image
    im = Image.open(src)
    im.crop(box).save(os.path.join(SHOTS, name))


def build_big_epub(dst, n_pages):
    z0 = zipfile.ZipFile(os.path.join(ROOT, "fixtures", "epubs", "ep03_gallery_min_side.epub"))
    imgs = [z0.read(f"OEBPS/Images/g{i}.png") for i in range(1, 6)]
    with zipfile.ZipFile(dst, "w") as z:
        zi = zipfile.ZipInfo("mimetype")
        zi.compress_type = zipfile.ZIP_STORED
        z.writestr(zi, "application/epub+zip")
        z.writestr("META-INF/container.xml", z0.read("META-INF/container.xml"))
        items = "".join(
            f'<item id="img{i}" href="Images/g{i + 1:03d}.png" media-type="image/png"/>' for i in range(n_pages)
        )
        body = "".join(f'<img src="../Images/g{i + 1:03d}.png"/>' for i in range(n_pages))
        opf = (
            '<?xml version="1.0" encoding="utf-8"?>\n'
            '<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="bookid">\n'
            '<metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>Big Synthetic</dc:title></metadata>\n'
            f'<manifest><item id="pg0" href="Text/gallery.xhtml" media-type="application/xhtml+xml"/>{items}</manifest>\n'
            '<spine><itemref idref="pg0"/></spine>\n</package>'
        )
        z.writestr("OEBPS/content.opf", opf)
        z.writestr(
            "OEBPS/Text/gallery.xhtml",
            '<?xml version="1.0" encoding="utf-8"?>\n<!DOCTYPE html>\n'
            '<html xmlns="http://www.w3.org/1999/xhtml"><head><title>图集页</title></head>\n'
            f"<body>{body}</body></html>",
        )
        for i in range(n_pages):
            z.writestr(f"OEBPS/Images/g{i + 1:03d}.png", imgs[i % 5])


def make_config(path, out_dir):
    cfg = {
        "mode": "manual",
        "brand": "掌阅 iReader",
        "model": "Ocean 3 Plus",
        "width": 800,
        "height": 1200,
        "filter": "spline",
        "quality": 2,
        "out_mode": "custom",
        "out_dir": out_dir,
        "scan_subdirs": False,
        "overwrite": False,
        "rotate_spread": False,
        "rotate_dir": 1,
        "workers": 1,
        "calibre": "",
        "last_dir": "",
        "geom": "",
        "custom_devices": {},
        "module": "comic",
        "nv_w": 1440,
        "nv_h": 1920,
        "nv_col": 1300,
        "nv_rot_on": True,
        "nv_rot": 2,
    }
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w", encoding="utf-8") as f:
        json.dump(cfg, f, ensure_ascii=False, indent=2)


class Sess:
    def __init__(self, tag, args, config_path):
        self.tag = tag
        self.state = os.path.join(RUN, f"state_{tag}.json")
        self.inbox = os.path.join(RUN, f"inbox_{tag}")
        self.stderr_path = os.path.join(RUN, f"{tag}-stderr.txt")
        self.stdout_path = os.path.join(RUN, f"{tag}-stdout.txt")
        self.args = args
        self.config_path = config_path
        self.proc = None
        self.hwnd = None
        self.out = None
        self.err = None
        self.env = dict(os.environ)
        self.env.update(
            APPDATA=os.path.join(RUN, "appdata"),
            MRZ_GUI_HITMAP_DUMP=self.state,
            MRZ_GUI_INBOX=self.inbox,
            TEMP=os.path.join(RUN, "tmp"),
            TMP=os.path.join(RUN, "tmp"),
        )

    def start(self):
        os.makedirs(self.inbox, exist_ok=True)
        os.makedirs(os.path.join(RUN, "tmp"), exist_ok=True)
        if os.path.exists(self.state):
            os.remove(self.state)
        make_config(self.config_path, os.path.join(RUN, "out"))
        self.out = open(self.stdout_path, "wb")
        self.err = open(self.stderr_path, "wb")
        self.proc = subprocess.Popen([EXE] + self.args, cwd=RUN, env=self.env, stdout=self.out, stderr=self.err)
        print(f"[{self.tag}] pid {self.proc.pid}", flush=True)
        for _ in range(200):
            if self.proc.poll() is not None:
                raise AssertionError(f"[{self.tag}] exited early rc={self.proc.returncode}")
            for h in wlib.top_windows(self.proc.pid):
                if wlib.win_text(h) == APP_TITLE:
                    self.hwnd = h
                    break
            if self.hwnd:
                break
            time.sleep(0.05)
        assert self.hwnd, f"[{self.tag}] no main window"
        self.wait(lambda s: len(s.get("hits") or []) > 5, 15, "first frame")
        u.SetWindowPos(self.hwnd, None, 60, 80, 0, 0, 0x0001 | 0x0004)
        time.sleep(0.3)
        release_modifiers()
        wlib.focus_window(self.hwnd)
        time.sleep(0.3)

    def read(self):
        return wlib.read_state(self.state)

    def wait(self, pred, timeout=10.0, desc=""):
        try:
            return wlib.wait_state(self.state, pred, timeout=timeout)
        except TimeoutError as e:
            st = self.read()
            logs = [l["msg"] for l in st.get("logs", [])][-6:]
            raise AssertionError(
                f"[{self.tag}] wait {desc}: {e}; busy={st.get('busy')} phase={st.get('phase')} "
                f"files={len(st.get('files', []))} footer={st.get('footer')} logs={logs}"
            ) from e

    def shot(self, name):
        return shot_full(name)

    def finish(self, how="close"):
        if self.proc and self.proc.poll() is None:
            u.PostMessageW(self.hwnd, 0x0010, 0, 0)
        try:
            self.proc.wait(timeout=8)
        except Exception:
            self.proc.kill()
            self.proc.wait(timeout=5)
        if self.out:
            self.out.close()
        if self.err:
            self.err.close()
        err = os.path.getsize(self.stderr_path) if os.path.exists(self.stderr_path) else -1
        notes.append(f"[{self.tag}] rc={self.proc.returncode} stderr={err}B")
        return self.proc.returncode, err


def main():
    global EXE
    os.makedirs(RUN, exist_ok=True)
    os.makedirs(SHOTS, exist_ok=True)
    work = os.path.join(RUN, "work")
    out = os.path.join(RUN, "out")
    for d in (work, out):
        shutil.rmtree(d, ignore_errors=True)
        os.makedirs(d, exist_ok=True)
    shutil.rmtree(os.path.join(RUN, "appdata"), ignore_errors=True)
    cfg_path = os.path.join(RUN, "appdata", "MangaResize", "config.json")
    big = os.path.join(work, "big200.epub")
    build_big_epub(big, 200)
    medium = os.path.join(work, "medium32.epub")
    build_big_epub(medium, 32)
    print("EXE", EXE, os.path.getsize(EXE), "big", os.path.getsize(big), flush=True)

    # ---------------- Phase A: big job, tray icon/menu, taskbar progress/stop
    s = Sess("a", [big], cfg_path)
    try:
        s.start()
        st = s.wait(
            lambda s: len(s.get("files") or []) == 1 and len(s.get("infos") or {}) == 1 and not s.get("scanning") and not s.get("busy"),
            30,
            "big scanned",
        )
        logs = [l["msg"] for l in st.get("logs", [])]
        check("startup_tray_ready_log", any("托盘图标已就绪" in m for m in logs), [m for m in logs if "托盘" in m])
        check("startup_taskbar_ready_log", any("任务栏进度已就绪" in m for m in logs), [m for m in logs if "任务栏" in m])
        shot = s.shot("01-window-and-taskbar.png")
        crop(shot, (0, 1380, 2560, 1440), "01b-taskbar.png")
        base_g, base_y = taskbar_colors(shot)

        # --- open tray overflow by clicking the chevron next to the tray icons
        tray = u.FindWindowW("Shell_TrayWnd", None)
        chev = None
        if tray:
            tn = u.FindWindowExW(tray, None, "TrayNotifyWnd", None)
            if tn:
                btn = u.FindWindowExW(tn, None, "Button", None)
                if btn:
                    l, t, w, h = wlib.window_rect(btn)
                    chev = (l + w // 2, t + h // 2)
        check("taskbar_chevron_found", chev is not None, chev)
        if chev:
            wlib.click(chev[0], chev[1], settle=0.2)
            time.sleep(0.7)
            ov = u.FindWindowW("NotifyIconOverflowWindow", None)
            vis = bool(ov) and bool(u.IsWindowVisible(ov))
            ov_rect = wlib.window_rect(ov) if ov else None
            shot = s.shot("02-tray-overflow.png")
            if ov:
                l, t, w, h = ov_rect
                crop(shot, (max(0, l - 20), max(0, t - 20), min(2560, l + w + 20), min(1440, t + h + 20)), "02b-tray-overflow-crop.png")
            check("tray_overflow_opened", vis, {"rect": ov_rect})
            # close overflow by clicking an empty desktop spot on the right
            wlib.click(1700, 320, settle=0.2)
            time.sleep(0.4)

        # --- left click callback restores a minimized window
        wlib.mouse_move(1500, 400)
        u.ShowWindow(s.hwnd, SW_MINIMIZE)
        time.sleep(0.5)
        minimized = bool(u.IsIconic(s.hwnd))
        u.PostMessageW(s.hwnd, WM_TRAY, 1, WM_LBUTTONUP)
        time.sleep(0.6)
        restored = not bool(u.IsIconic(s.hwnd)) and bool(u.IsWindowVisible(s.hwnd))
        fg = wlib.win_text(u.GetForegroundWindow())
        check("tray_left_click_restores_minimized", minimized and restored, {"minimized": minimized, "restored": restored, "fg": fg})
        wlib.focus_window(s.hwnd)
        time.sleep(0.3)

        # --- right click callback opens the real tray menu; Down + Enter -> 显示主窗口
        wlib.mouse_move(760, 560)
        u.PostMessageW(s.hwnd, WM_TRAY, 1, WM_RBUTTONUP)
        time.sleep(0.6)
        menu_wnds = []

        def _enum(h, _):
            if bool(u.IsWindowVisible(h)) and wlib.class_name(h) == "#32768":
                menu_wnds.append(h)
            return True

        wlib.u.EnumWindows(wlib.ENUMPROC(_enum), 0)
        menu_shot = s.shot("03-tray-context-menu.png")

        def _menu_rect(h, _):
            if bool(u.IsWindowVisible(h)) and wlib.class_name(h) == "#32768" and menu_mr[0] is None:
                menu_mr[0] = wlib.window_rect(h)
            return True

        menu_mr = [None]
        u.EnumWindows(wlib.ENUMPROC(_menu_rect), 0)
        if menu_mr[0]:
            l, t, w, h = menu_mr[0]
            crop(menu_shot, (max(0, l - 30), max(0, t - 30), min(2560, l + w + 30), min(1440, t + h + 30)), "03b-tray-menu-crop.png")
        check("tray_right_click_menu_visible", len(menu_wnds) > 0, {"menus": len(menu_wnds), "rect": menu_mr[0]})
        wlib.key_vk(0x28)  # Down -> 显示主窗口
        time.sleep(0.15)
        wlib.key_vk(0x0D)  # Enter
        time.sleep(0.5)
        st = s.read()
        check("tray_menu_show_window_item", not bool(u.IsIconic(s.hwnd)) and bool(u.IsWindowVisible(s.hwnd)), {"fg": wlib.win_text(u.GetForegroundWindow())})

        # --- taskbar progress: start processing big book (custom out dir, no modal)
        wlib.focus_window(s.hwnd)
        time.sleep(0.3)
        st = s.read()
        x, y = wlib.hit_center_screen(s.hwnd, st, "btn.apply")
        wlib.click(x, y, settle=0.05)
        st = s.wait(lambda s: s.get("busy") and s.get("phase") == "run", 5, "apply started")
        t_start = time.time()
        time.sleep(1.3)
        st = s.read()
        prog, sub = st.get("progress"), st.get("sub_progress")
        # During the first book the engine reports overall (0, n) while image
        # ticks flow via `sub` (the taskbar bar derives its fraction from them).
        check("running_progress_visible_state", bool(st.get("busy")) and st.get("phase") == "run" and prog is not None and prog[0] == 0 and prog[1] == 1 and sub is not None and sub[1] == 200 and sub[0] >= 1,
              {"progress": prog, "sub": sub, "footer": st.get("footer")})
        run_shot = s.shot("04-progress-running.png")
        crop(run_shot, (0, 1380, 2560, 1440), "04b-taskbar-running.png")
        crop(run_shot, (40, 60, 1380, 1090), "04c-window-running.png")
        run_g, run_y = taskbar_colors(run_shot)
        check("taskbar_green_progress_pixels", run_g - base_g >= 80, {"green": run_g, "baseline": base_g})

        # --- click 停止 -> paused yellow bar while current book winds down
        st = s.read()
        x, y = wlib.hit_center_screen(s.hwnd, st, "btn.stop")
        wlib.click(x, y, settle=0.02)
        t_stop = time.time()
        stopper = None
        while time.time() - t_stop < 3.0:
            st = s.read()
            if st.get("stopping") and st.get("busy"):
                stopper = st
                break
            time.sleep(0.02)
        time.sleep(0.12)
        pshot = s.shot("05-progress-paused.png")
        crop(pshot, (0, 1380, 2560, 1440), "05b-taskbar-paused.png")
        pause_g, pause_y = taskbar_colors(pshot)
        check("taskbar_yellow_paused_pixels", pause_y - base_y >= 50, {"yellow": pause_y, "baseline": base_y, "green": pause_g})
        stp = s.read()
        check("stopping_state_and_footer", bool(stp.get("stopping")) and stp.get("busy") and "正在停止" in (stp.get("footer") or {}).get("text", ""),
              {"footer": stp.get("footer"), "progress": stp.get("progress"), "sub": stp.get("sub_progress")})
        st = s.wait(lambda s: (not s.get("busy")) and (s.get("last_done") or {}).get("stopped") is True, 40, "stopped done")
        stop_secs = time.time() - t_stop
        done = st.get("last_done") or {}
        footer = (st.get("footer") or {}).get("text", "")
        check("stopped_done_after_progress", done.get("stopped") is True and done.get("done", 0) + done.get("skipped", 0) + done.get("failed", 0) >= 1,
              {"last_done": done, "waited_s": round(stop_secs, 2)})
        check("stopped_footer_text", footer.startswith("已停止"), footer)
        time.sleep(0.3)
        sshot = s.shot("06-stopped.png")
        crop(sshot, (0, 1380, 2560, 1440), "06b-taskbar-idle.png")
        idle_g, idle_y = taskbar_colors(sshot)
        check("taskbar_progress_cleared_after_stop", abs(idle_g - base_g) <= 30 and abs(idle_y - base_y) <= 30,
              {"green": idle_g, "yellow": idle_y, "baseline": (base_g, base_y)})
        notes.append(f"phase A: run progress {prog}/{sub}; taskbar px baseline={base_g}/{base_y} running={run_g}/{run_y} paused={pause_g}/{pause_y} idle={idle_g}/{idle_y}; stop wait {stop_secs:.2f}s; done={done}")

        # --- exit via tray menu: right click -> Down Down Enter (退出)
        wlib.mouse_move(760, 560)
        u.PostMessageW(s.hwnd, WM_TRAY, 1, WM_RBUTTONUP)
        time.sleep(0.6)
        menu2 = s.shot("08-tray-menu-exit.png")
        wlib.key_vk(0x28)
        time.sleep(0.15)
        wlib.key_vk(0x28)
        time.sleep(0.15)
        wlib.key_vk(0x0D)
        try:
            rc = s.proc.wait(timeout=6)
        except subprocess.TimeoutExpired:
            rc = None
        check("tray_menu_exit_closes_app", rc == 0, {"rc": rc})
    finally:
        rc, err = s.finish()
        notes.append(f"[a] end rc={rc} stderr={err}B")
        check("phase_a_exit_zero_clean", rc == 0 and err == 0, {"rc": rc, "stderr": err})

    # ---------------- Phase B: background completion -> tray balloon
    shutil.rmtree(out, ignore_errors=True)
    os.makedirs(out, exist_ok=True)
    s2 = Sess("b", [medium], cfg_path)
    try:
        s2.start()
        st = s2.wait(
            lambda s: len(s.get("files") or []) == 1 and len(s.get("infos") or {}) == 1 and not s.get("scanning") and not s.get("busy"),
            20,
            "medium scanned",
        )
        wlib.focus_window(s2.hwnd)
        time.sleep(0.3)
        st = s2.read()
        x, y = wlib.hit_center_screen(s2.hwnd, st, "btn.apply")
        wlib.click(x, y, settle=0.05)
        s2.wait(lambda s: s.get("busy") or s.get("last_done"), 4, "small apply started")
        # move focus to the desktop so the app window is in the background
        wlib.click(1700, 320, settle=0.05)
        time.sleep(0.15)
        fg_before = wlib.win_text(u.GetForegroundWindow())
        still_app = u.GetForegroundWindow() == s2.hwnd
        st = s2.wait(lambda s: (not s.get("busy")) and (s.get("last_done") or {}).get("done") == 1 and (s.get("last_done") or {}).get("stopped") is False,
                     30, "medium done")
        t_done = time.time()
        # Windows 10 shows the NIF_INFO balloon after a short slide-in; wait
        # until it is fully visible before capturing.
        time.sleep(0.85)
        bshot = s2.shot("07-balloon-done.png")
        crop(bshot, (1600, 1000, 2560, 1440), "07b-balloon-crop.png")
        crop(bshot, (2000, 1120, 2560, 1440), "07c-balloon-zoom.png")
        done = st.get("last_done") or {}
        fg_at = wlib.win_text(u.GetForegroundWindow())
        notes.append(f"phase B: last_done={done}; fg_before={fg_before!r} app_foreground_before={still_app} fg_at={fg_at!r}; shot +{time.time() - t_done:.2f}s")
        check("background_run_completed", done.get("done") == 1 and done.get("failed") == 0, done)
        check("app_was_background_when_done", (not still_app) and u.GetForegroundWindow() != s2.hwnd, {"fg": fg_at})
        # verify a balloon window existed? (Windows 10 renders balloon as a toast window on the shell; screenshot evidence)
        # After balloon, the app is still alive and closes via WM_CLOSE.
        rc2, err2 = s2.finish()
        check("phase_b_exit_zero_clean", rc2 == 0 and err2 == 0, {"rc": rc2, "stderr": err2})
    finally:
        rc2, err2 = s2.finish()

    passed = sum(1 for _, ok, _ in checks if ok)
    failed = len(checks) - passed
    print(f"\nSUMMARY: {passed} passed, {failed} failed", flush=True)
    for n, ok, d in checks:
        if not ok:
            print("  FAILED:", n, d, flush=True)
    with open(os.path.join(RUN, "tray_smoke_results.json"), "w", encoding="utf-8") as f:
        json.dump(
            {
                "exe": EXE,
                "size": os.path.getsize(EXE),
                "shots": [p.name for p in sorted(Path(SHOTS).glob("*.png"))],
                "checks": [{"name": n, "ok": ok, "detail": d} for n, ok, d in checks],
                "notes": notes,
            },
            f,
            ensure_ascii=False,
            indent=1,
        )
    return 0 if failed == 0 else 1


if __name__ == "__main__":
    sys.exit(main())
