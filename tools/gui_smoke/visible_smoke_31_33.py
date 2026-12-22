"""Visible-window smoke test for nodes 31-33 + legacy node 31-32 modal/Toast
checks (user-confirmed on 2026-12-21: "开始吧").

Covers:
- window title / geometry / DPI / runtime icon / EXE icon resource
- Win10 dark title bar switch via theme toggle (DWM + screenshot brightness)
- node 31 novel panel: inline inputs, range, slider, warning, calibration test
  page (real save dialog), screenshot recognition success/failure (real open
  dialogs), novel rotation routing
- node 31-32 modals/toasts: clear confirm cancel/ok, inplace confirm
  cancel/confirm, running progress + stop -> stopped toast, done footer +
  opened output folder button, demo toasts, env modal (redetect / Esc close)
- node 33: env modal row tool picker (real EXE dialog -> config.json written,
  auto clear), Ctrl+O / Ctrl+Shift+O / F5 / Ctrl+Enter / Ctrl+, shortcuts,
  single-instance handoff (second launch with a path + empty wake), CLI path
  launch on a fresh process, Calibre gate modal with a bogus config override
  (cancel / skip), real window close exit code 0 and empty stderr

Backs up and restores %APPDATA%\\MangaResize\\config.json; uses an isolated
MRZ_GUI_INBOX under RUN; never opens a browser, Explorer or registry writes.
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
EXE = os.environ.get("MRZ_GUI_EXE") or os.path.join(ROOT, "target", "debug", "mrz-gui.exe")
RUN = os.path.abspath(
    os.environ.get("MRZ_SMOKE_RUN_DIR") or os.path.join(tempfile.gettempdir(), "mrz_visible_smoke31_33")
)
os.makedirs(RUN, exist_ok=True)
SHOTS = os.path.abspath(os.environ.get("MRZ_SMOKE_SHOTS") or os.path.join(RUN, "shots"))
os.makedirs(SHOTS, exist_ok=True)
CFG = os.path.join(os.environ["APPDATA"], "MangaResize", "config.json")
BACKUP = os.path.join(RUN, "config.backup.json")
APP_TITLE = "墨水屏阅读器点对点适配"

checks = []
notes = []
hwnd = None
proc = None
st0 = None


def check(name, ok, detail=""):
    checks.append((name, bool(ok), detail))
    print(("PASS " if ok else "FAIL ") + name + ((" | " + str(detail)) if detail else ""), flush=True)
    if not ok:
        raise AssertionError(f"{name}: {detail}")


def release_modifiers():
    for vk in (0x10, 0x11, 0x12, 0x5B, 0x5C):
        try:
            wlib.key_up(vk)
        except Exception:
            pass


class Phase:
    def __init__(self, tag, args=None, extra_env=None):
        self.tag = tag
        self.state = os.path.join(RUN, f"state_{tag}.json")
        self.inbox = os.path.join(RUN, f"inbox_{tag}")
        self.stdout_path = os.path.join(RUN, f"{tag}-stdout.txt")
        self.stderr_path = os.path.join(RUN, f"{tag}-stderr.txt")
        self.args = args or []
        self.extra_env = extra_env or {}
        self.proc = None
        self.hwnd = None
        self.st0 = None
        self.out = None
        self.err = None

    def start(self):
        if os.path.exists(self.state):
            os.remove(self.state)
        os.makedirs(self.inbox, exist_ok=True)
        env = dict(os.environ)
        env["MRZ_GUI_HITMAP_DUMP"] = self.state
        env["MRZ_GUI_INBOX"] = self.inbox
        env.update(self.extra_env)
        self.out = open(self.stdout_path, "wb")
        self.err = open(self.stderr_path, "wb")
        self.proc = subprocess.Popen([EXE] + self.args, cwd=RUN, env=env, stdout=self.out, stderr=self.err)
        print(f"[{self.tag}] launched pid", self.proc.pid, flush=True)
        for _ in range(180):
            if self.proc.poll() is not None:
                raise AssertionError(f"[{self.tag}] app exited early rc={self.proc.returncode}")
            for h in wlib.top_windows(self.proc.pid):
                if wlib.win_text(h) == APP_TITLE:
                    self.hwnd = h
                    break
            if self.hwnd:
                break
            time.sleep(0.08)
        assert self.hwnd, f"[{self.tag}] main window not found"
        self.st0 = wlib.wait_state(self.state, lambda s: len(s["hits"]) > 5, timeout=15)
        wlib.u.SetWindowPos(self.hwnd, None, 40, 80, 0, 0, 0x0001 | 0x0004)
        time.sleep(0.35)
        release_modifiers()
        wlib.focus_window(self.hwnd)
        time.sleep(0.35)
        self.st0 = self.state_read()

    def state_read(self):
        return wlib.read_state(self.state)

    def wait(self, pred, timeout=8.0, desc=""):
        try:
            return wlib.wait_state(self.state, pred, timeout=timeout)
        except TimeoutError as e:
            st = self.state_read()
            raise AssertionError(
                f"[{self.tag}] wait {desc}: {e}; busy={st.get('busy')} phase={st.get('phase')} "
                f"files={len(st.get('files', []))} modal={(st.get('modal') or {}).get('title')} "
                f"logs={[l['msg'] for l in st['logs'][-5:]]}"
            ) from e

    def click_hit(self, hid, part="center", settle=0.2, st=None):
        st = st or self.state_read()
        x, y = wlib.hit_center_screen(self.hwnd, st, hid, part)
        wlib.click(x, y, settle=settle)
        return x, y

    def shot(self, name):
        wlib.screenshot(self.hwnd, os.path.join(SHOTS, name))
        errsz = os.path.getsize(self.stderr_path) if os.path.exists(self.stderr_path) else 0
        print("  shot", name, f"(stderr={errsz}B)", flush=True)

    def click_logical(self, lx, ly, settle=0.2):
        x, y = wlib.logical_to_screen(self.hwnd, self.state_read(), lx, ly)
        wlib.click(x, y, settle=settle)

    def stop(self):
        if self.proc is None or self.proc.poll() is not None:
            return
        try:
            wlib.u.PostMessageW(self.hwnd, 0x0010, 0, 0)
            rc = self.proc.wait(timeout=8)
        except Exception:
            self.proc.kill()
            rc = None
        if self.out:
            self.out.close()
            self.err.close()
        return rc

    def kill(self):
        if self.proc is not None and self.proc.poll() is None:
            self.proc.kill()
        for f in (self.out, self.err):
            if f:
                try:
                    f.close()
                except Exception:
                    pass


# ---------------------------------------------------------------- dialogs
def wait_dialog(ph, timeout=7.0):
    end = time.time() + timeout
    while time.time() < end:
        for h in wlib.top_windows(ph.proc.pid):
            if h != ph.hwnd and wlib.class_name(h) == "#32770" and wlib.u.IsWindowVisible(h):
                return h
        time.sleep(0.05)
    raise AssertionError("dialog did not appear")


def wait_dialog_gone(dlg, timeout=8.0):
    end = time.time() + timeout
    while time.time() < end:
        if not wlib.u.IsWindow(dlg) or not wlib.u.IsWindowVisible(dlg):
            return
        time.sleep(0.05)
    raise AssertionError("dialog did not close")


def visible_edits(dlg):
    out = []
    for k in wlib.child_windows(dlg):
        if wlib.class_name(k) == "Edit" and wlib.u.IsWindowVisible(k) and wlib.u.IsWindowEnabled(k):
            r = wlib.window_rect(k)
            out.append((k, r, wlib.get_text(k)))
    return out


def pick_filename_edit(dlg, prefer=None):
    edits = visible_edits(dlg)
    print(
        "  dialog edits:",
        [(wlib.u.GetDlgCtrlID(k), r, t[:60]) for k, r, t in edits],
        flush=True,
    )
    if prefer:
        for k, r, t in edits:
            if prefer in t:
                return k
    # Common item dialogs: filename edit has control id 1148 or 1001; else the
    # bottom-most wide edit (address bar is a toolbar, not an Edit).
    for cid in (1148, 1001):
        for k, r, t in edits:
            if wlib.u.GetDlgCtrlID(k) == cid and r[2] > 120:
                return k
    wide = [e for e in edits if e[1][2] > 160]
    if wide:
        return max(wide, key=lambda e: e[1][1])[0]
    if edits:
        return edits[0][0]
    raise AssertionError("no visible Edit in dialog")


def fill_dialog_text(dlg, text, prefer=None, enter=True, button_id=None, button_text=None):
    edit = pick_filename_edit(dlg, prefer)
    got = ""
    for attempt in range(3):
        ex, ey, ew, eh = wlib.window_rect(edit)
        wlib.click(ex + ew // 2, ey + eh // 2, settle=0.25)
        wlib.key_ctrl(0x41)
        time.sleep(0.08)
        wlib.type_text(text, per_char=0.02)
        time.sleep(0.35)
        got = wlib.get_text(edit)
        if got == text:
            break
        print(f"  dialog_fill retry {attempt}: want {text!r} got {got!r}", flush=True)
        time.sleep(0.3)
    print(f"  dialog_fill {'ok' if got == text else 'MISMATCH'}: {got!r}", flush=True)
    time.sleep(0.15)
    if enter:
        wlib.key_vk(0x0D)
    if button_id is not None:
        for k in wlib.child_windows(dlg):
            if wlib.class_name(k) == "Button" and wlib.u.GetDlgCtrlID(k) == button_id:
                bx, by, bw, bh = wlib.window_rect(k)
                wlib.click(bx + bw // 2, by + bh // 2, settle=0.3)
                break
    if button_text:
        for k in wlib.child_windows(dlg):
            if wlib.class_name(k) == "Button" and button_text in wlib.get_text(k):
                bx, by, bw, bh = wlib.window_rect(k)
                wlib.click(bx + bw // 2, by + bh // 2, settle=0.3)
                break


def dialog_open_paths(ph, paths, via=None):
    """Trigger a real open dialog (button hit or shortcut) and pick paths."""
    if via == "ctrl_o":
        wlib.key_ctrl(0x4F)
    elif via == "btn.pick_shot":
        ph.click_hit("btn.pick_shot", settle=0.3)
    elif via == "btn.pick_out":
        ph.click_hit("btn.pick_out", settle=0.3)
    elif via == "btn.add_folder":
        ph.click_hit("btn.add_folder", settle=0.3)
    else:
        ph.click_hit("btn.add_files", settle=0.3)
    dlg = wait_dialog(ph)
    time.sleep(0.55)
    if isinstance(paths, (list, tuple)):
        text = " ".join(f'"{p}"' for p in paths)
    else:
        text = str(paths)
    fill_dialog_text(dlg, text, enter=True)
    wait_dialog_gone(dlg)


def dialog_folder(ph, folder, via_shortcut=False):
    if via_shortcut:
        wlib.key_ctrl(0x4F)  # placeholder never used
    ph.click_hit("btn.add_folder", settle=0.35)
    dlg = wait_dialog(ph)
    time.sleep(0.55)
    edit = None
    for k in wlib.child_windows(dlg):
        if wlib.class_name(k) == "Edit" and wlib.u.GetDlgCtrlID(k) == 1152:
            edit = k
            break
    edits = visible_edits(dlg)
    if edit is None:
        wide = [e for e in edits if e[1][2] > 160]
        edit = max(wide, key=lambda e: e[1][1])[0] if wide else edits[0][0]
    ex, ey, ew, eh = wlib.window_rect(edit)
    wlib.click(ex + ew // 2, ey + eh // 2, settle=0.25)
    wlib.key_ctrl(0x41)
    time.sleep(0.08)
    wlib.type_text(folder, per_char=0.02)
    time.sleep(0.35)
    wlib.key_vk(0x0D)
    try:
        wait_dialog_gone(dlg, timeout=2.0)
    except AssertionError:
        for k in wlib.child_windows(dlg):
            if wlib.class_name(k) == "Button" and wlib.u.GetDlgCtrlID(k) == 1:
                bx, by, bw, bh = wlib.window_rect(k)
                wlib.click(bx + bw // 2, by + bh // 2, settle=0.3)
                break
        wait_dialog_gone(dlg, timeout=4.0)


def ensure_focus(ph):
    if wlib.u.GetForegroundWindow() != ph.hwnd:
        wlib.focus_window(ph.hwnd)
    time.sleep(0.2)


def ctrl_o_add(ph, paths):
    """Ctrl+O -> real open dialog; add paths in chunks of two so the file-name
    edit (MAX_PATH 260) never truncates the quoted multi-file list."""
    for i in range(0, len(paths), 2):
        chunk = paths[i : i + 2]
        dlg = None
        for attempt in range(3):
            ensure_focus(ph)
            wlib.key_ctrl(0x4F)
            try:
                dlg = wait_dialog(ph, timeout=3.5)
                break
            except AssertionError:
                print(f"  Ctrl+O dialog retry {attempt}", flush=True)
                time.sleep(0.3)
        if dlg is None:
            raise AssertionError("Ctrl+O did not open a dialog")
        time.sleep(0.55)
        fill_dialog_text(dlg, " ".join(f'"{p}"' for p in chunk), enter=True)
        wait_dialog_gone(dlg, timeout=6.0)
        time.sleep(0.25)


# ---------------------------------------------------------------- dwm/title
def dwm_dark_attr(hwnd):
    try:
        val = ctypes.c_int(0)
        hr = ctypes.windll.dwmapi.DwmGetWindowAttribute(
            wt.HWND(hwnd), wt.DWORD(20), ctypes.byref(val), wt.DWORD(4)
        )
        if hr == 0:
            return val.value
    except Exception as e:  # noqa: BLE001
        notes.append(f"DwmGetWindowAttribute unavailable: {e}")
    return None


def titlebar_brightness(hwnd):
    l, t, w, h = wlib.window_rect(hwnd)
    im = ImageGrab.grab(bbox=(l + 60, t + 8, l + w - 60, t + 34), all_screens=False).convert("L")
    px = list(im.get_flattened_data())
    return sum(px) / max(1, len(px))


def window_icon_handle(hwnd):
    big = wlib.u.SendMessageW(hwnd, 0x007F, 1, 0)  # WM_GETICON ICON_BIG
    small = wlib.u.SendMessageW(hwnd, 0x007F, 0, 0)  # ICON_SMALL
    return big, small


def exe_icon_count(exe):
    shell32 = ctypes.windll.shell32
    shell32.ExtractIconExW.argtypes = [wt.LPCWSTR, ctypes.c_int, ctypes.c_void_p, ctypes.c_void_p, wt.UINT]
    shell32.ExtractIconExW.restype = wt.UINT
    return shell32.ExtractIconExW(exe, -1, None, None, 0)



def type_into_field(ph, field, text):
    """Type digits into the inline numeric editor; verify via the hitmap dump
    and retry if a synthetic key was dropped."""
    for _ in range(4):
        st = ph.state_read()
        se = st.get("size_edit")
        if se and se[0] == field:
            cur = se[1]
            if cur == text:
                return st
            for _ in range(len(cur)):
                wlib.key_vk(0x08)
                time.sleep(0.05)
            time.sleep(0.1)
            wlib.type_text(text, per_char=0.07)
            try:
                return ph.wait(lambda s: s.get("size_edit") == [field, text], 2.5, f"{field} typed")
            except AssertionError:
                continue
        time.sleep(0.15)
    return ph.wait(lambda s: s.get("size_edit") == [field, text], 1.0, f"{field} typed final")


def commit_field(ph, field, pred, desc):
    wlib.key_vk(0x0D)
    st = ph.wait(lambda s: s.get("size_edit") is None and pred(s), 4, desc)
    return st


# ---------------------------------------------------------------- main
if not os.path.isfile(EXE):
    raise SystemExit(f"mrz-gui.exe not found: {EXE} (cargo build -p mrz-gui)")
if os.path.isfile(CFG):
    shutil.copyfile(CFG, BACKUP)
else:
    BACKUP = None

work = os.path.join(RUN, "work")
shutil.rmtree(work, ignore_errors=True)
os.makedirs(work, exist_ok=True)


def wcopy(src_rel, name):
    dst = os.path.join(work, *name.split("/"))
    os.makedirs(os.path.dirname(dst), exist_ok=True)
    shutil.copyfile(os.path.join(ROOT, "fixtures", src_rel), dst)
    return dst


novel_book = wcopy("epubs/ep01_basic_novel.epub", "novel_book.epub")
comic_copies = [wcopy("epubs/ep03_gallery_min_side.epub", f"c{i}.epub") for i in range(1, 5)]
folder_root = os.path.join(work, "folder_add")
os.makedirs(os.path.join(folder_root, "sub"), exist_ok=True)
folder_book = os.path.join(folder_root, "sub", "f1.epub")
shutil.copyfile(os.path.join(ROOT, "fixtures", "epubs", "ep04_mixed_rules.epub"), folder_book)
done_book = wcopy("epubs/ep03_gallery_min_side.epub", "d1.epub")
preview_book = wcopy("epubs/ep03_gallery_min_side.epub", "p1.epub")
handoff_book = wcopy("epubs/ep04_mixed_rules.epub", "handoff.epub")
mobi_book = wcopy("kf8/sample.mobi", "mobi_books/sample.mobi")
shot_ok = wcopy("calib/shot_ok_1072x1448.png", "shots/shot_ok.png")
shot_blank = wcopy("calib/shot_blank_1000x1400.png", "shots/shot_blank.png")

def build_big_epub(dst, n_pages):
    """Deterministic heavy gallery EPUB (v2.2 fast encoder needs a many-image
    book so the stop-button smoke window stays observable)."""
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


CALIBRE_REAL = os.environ.get("MRZ_CALIBRE") or shutil.which("ebook-convert") or r"C:\Program Files\Calibre2\ebook-convert.exe"
heavy_book = os.path.join(work, "heavy_stop.epub")
build_big_epub(heavy_book, 200)
CALIB_SAVE_BASE = os.path.join(work, "calib_test")

phase1 = Phase("p1")
empty_probe = os.path.join(RUN, "empty_probe")
os.makedirs(empty_probe, exist_ok=True)
# Phase 2 runs with MRZ_PROBE_ROOT pointing at an empty sandbox so tool
# detection finds neither Calibre nor PDFium (diagnostic hook, real machine
# untouched) -> exercises the CLI path load + missing-Calibre gate flow.
phase2 = Phase("p2", args=[mobi_book], extra_env={"MRZ_PROBE_ROOT": empty_probe})
rc1 = None
rc2 = None

try:
    # ============================================================ PHASE 1
    phase1.start()
    hwnd = phase1.hwnd
    proc = phase1.proc
    st0 = phase1.st0
    rect = wlib.window_rect(hwnd)
    client = wlib.client_rect(hwnd)
    print("rect", rect, "client", client, "dpi", wlib.u.GetDpiForWindow(hwnd), flush=True)
    check("p1_window_geometry", client[2:] == (1284, 944) and rect[2] >= 1284 and rect[3] >= 944, f"outer={rect} client={client}")
    check("p1_window_title", wlib.win_text(hwnd) == APP_TITLE, wlib.win_text(hwnd))
    check("p1_dpi_96", wlib.u.GetDpiForWindow(hwnd) == 96, wlib.u.GetDpiForWindow(hwnd))
    check("p1_exe_icon_resource", exe_icon_count(EXE) == 1, exe_icon_count(EXE))
    big, small = window_icon_handle(hwnd)
    check("p1_window_icon_handle", bool(big) or bool(small), f"big={big} small={small}")
    phase1.shot("01-light-window.png")

    # ---- T1 dark title bar ----
    light_b = titlebar_brightness(hwnd)
    light_attr = dwm_dark_attr(hwnd)
    base_cfg = dict(st0["config"])
    phase1.click_hit("btn.theme", settle=0.35)
    phase1.wait(lambda s: s["theme"] == "dark", 4, "dark theme")
    time.sleep(0.55)
    phase1.shot("02-dark-window.png")
    dark_b = titlebar_brightness(hwnd)
    dark_attr = dwm_dark_attr(hwnd)
    print(f"  titlebar brightness light={light_b:.1f} dark={dark_b:.1f} dwm_attr light={light_attr} dark={dark_attr}", flush=True)
    check("p1_dark_titlebar_applied", (dark_attr == 1 if dark_attr is not None else True) and dark_b + 15 < light_b,
          f"brightness {light_b:.1f}->{dark_b:.1f}, attr {light_attr}->{dark_attr}")
    st = phase1.state_read()
    check("p1_theme_not_in_config", st["config"] == base_cfg, "theme toggle must not write config")
    phase1.click_hit("btn.theme", settle=0.35)
    phase1.wait(lambda s: s["theme"] == "light", 4, "light theme")
    time.sleep(0.45)
    phase1.shot("03-light-again.png")

    # ---- T2 novel panel ----
    phase1.click_hit("mode.novel", settle=0.35)
    st = phase1.wait(lambda s: s["module"] == "novel" and wlib.hit(s, "nv.input.w") and wlib.hit(s, "btn.gen_test"), 5, "novel panel")
    time.sleep(0.25)
    for hid in ["nv.input.w", "nv.input.h", "nv.input.col", "nv.slider", "btn.gen_test", "btn.pick_shot", "rot.toggle"]:
        check(f"p1_novel_hit_{hid.replace('.', '_')}", wlib.hit(st, hid) is not None)
    check("p1_novel_hides_render", wlib.hit(st, "render.quality") is None and wlib.hit(st, "out.mode.same") is not None)
    phase1.shot("04-novel-panel.png")

    # inline screen width 1072 -> column 1300 shows warning
    phase1.click_hit("nv.input.w", settle=0.25)
    phase1.wait(lambda s: s["size_edit"] == ["nv_w", ""], 3, "nv_w focus")
    type_into_field(phase1, "nv_w", "1072")
    st = commit_field(phase1, "nv_w", lambda s: s["config"]["nv_w"] == 1072, "nv_w committed")
    time.sleep(0.25)
    phase1.shot("05-novel-col-warning.png")
    check("p1_novel_width_enter", st["config"]["nv_w"] == 1072, st["config"]["nv_w"])
    check("p1_novel_col_wider_kept", st["config"]["nv_col"] == 1300, st["config"]["nv_col"])

    # column input 960
    phase1.click_hit("nv.input.col", settle=0.25)
    phase1.wait(lambda s: s["size_edit"] == ["nv_col", ""], 3, "nv_col focus")
    type_into_field(phase1, "nv_col", "960")
    st = commit_field(phase1, "nv_col", lambda s: s["config"]["nv_col"] == 960, "nv_col committed")
    check("p1_novel_col_enter", st["config"]["nv_col"] == 960, st["config"]["nv_col"])

    # slider click moves column
    phase1.click_hit("nv.slider", settle=0.35)
    st = phase1.wait(lambda s: s["config"]["nv_col"] != 960, 4, "novel slider click")
    col_after_slider = st["config"]["nv_col"]
    check("p1_novel_slider_click", 200 <= col_after_slider <= 1072 and col_after_slider != 960, col_after_slider)

    # calibration test page (real save dialog)
    phase1.click_hit("btn.gen_test", settle=0.35)
    dlg = wait_dialog(phase1)
    time.sleep(0.6)
    fill_dialog_text(dlg, CALIB_SAVE_BASE, prefer="屏幕标定测试", enter=True)
    wait_dialog_gone(dlg, timeout=3.0)
    st = phase1.wait(lambda s: (s.get("modal") or {}).get("kind") == "info" and "标定测试页已生成" in s["modal"]["title"], 8, "calib modal")
    time.sleep(0.35)
    phase1.shot("06-calib-generated-modal.png")
    check("p1_gen_test_modal", "标定测试页已生成" in st["modal"]["title"], st["modal"]["title"])
    calib_file = CALIB_SAVE_BASE + ".epub"
    check("p1_calib_epub_written", os.path.isfile(calib_file) and os.path.getsize(calib_file) > 200, os.path.getsize(calib_file) if os.path.isfile(calib_file) else "missing")
    phase1.click_hit("modal.action.0", settle=0.3)
    st = phase1.wait(lambda s: s["modal"] is None, 4, "calib modal closed")

    # screenshot recognition success (real open dialog)
    st = phase1.state_read()
    phase1.click_hit("btn.pick_shot", settle=0.35)
    dlg = wait_dialog(phase1)
    time.sleep(0.6)
    fill_dialog_text(dlg, shot_ok, enter=True)
    wait_dialog_gone(dlg, timeout=4.0)
    st = phase1.wait(
        lambda s: s["config"]["nv_w"] == 1072 and s["config"]["nv_h"] == 1448 and s["config"]["nv_col"] == 952 and s.get("calib_result"),
        8, "shot recognition filled",
    )
    time.sleep(0.4)
    phase1.shot("07-calib-recognized.png")
    check("p1_shot_fills_config", (st["config"]["nv_w"], st["config"]["nv_h"], st["config"]["nv_col"]) == (1072, 1448, 952),
          (st["config"]["nv_w"], st["config"]["nv_h"], st["config"]["nv_col"]))
    check("p1_shot_result_box", "已识别：屏幕 1072×1448，版心 952 px" in st["calib_result"]["head"], st["calib_result"])
    check("p1_shot_toast_ok", any(t["message"] == "已识别并填入：1072×1448，版心 952" and t["level"] == "ok" for t in st["toasts"]),
          [t["message"] for t in st["toasts"]])
    check("p1_shot_no_modal", st["modal"] is None)

    # screenshot recognition failure (blank)
    before_cfg = (st["config"]["nv_w"], st["config"]["nv_h"], st["config"]["nv_col"])
    phase1.click_hit("btn.pick_shot", settle=0.35)
    dlg = wait_dialog(phase1)
    time.sleep(0.6)
    fill_dialog_text(dlg, shot_blank, enter=True)
    wait_dialog_gone(dlg, timeout=4.0)
    st = phase1.wait(lambda s: (s.get("modal") or {}).get("kind") == "info" and s["modal"]["title"] == "没能识别这张截图", 6, "shot failure modal")
    time.sleep(0.3)
    phase1.shot("08-calib-failed-modal.png")
    check("p1_shot_failure_modal", st["modal"]["title"] == "没能识别这张截图" and "找不到黑色横条" in st["modal"]["body"][0], st["modal"]["body"][:2])
    check("p1_shot_failure_keeps_cfg", (st["config"]["nv_w"], st["config"]["nv_h"], st["config"]["nv_col"]) == before_cfg)
    phase1.click_hit("modal.action.0", settle=0.3)
    phase1.wait(lambda s: s["modal"] is None, 4, "shot failure modal closed")

    # novel rotation routing
    st = phase1.state_read()
    if not st["config"]["nv_rot_on"]:
        phase1.click_hit("rot.toggle", settle=0.25)
        st = phase1.wait(lambda s: s["config"]["nv_rot_on"] is True, 3, "nv rot on")
    base_rot = st["config"]["nv_rot"]
    phase1.click_hit("rot.toggle", settle=0.25)
    st = phase1.wait(lambda s: s["config"]["nv_rot_on"] is False, 3, "nv rot off")
    time.sleep(0.15)
    check("p1_novel_rot_dir_disabled", (wlib.hit(st, "rot.dir.cw") or {}).get("enabled") is False, (wlib.hit(st, "rot.dir.cw") or {}).get("enabled"))
    phase1.click_hit("rot.dir.cw", settle=0.25)
    st = phase1.state_read()
    check("p1_novel_rot_dir_ignored_when_off", st["config"]["nv_rot"] == base_rot, st["config"]["nv_rot"])
    phase1.click_hit("rot.toggle", settle=0.25)
    phase1.wait(lambda s: s["config"]["nv_rot_on"] is True, 3, "nv rot on again")
    target_rot = 1 if base_rot == 2 else 2
    phase1.click_hit("rot.dir.cw", settle=0.25)
    st = phase1.wait(lambda s: s["config"]["nv_rot"] == 1, 3, "nv rot cw")
    check("p1_novel_rot_routes_nv_rot", st["config"]["nv_rot"] == 1, st["config"]["nv_rot"])
    if target_rot != 1:
        phase1.click_hit("rot.dir.ccw", settle=0.25)
        st = phase1.wait(lambda s: s["config"]["nv_rot"] == 2, 3, "nv rot ccw")
        check("p1_novel_rot_ccw", st["config"]["nv_rot"] == 2, st["config"]["nv_rot"])

    # ---- T3 back to comic, manual 600x800, shortcuts add files/folder ----
    phase1.click_hit("mode.comic", settle=0.35)
    st = phase1.wait(lambda s: s["module"] == "comic" and wlib.hit(s, "out.mode.same") and not wlib.hit(s, "nv.input.w"), 5, "comic panel")
    phase1.click_hit("target.mode.manual", settle=0.3)
    st = phase1.wait(lambda s: s["config"]["mode"] == "manual" and wlib.hit(s, "input.width"), 4, "manual mode")
    phase1.click_hit("input.width", settle=0.25)
    phase1.wait(lambda s: s["size_edit"] == ["width", ""], 3, "width focus")
    type_into_field(phase1, "width", "600")
    commit_field(phase1, "width", lambda s: s["config"]["width"] == 600, "width 600")
    phase1.click_hit("input.height", settle=0.25)
    phase1.wait(lambda s: s["size_edit"] == ["height", ""], 3, "height focus")
    type_into_field(phase1, "height", "800")
    st = commit_field(phase1, "height", lambda s: s["config"]["height"] == 800, "height 800")
    check("p1_manual_size_set", (st["config"]["width"], st["config"]["height"]) == (600, 800))

    # Ctrl+Shift+O folder dialog (recursive add)
    ensure_focus(phase1)
    wlib.key_down(0x11)
    wlib.key_down(0x10)
    try:
        time.sleep(0.08)
        wlib._vk(0x4F)
    finally:
        wlib.key_up(0x10)
        wlib.key_up(0x11)
    dlg = wait_dialog(phase1)
    time.sleep(0.55)
    edits = visible_edits(dlg)
    print("  folder dialog edits:", [(wlib.u.GetDlgCtrlID(k), r, t[:40]) for k, r, t in edits], flush=True)
    edit = next((k for k, r, t in edits if wlib.u.GetDlgCtrlID(k) == 1152), None)
    if edit is None:
        wide = [e for e in edits if e[1][2] > 160]
        edit = max(wide, key=lambda e: e[1][1])[0] if wide else edits[0][0]
    ex, ey, ew, eh = wlib.window_rect(edit)
    wlib.click(ex + ew // 2, ey + eh // 2, settle=0.25)
    wlib.key_ctrl(0x41)
    wlib.type_text(folder_root, per_char=0.02)
    time.sleep(0.35)
    wlib.key_vk(0x0D)
    try:
        wait_dialog_gone(dlg, timeout=2.0)
    except AssertionError:
        for k in wlib.child_windows(dlg):
            if wlib.class_name(k) == "Button" and wlib.u.GetDlgCtrlID(k) == 1:
                bx, by, bw, bh = wlib.window_rect(k)
                wlib.click(bx + bw // 2, by + bh // 2, settle=0.3)
                break
        wait_dialog_gone(dlg, timeout=4.0)
    st = phase1.wait(lambda s: len(s["files"]) == 1 and os.path.basename(s["files"][0]) == "f1.epub" and not s["scanning"], 12, "ctrl+shift+o folder added")
    check("p1_ctrl_shift_o_adds_nested", len(st["files"]) == 1 and os.path.basename(st["files"][0]) == "f1.epub", st["files"])
    check("p1_folder_last_dir", os.path.normcase(os.path.normpath(st["config"]["last_dir"])) == os.path.normcase(os.path.normpath(folder_root)), st["config"]["last_dir"])

    # Ctrl+O adds 4 comic copies (two dialogs of two paths each)
    ctrl_o_add(phase1, comic_copies)
    st = phase1.wait(lambda s: len(s["files"]) == 5 and not s["scanning"] and len(s["infos"]) == 5, 20, "ctrl+o added 4 copies")
    check("p1_ctrl_o_adds_files", len(st["files"]) == 5, len(st["files"]))
    time.sleep(0.35)
    phase1.shot("09-five-books.png")

    # ---- T4 clear confirmation modal (cancel / ok) & toast ----
    phase1.click_hit("btn.clear", settle=0.3)
    st = phase1.wait(lambda s: (s.get("modal") or {}).get("kind") == "confirm_clear", 4, "clear confirm modal")
    time.sleep(0.3)
    phase1.shot("10-clear-confirm-modal.png")
    check("p1_clear_modal_title", st["modal"]["title"] == "清空列表？" and [a["label"] for a in st["modal"]["actions"]] == ["取消", "清空"], st["modal"])
    check("p1_clear_modal_hits_inside", all(wlib.hit(st, f"modal.action.{i}") for i in (0, 1)))
    phase1.click_hit("modal.action.0", settle=0.3)
    st = phase1.wait(lambda s: s["modal"] is None, 4, "clear modal cancelled")
    check("p1_clear_cancel_keeps_files", len(st["files"]) == 5, len(st["files"]))
    phase1.click_hit("btn.clear", settle=0.3)
    phase1.wait(lambda s: (s.get("modal") or {}).get("kind") == "confirm_clear", 4, "clear confirm reopen")
    phase1.click_hit("modal.action.1", settle=0.35)
    st = phase1.wait(lambda s: s["modal"] is None and len(s["files"]) == 0 and wlib.hit(s, "empty.add_files"), 6, "cleared")
    time.sleep(0.3)
    phase1.shot("11-cleared-toast.png")
    check("p1_clear_ok_empties_list", len(st["files"]) == 0 and wlib.hit(st, "empty.add_files") is not None)
    check("p1_clear_ok_toast", any(t["message"] == "列表已清空" and t["level"] == "info" for t in st["toasts"]), [t["message"] for t in st["toasts"]])
    check("p1_clear_disk_intact", all(os.path.isfile(p) for p in comic_copies + [folder_book]))

    # re-add 4 copies + a 200-page synthetic gallery for inplace / stop
    # (v2.2 encoder is fast, so the stop window needs a heavier book)
    ctrl_o_add(phase1, comic_copies + [heavy_book])
    st = phase1.wait(lambda s: len(s["files"]) == 5 and not s["scanning"] and len(s["infos"]) == 5, 20, "re-added 4 copies + heavy")
    time.sleep(0.3)

    # ---- T5 output modes + inplace confirm + run progress + stop ----
    phase1.click_hit("out.mode.inplace", settle=0.3)
    st = phase1.wait(lambda s: s["config"]["out_mode"] == "inplace", 4, "out mode inplace")
    time.sleep(0.25)
    check("p1_inplace_disables_overwrite", (wlib.hit(st, "out.overwrite") or {}).get("enabled") is False)
    phase1.shot("12-inplace-panel.png")
    phase1.click_hit("btn.apply", settle=0.35)
    st = phase1.wait(lambda s: (s.get("modal") or {}).get("kind") == "confirm_inplace", 4, "inplace confirm modal")
    time.sleep(0.3)
    phase1.shot("13-inplace-confirm-modal.png")
    check("p1_inplace_modal", st["modal"]["title"] == "原地覆盖源文件？" and [a["label"] for a in st["modal"]["actions"]] == ["取消", "确认覆盖"], st["modal"])
    phase1.click_hit("modal.action.0", settle=0.3)
    st = phase1.wait(lambda s: s["modal"] is None, 4, "inplace cancelled")
    check("p1_inplace_cancel_no_run", st["busy"] is False and st["last_done"] is None)

    # confirm -> observe running progress + stop
    phase1.click_hit("btn.apply", settle=0.35)
    phase1.wait(lambda s: (s.get("modal") or {}).get("kind") == "confirm_inplace", 4, "inplace confirm reopen")
    phase1.click_hit("modal.action.1", settle=0.25)
    st = phase1.wait(lambda s: s["modal"] is None and s["busy"] and s["phase"] == "run" and wlib.hit(s, "btn.stop"), 6, "running apply")
    time.sleep(0.35)
    phase1.shot("14-running-progress.png")
    check("p1_running_footer_progress", st["footer"]["busy"] is True and st["footer"]["running"] is True and st["footer"]["frac"] is not None,
          st["footer"])
    check("p1_running_apply_buttons_disabled", (wlib.hit(st, "btn.apply") or {}).get("enabled") is False and (wlib.hit(st, "btn.preview") or {}).get("enabled") is False)
    # stop while running
    phase1.click_hit("btn.stop", settle=0.15)
    st = phase1.state_read()
    check("p1_stop_sets_footer_stopping", st["footer"]["text"] == "正在停止…" or st["stopping"] is True or st["busy"] is False,
          (st.get("stopping"), st["footer"]))
    st = phase1.wait(lambda s: not s["busy"] and not s["scanning"], 90, "stopped and idle")
    time.sleep(0.35)
    phase1.shot("15-stopped-toast.png")
    check("p1_stop_toast_or_done", any(t["level"] == "warn" and t["message"].startswith("已停止：") for t in st["toasts"])
          or any("已停止。" in l["msg"] for l in st["logs"]),
          ([t["message"] for t in st["toasts"]], [l["msg"] for l in st["logs"][-6:]]))
    check("p1_stop_btn_hidden", wlib.hit(st, "btn.stop") is None)
    check("p1_inplace_source_files_still_exist", all(os.path.isfile(p) for p in comic_copies + [heavy_book]))

    # back to same mode
    phase1.click_hit("out.mode.same", settle=0.3)
    st = phase1.wait(lambda s: s["config"]["out_mode"] == "same", 4, "out same")
    time.sleep(0.2)
    check("p1_same_enables_overwrite", (wlib.hit(st, "out.overwrite") or {}).get("enabled") is True)

    # ---- T6 clear, add single book, apply completes -> open_out + toast + footer ----
    phase1.click_hit("btn.clear", settle=0.3)
    phase1.wait(lambda s: (s.get("modal") or {}).get("kind") == "confirm_clear", 4, "clear before same apply")
    phase1.click_hit("modal.action.1", settle=0.35)
    phase1.wait(lambda s: s["modal"] is None and len(s["files"]) == 0, 6, "cleared again")
    ensure_focus(phase1)
    wlib.key_ctrl(0x4F)
    dlg = wait_dialog(phase1)
    time.sleep(0.55)
    fill_dialog_text(dlg, done_book, enter=True)
    wait_dialog_gone(dlg, timeout=5.0)
    phase1.wait(lambda s: len(s["files"]) == 1 and not s["scanning"] and len(s["infos"]) == 1, 12, "done_book scanned")
    phase1.click_hit("btn.apply", settle=0.3)
    # v2.2 fast encoder: tiny book may finish before the first poll.
    st = phase1.wait(lambda s: (s["busy"] and s["phase"] == "run")
                     or (not s["busy"] and s["last_done"] is not None and s["last_done"]["done"] >= 1), 5, "same apply started or done")
    st = phase1.wait(lambda s: not s["busy"] and s["last_done"] and s["last_done"]["done"] >= 1 and wlib.hit(s, "btn.open_out"), 90, "same apply done")
    time.sleep(0.4)
    phase1.shot("16-done-footer-toast.png")
    done = st["last_done"]
    check("p1_apply_done_counts", done["done"] == 1 and done["skipped"] == 0 and done["failed"] == 0 and done["stopped"] is False, done)
    check("p1_apply_done_footer", st["footer"]["text"] == "完成：成功 1 · 跳过 0 · 失败 0", st["footer"]["text"])
    check("p1_apply_done_toast", any(t["message"] == "处理完成：成功 1 个，跳过 0 个" and t["level"] == "ok" for t in st["toasts"]), [t["message"] for t in st["toasts"]])
    out_file = os.path.join(work, "d1_800高.epub")
    check("p1_apply_output_file", os.path.isfile(out_file) and os.path.getsize(out_file) > 500, out_file)
    check("p1_apply_open_out_button", wlib.hit(st, "btn.open_out") is not None)

    # ---- T7 env modal via Ctrl+, ; tool picker writes config; auto clears; redetect; Esc ----
    ensure_focus(phase1)
    wlib.key_ctrl(0xBC)  # Ctrl+, (VK_OEM_COMMA)
    st = phase1.wait(lambda s: (s.get("modal") or {}).get("kind") == "env", 4, "env modal via Ctrl+,")
    time.sleep(0.35)
    phase1.shot("17-env-modal.png")
    check("p1_env_ctrl_comma_shortcut", st["modal"]["title"] == "外部工具", st["modal"]["title"])
    check("p1_env_row_buttons", wlib.hit(st, "env.pick.calibre") is not None and wlib.hit(st, "env.pick.pdf") is None and wlib.hit(st, "env.pick.ffmpeg") is None)
    # pick Calibre (real exe dialog; ffmpeg removed in v2.2)
    phase1.click_hit("env.pick.calibre", settle=0.3)
    dlg = wait_dialog(phase1)
    time.sleep(0.55)
    fill_dialog_text(dlg, CALIBRE_REAL, enter=True)
    wait_dialog_gone(dlg, timeout=5.0)
    st = phase1.wait(lambda s: os.path.normcase(os.path.normpath(s["config"].get("calibre", "") or ".")) == os.path.normcase(os.path.normpath(CALIBRE_REAL))
                     and (s.get("modal") or {}).get("kind") == "env" and wlib.hit(s, "env.auto.calibre") is not None, 6, "calibre override written")
    time.sleep(0.35)
    phase1.shot("18-env-calibre-set.png")
    check("p1_tool_pick_writes_cfg", st["config"]["calibre"] == CALIBRE_REAL, st["config"]["calibre"])
    check("p1_tool_pick_reopens_modal_with_auto", wlib.hit(st, "env.auto.calibre") is not None)
    check("p1_tool_pick_toast", any(t["message"] == "已更新 Calibre 路径" and t["level"] == "info" for t in st["toasts"]), [t["message"] for t in st["toasts"]])
    with open(CFG, "r", encoding="utf-8") as f:
        disk_cfg = json.load(f)
    check("p1_tool_pick_persisted_config_json", disk_cfg.get("calibre") == CALIBRE_REAL, disk_cfg.get("calibre"))
    check("p1_tool_row_shows_path", st["modal"]["env_rows"][0]["path"] == CALIBRE_REAL, st["modal"]["env_rows"][0])
    # clear override with 自动
    phase1.click_hit("env.auto.calibre", settle=0.35)
    st = phase1.wait(lambda s: (s["config"].get("calibre") or "") == "" and (s.get("modal") or {}).get("kind") == "env"
                     and wlib.hit(s, "env.auto.calibre") is None, 5, "calibre override cleared")
    time.sleep(0.3)
    phase1.shot("19-env-calibre-auto.png")
    check("p1_tool_auto_clears", wlib.hit(st, "env.auto.calibre") is None and (s_cfg_cal := st["config"]["calibre"]) == "", s_cfg_cal)
    check("p1_tool_auto_toast", any(t["message"] == "已恢复 Calibre 自动检测" for t in st["toasts"]), [t["message"] for t in st["toasts"]])
    with open(CFG, "r", encoding="utf-8") as f:
        disk_cfg = json.load(f)
    check("p1_tool_auto_persisted", (disk_cfg.get("calibre") or "") == "", disk_cfg.get("calibre"))
    # redetect action reopens modal + toast
    phase1.click_hit("modal.action.1", settle=0.35)
    st = phase1.wait(lambda s: (s.get("modal") or {}).get("kind") == "env" and any(t["message"] == "已重新检测外部工具" for t in s["toasts"]), 5, "redetect reopened modal")
    phase1.click_hit("modal.action.0", settle=0.3)
    st = phase1.wait(lambda s: s["modal"] is None, 4, "env modal closed")
    # Esc closes env modal
    phase1.click_hit("btn.env", settle=0.3)
    phase1.wait(lambda s: (s.get("modal") or {}).get("kind") == "env", 4, "env modal via pill")
    wlib.key_vk(0x1B)
    st = phase1.wait(lambda s: s["modal"] is None, 4, "env modal closed by Esc")
    check("p1_env_esc_closes", st["modal"] is None)

    # ---- T8 F5 preview + Ctrl+Enter apply shortcuts ----
    ensure_focus(phase1)
    wlib.key_ctrl(0x4F)
    dlg = wait_dialog(phase1)
    time.sleep(0.55)
    fill_dialog_text(dlg, preview_book, enter=True)
    wait_dialog_gone(dlg, timeout=5.0)
    phase1.wait(lambda s: len(s["files"]) == 2 and not s["scanning"] and len(s["infos"]) == 2, 15, "preview book added")
    ensure_focus(phase1)
    wlib.key_vk(0x74)  # F5
    st = phase1.wait(lambda s: s["last_done"] is not None and s["last_apply"] is False and not s["busy"], 20, "F5 preview done")
    time.sleep(0.35)
    check("p1_f5_preview_shortcut", st["last_done"]["done"] == 2 and st["last_done"]["failed"] == 0, st["last_done"])
    check("p1_f5_preview_writes_nothing", not os.path.isfile(os.path.join(work, "p1_800高.epub")))
    check("p1_f5_preview_footer", st["footer"]["text"].startswith("完成："), st["footer"]["text"])
    # Ctrl+Enter real apply
    ensure_focus(phase1)
    wlib.key_ctrl(0x0D)
    st = phase1.wait(lambda s: (s["busy"] and s["phase"] == "run")
                     or (not s["busy"] and s["last_done"] is not None and s["last_apply"] is True and s["last_done"]["done"] >= 1), 5, "ctrl+enter started or done")
    st = phase1.wait(lambda s: not s["busy"] and s["last_done"] is not None and s["last_apply"] is True and s["last_done"]["done"] >= 1, 90, "ctrl+enter done")
    time.sleep(0.3)
    # d1 already has its output file: overwrite on -> both processed, off -> d1 skipped.
    ow = bool(st["config"].get("overwrite"))
    want_done, want_skip = (2, 0) if ow else (1, 1)
    check("p1_ctrl_enter_apply", st["last_done"]["done"] == want_done and st["last_done"]["skipped"] == want_skip and st["last_apply"] is True,
          (st["last_done"], f"overwrite={ow}"))
    check("p1_ctrl_enter_output_files", os.path.isfile(os.path.join(work, "p1_800高.epub")) and os.path.isfile(out_file))

    # ---- T9 single instance handoff while p1 running ----
    before_files = list(st["files"])
    before_windows = [h for h in wlib.top_windows() if wlib.win_text(h) == APP_TITLE]
    env2 = dict(os.environ)
    env2["MRZ_GUI_INBOX"] = phase1.inbox
    t0 = time.time()
    r2 = subprocess.run([EXE, handoff_book], cwd=RUN, env=env2, capture_output=True, timeout=12)
    dt2 = time.time() - t0
    print(f"  second launch rc={r2.returncode} in {dt2:.2f}s", flush=True)
    check("p1_second_launch_exits_0", r2.returncode == 0 and dt2 < 8.0, (r2.returncode, round(dt2, 2)))
    after_windows = [h for h in wlib.top_windows() if wlib.win_text(h) == APP_TITLE]
    check("p1_single_instance_no_second_window", len(after_windows) == len(before_windows) == 1, (len(before_windows), len(after_windows)))
    st = phase1.wait(lambda s: len(s["files"]) == 3 and not s["scanning"] and len(s["infos"]) == 3, 15, "handoff book added")
    time.sleep(0.3)
    phase1.shot("20-handoff-added.png")
    check("p1_handoff_adds_book", any(os.path.basename(f) == "handoff.epub" for f in st["files"]), st["files"])
    check("p1_handoff_log", any("收到另一实例打开请求：1 个路径" in l["msg"] for l in st["logs"]), [l["msg"] for l in st["logs"][-8:]])
    check("p1_inbox_consumed", not [f for f in os.listdir(phase1.inbox) if f.endswith(".req")], os.listdir(phase1.inbox))
    # empty second launch = wake only
    files_before_wake = list(st["files"])
    t0 = time.time()
    r3 = subprocess.run([EXE], cwd=RUN, env=env2, capture_output=True, timeout=12)
    check("p1_second_empty_launch_exits_0", r3.returncode == 0 and time.time() - t0 < 8.0, r3.returncode)
    st = phase1.wait(lambda s: any("收到另一实例的唤醒请求" in l["msg"] for l in s["logs"]), 5, "empty wake log")
    time.sleep(0.25)
    check("p1_empty_wake_no_file_change", st["files"] == files_before_wake, st["files"])

    # ---- T10 close phase 1 ----
    wlib.u.PostMessageW(phase1.hwnd, 0x0010, 0, 0)
    rc1 = phase1.proc.wait(timeout=8)
    err1 = open(phase1.stderr_path, "rb").read()
    check("p1_clean_exit_rc0", rc1 == 0, rc1)
    check("p1_no_stderr", err1 == b"", err1[:200])
    phase1.out.close(); phase1.err.close()
    phase1.proc = None
    time.sleep(0.4)

    # ============================================================ PHASE 2 (CLI path + Calibre gate)
    phase2.start()
    hwnd = phase2.hwnd
    proc = phase2.proc
    st = phase2.wait(lambda s: len(s["files"]) == 1 and os.path.basename(s["files"][0]) == "sample.mobi" and not s["scanning"] and len(s["infos"]) == 1, 12, "cli path mobi loaded")
    time.sleep(0.3)
    phase2.shot("21-cli-path-mobi.png")
    check("p2_cli_path_opened_mobi", len(st["files"]) == 1 and os.path.basename(st["files"][0]) == "sample.mobi", st["files"])
    check("p2_cli_path_last_dir", os.path.normcase(os.path.normpath(st["config"]["last_dir"])) == os.path.normcase(os.path.normpath(os.path.dirname(mobi_book))), st["config"]["last_dir"])
    check("p2_missing_calibre_log", any("但本机没找到 Calibre" in l["msg"] for l in st["logs"]), [l["msg"] for l in st["logs"][-6:]])
    check("p2_missing_calibre_toast", any(t["level"] == "warn" and t["message"] == "列表里有 1 个 MOBI / AZW3，但本机未安装 Calibre" for t in st["toasts"]), [t["message"] for t in st["toasts"]])

    # env modal shows missing Calibre row + download action; close with 关闭
    phase2.click_hit("btn.env", settle=0.3)
    st = phase2.wait(lambda s: (s.get("modal") or {}).get("kind") == "env", 4, "env modal missing calibre")
    time.sleep(0.3)
    phase2.shot("22-env-missing-calibre.png")
    rows = st["modal"]["env_rows"]
    check("p2_env_calibre_missing_row", rows[0]["ok"] is False and rows[0]["path"] == "未找到 · MOBI / AZW3 无法处理", rows[0])
    check("p2_env_download_action_present", [a["label"] for a in st["modal"]["actions"]] == ["关闭", "重新检测", "打开 Calibre 下载页"], st["modal"]["actions"])
    phase2.click_hit("modal.action.0", settle=0.3)
    phase2.wait(lambda s: s["modal"] is None, 4, "env modal closed")

    # apply -> Calibre gate modal; cancel then skip
    phase2.click_hit("btn.apply", settle=0.35)
    st = phase2.wait(lambda s: (s.get("modal") or {}).get("kind") == "calibre", 4, "calibre gate modal")
    time.sleep(0.35)
    phase2.shot("23-calibre-gate-modal.png")
    check("p2_calibre_gate_modal", st["modal"]["title"] == "处理 MOBI / AZW3 需要 Calibre" and
          [a["label"] for a in st["modal"]["actions"]] == ["取消", "打开下载页", "跳过这些文件，先处理其他"], st["modal"])
    check("p2_calibre_gate_body_count", "列表里有 1 个 MOBI / AZW3 文件" in st["modal"]["body"][0], st["modal"]["body"][:1])
    phase2.click_hit("modal.action.0", settle=0.3)
    st = phase2.wait(lambda s: s["modal"] is None, 4, "calibre gate cancelled")
    check("p2_calibre_cancel_no_run", st["busy"] is False and st["last_done"] is None)

    phase2.click_hit("btn.apply", settle=0.35)
    phase2.wait(lambda s: (s.get("modal") or {}).get("kind") == "calibre", 4, "calibre gate reopen")
    phase2.click_hit("modal.action.2", settle=0.25)
    st = phase2.wait(lambda s: not s["busy"] and s["last_done"] is not None, 15, "calibre skip done")
    time.sleep(0.4)
    phase2.shot("24-calibre-skip-done.png")
    check("p2_calibre_skip_counts", (st["last_done"]["done"], st["last_done"]["skipped"], st["last_done"]["failed"], st["last_done"]["stopped"]) == (0, 1, 0, False), st["last_done"])
    check("p2_calibre_skip_footer", st["footer"]["text"] == "完成：成功 0 · 跳过 1 · 失败 0", st["footer"]["text"])
    check("p2_calibre_skip_toast", any(t["message"] == "处理完成：成功 0 个，跳过 1 个" and t["level"] == "ok" for t in st["toasts"]), [t["message"] for t in st["toasts"]])
    check("p2_calibre_skip_log", any("需要 Calibre，已跳过" in l["msg"] for l in st["logs"]), [l["msg"] for l in st["logs"][-6:]])

    wlib.u.PostMessageW(phase2.hwnd, 0x0010, 0, 0)
    rc2 = phase2.proc.wait(timeout=8)
    err2 = open(phase2.stderr_path, "rb").read()
    check("p2_clean_exit_rc0", rc2 == 0, rc2)
    check("p2_no_stderr", err2 == b"", err2[:200])
    phase2.out.close(); phase2.err.close()
    phase2.proc = None

    print("SUMMARY:", sum(1 for _, ok, _ in checks if ok), "passed,", sum(1 for _, ok, _ in checks if not ok), "failed", flush=True)
finally:
    release_modifiers()
    phase1.kill()
    phase2.kill()
    if BACKUP is not None:
        shutil.copyfile(BACKUP, CFG)
    elif os.path.isfile(CFG):
        os.remove(CFG)
    with open(os.path.join(RUN, "smoke_results.json"), "w", encoding="utf-8") as f:
        json.dump(
            {"checks": [{"name": n, "ok": ok, "detail": str(d)} for n, ok, d in checks], "notes": notes},
            f, ensure_ascii=False, indent=2,
        )
    print("config restored; checks recorded:", len(checks), flush=True)
