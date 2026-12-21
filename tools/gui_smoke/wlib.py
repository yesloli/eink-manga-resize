"""Win32 helpers for the mrz-gui visible-window smoke test (Python 3.14, ctypes)."""
import ctypes
import ctypes.wintypes as wt
import json
import os
import time

try:
    ctypes.windll.shcore.SetProcessDpiAwareness(2)
except Exception:
    try:
        ctypes.windll.user32.SetProcessDPIAware()
    except Exception:
        pass

u = ctypes.WinDLL("user32", use_last_error=True)
LRESULT = ctypes.c_ssize_t

u.GetForegroundWindow.restype = wt.HWND
u.GetWindowThreadProcessId.argtypes = [wt.HWND, ctypes.POINTER(wt.DWORD)]
u.IsWindowVisible.argtypes = [wt.HWND]
u.IsWindow.argtypes = [wt.HWND]
u.GetWindowTextW.argtypes = [wt.HWND, wt.LPWSTR, ctypes.c_int]
u.GetClassNameW.argtypes = [wt.HWND, wt.LPWSTR, ctypes.c_int]
u.GetWindowRect.argtypes = [wt.HWND, ctypes.POINTER(wt.RECT)]
u.GetClientRect.argtypes = [wt.HWND, ctypes.POINTER(wt.RECT)]
u.ClientToScreen.argtypes = [wt.HWND, ctypes.POINTER(wt.POINT)]
u.ScreenToClient.argtypes = [wt.HWND, ctypes.POINTER(wt.POINT)]
u.SendMessageW.argtypes = [wt.HWND, wt.UINT, wt.WPARAM, ctypes.c_ssize_t]
u.SendMessageW.restype = LRESULT
u.PostMessageW.argtypes = [wt.HWND, wt.UINT, wt.WPARAM, ctypes.c_ssize_t]
u.PostMessageW.restype = wt.BOOL
u.ShowWindow.argtypes = [wt.HWND, ctypes.c_int]
u.SetForegroundWindow.argtypes = [wt.HWND]
u.BringWindowToTop.argtypes = [wt.HWND]
u.GetDpiForWindow.argtypes = [wt.HWND]
u.GetDpiForWindow.restype = wt.UINT
u.SetCursorPos.argtypes = [ctypes.c_int, ctypes.c_int]
u.GetCursorPos.argtypes = [ctypes.POINTER(wt.POINT)]
u.GetWindow.argtypes = [wt.HWND, wt.UINT]
u.GetWindow.restype = wt.HWND
u.GetParent.argtypes = [wt.HWND]
u.GetParent.restype = wt.HWND
u.GetDlgCtrlID.argtypes = [wt.HWND]
u.GetDlgCtrlID.restype = ctypes.c_int
u.IsWindowEnabled.argtypes = [wt.HWND]
u.GetSystemMetrics.argtypes = [ctypes.c_int]
u.MapVirtualKeyW.argtypes = [wt.UINT, wt.UINT]
u.MapVirtualKeyW.restype = wt.UINT
u.SetWindowPos.argtypes = [wt.HWND, wt.HWND, ctypes.c_int, ctypes.c_int, ctypes.c_int, ctypes.c_int, wt.UINT]
u.SetWindowTextW.argtypes = [wt.HWND, wt.LPCWSTR]
u.SetWindowTextW.restype = wt.BOOL
u.IsWindow.argtypes = [wt.HWND]
u.IsWindow.restype = wt.BOOL
u.GetWindowLongW.argtypes = [wt.HWND, ctypes.c_int]
u.GetWindowLongW.restype = wt.LONG

ENUMPROC = ctypes.WINFUNCTYPE(wt.BOOL, wt.HWND, wt.LPARAM)
u.EnumWindows.argtypes = [ENUMPROC, wt.LPARAM]
u.EnumChildWindows.argtypes = [wt.HWND, ENUMPROC, wt.LPARAM]


def win_text(hwnd):
    buf = ctypes.create_unicode_buffer(512)
    u.GetWindowTextW(hwnd, buf, 512)
    return buf.value


def class_name(hwnd):
    buf = ctypes.create_unicode_buffer(256)
    u.GetClassNameW(hwnd, buf, 256)
    return buf.value


def get_text(hwnd, maxlen=2048):
    """WM_GETTEXT works across processes (unlike GetWindowText on controls)."""
    buf = ctypes.create_unicode_buffer(maxlen)
    u.SendMessageW(hwnd, 0x000D, maxlen, ctypes.cast(buf, ctypes.c_void_p).value)
    return buf.value


def window_rect(hwnd):
    r = wt.RECT()
    u.GetWindowRect(hwnd, ctypes.byref(r))
    return (r.left, r.top, r.right - r.left, r.bottom - r.top)


def client_rect(hwnd):
    r = wt.RECT()
    u.GetClientRect(hwnd, ctypes.byref(r))
    return (r.left, r.top, r.right, r.bottom)


def client_origin(hwnd):
    p = wt.POINT(0, 0)
    u.ClientToScreen(hwnd, ctypes.byref(p))
    return (p.x, p.y)


def pid_of(hwnd):
    pid = wt.DWORD()
    u.GetWindowThreadProcessId(hwnd, ctypes.byref(pid))
    return pid.value


def top_windows(pid=None, visible_only=True):
    out = []

    def cb(hwnd, _):
        if visible_only and not u.IsWindowVisible(hwnd):
            return True
        p = pid_of(hwnd)
        if pid is None or p == pid:
            out.append(hwnd)
        return True

    u.EnumWindows(ENUMPROC(cb), 0)
    return out


def child_windows(parent):
    out = []

    def cb(hwnd, _):
        out.append(hwnd)
        return True

    u.EnumChildWindows(parent, ENUMPROC(cb), 0)
    return out


def describe(hwnd):
    l, t, w, h = window_rect(hwnd)
    return {
        "hwnd": int(hwnd),
        "class": class_name(hwnd),
        "title": win_text(hwnd),
        "pid": pid_of(hwnd),
        "rect": [l, t, w, h],
        "ctrl_id": u.GetDlgCtrlID(hwnd),
        "enabled": bool(u.IsWindowEnabled(hwnd)),
        "visible": bool(u.IsWindowVisible(hwnd)),
    }


# ---------------------------------------------------------------- input
class MOUSEINPUT(ctypes.Structure):
    _fields_ = [
        ("dx", wt.LONG), ("dy", wt.LONG), ("mouseData", wt.DWORD),
        ("dwFlags", wt.DWORD), ("time", wt.DWORD), ("dwExtraInfo", ctypes.c_void_p),
    ]


class KEYBDINPUT(ctypes.Structure):
    _fields_ = [
        ("wVk", wt.WORD), ("wScan", wt.WORD), ("dwFlags", wt.DWORD),
        ("time", wt.DWORD), ("dwExtraInfo", ctypes.c_void_p),
    ]


class HARDWAREINPUT(ctypes.Structure):
    _fields_ = [("uMsg", wt.DWORD), ("wParamL", wt.WORD), ("wParamH", wt.WORD)]


class _INPUTUNION(ctypes.Union):
    _fields_ = [("mi", MOUSEINPUT), ("ki", KEYBDINPUT), ("hi", HARDWAREINPUT)]


class INPUT(ctypes.Structure):
    _anonymous_ = ("u",)
    _fields_ = [("type", wt.DWORD), ("u", _INPUTUNION)]


u.SendInput.argtypes = [wt.UINT, ctypes.POINTER(INPUT), ctypes.c_int]
u.SendInput.restype = wt.UINT

SW = u.GetSystemMetrics(0)
SH = u.GetSystemMetrics(1)

MOVE = 0x0001
LEFTDOWN = 0x0002
LEFTUP = 0x0004
ABSOLUTE = 0x8000
KEYEVENTF_UNICODE = 0x0004
KEYEVENTF_KEYUP = 0x0002


def _send(inp):
    r = u.SendInput(1, ctypes.byref(inp), ctypes.sizeof(INPUT))
    if r != 1:
        raise OSError(f"SendInput failed: {ctypes.get_last_error()}")


def mouse_move(x, y):
    nx = int(round(x * 65535 / (SW - 1)))
    ny = int(round(y * 65535 / (SH - 1)))
    inp = INPUT(type=0, mi=MOUSEINPUT(dx=nx, dy=ny, mouseData=0, dwFlags=MOVE | ABSOLUTE, time=0, dwExtraInfo=None))
    _send(inp)


def mouse_down():
    _send(INPUT(type=0, mi=MOUSEINPUT(dx=0, dy=0, mouseData=0, dwFlags=LEFTDOWN, time=0, dwExtraInfo=None)))


def mouse_up():
    _send(INPUT(type=0, mi=MOUSEINPUT(dx=0, dy=0, mouseData=0, dwFlags=LEFTUP, time=0, dwExtraInfo=None)))


def click(x, y, settle=0.12, hover_before=0.06):
    mouse_move(x, y)
    time.sleep(hover_before)
    mouse_down()
    time.sleep(0.05)
    mouse_up()
    time.sleep(settle)


def drag(x1, y1, x2, y2, steps=12, step_delay=0.03):
    mouse_move(x1, y1)
    time.sleep(0.08)
    mouse_down()
    time.sleep(0.07)
    for i in range(1, steps + 1):
        x = x1 + (x2 - x1) * i / steps
        y = y1 + (y2 - y1) * i / steps
        mouse_move(int(round(x)), int(round(y)))
        time.sleep(step_delay)
    time.sleep(0.08)
    mouse_up()


def _vk(vk):
    scan = u.MapVirtualKeyW(vk, 0)
    _send(INPUT(type=1, ki=KEYBDINPUT(wVk=vk, wScan=scan, dwFlags=0, time=0, dwExtraInfo=None)))
    time.sleep(0.03)
    _send(INPUT(type=1, ki=KEYBDINPUT(wVk=vk, wScan=scan, dwFlags=KEYEVENTF_KEYUP, time=0, dwExtraInfo=None)))


def key_down(vk):
    scan = u.MapVirtualKeyW(vk, 0)
    _send(INPUT(type=1, ki=KEYBDINPUT(wVk=vk, wScan=scan, dwFlags=0, time=0, dwExtraInfo=None)))
    time.sleep(0.03)


def key_up(vk):
    scan = u.MapVirtualKeyW(vk, 0)
    _send(INPUT(type=1, ki=KEYBDINPUT(wVk=vk, wScan=scan, dwFlags=KEYEVENTF_KEYUP, time=0, dwExtraInfo=None)))
    time.sleep(0.03)


def key_vk(vk, settle=0.1):
    _vk(vk)
    time.sleep(settle)


def key_ctrl(vk):
    """Ctrl+<vk> chord."""
    scan_c = u.MapVirtualKeyW(0x11, 0)
    scan = u.MapVirtualKeyW(vk, 0)
    _send(INPUT(type=1, ki=KEYBDINPUT(wVk=0x11, wScan=scan_c, dwFlags=0, time=0, dwExtraInfo=None)))
    time.sleep(0.03)
    _send(INPUT(type=1, ki=KEYBDINPUT(wVk=vk, wScan=scan, dwFlags=0, time=0, dwExtraInfo=None)))
    time.sleep(0.03)
    _send(INPUT(type=1, ki=KEYBDINPUT(wVk=vk, wScan=scan, dwFlags=KEYEVENTF_KEYUP, time=0, dwExtraInfo=None)))
    _send(INPUT(type=1, ki=KEYBDINPUT(wVk=0x11, wScan=scan_c, dwFlags=KEYEVENTF_KEYUP, time=0, dwExtraInfo=None)))
    time.sleep(0.1)


def type_text(text, per_char=0.05):
    for ch in text:
        _send(INPUT(type=1, ki=KEYBDINPUT(wVk=0, wScan=ord(ch), dwFlags=KEYEVENTF_UNICODE, time=0, dwExtraInfo=None)))
        time.sleep(0.02)
        _send(INPUT(type=1, ki=KEYBDINPUT(wVk=0, wScan=ord(ch), dwFlags=KEYEVENTF_UNICODE | KEYEVENTF_KEYUP, time=0, dwExtraInfo=None)))
        time.sleep(per_char)


# ---------------------------------------------------------------- state
def read_state(path, tries=50, delay=0.05, pred=None):
    last_err = None
    for _ in range(tries):
        try:
            with open(path, "r", encoding="utf-8") as f:
                st = json.load(f)
            if pred is None or pred(st):
                return st
        except Exception as e:  # noqa: BLE001
            last_err = e
        time.sleep(delay)
    raise TimeoutError(f"state not ready at {path}: {last_err}")


def wait_state(path, pred, timeout=8.0, interval=0.04):
    end = time.time() + timeout
    last = None
    while time.time() < end:
        try:
            with open(path, "r", encoding="utf-8") as f:
                st = json.load(f)
            last = st
            if pred(st):
                return st
        except Exception:
            pass
        time.sleep(interval)
    raise TimeoutError(f"state condition not met; last hits={[h['id'] for h in (last or {}).get('hits', [])][:20]}")


def hit(st, hid):
    for h in st["hits"]:
        if h["id"] == hid:
            return h
    return None


def logical_to_screen(hwnd, st, lx, ly):
    phys = client_rect(hwnd)
    s = st["screen"]
    sx = phys[2] / s["w"]
    sy = phys[3] / s["h"]
    ox, oy = client_origin(hwnd)
    return (int(round(ox + lx * sx)), int(round(oy + ly * sy)))


def hit_center_screen(hwnd, st, hid, part="center"):
    h = hit(st, hid)
    if h is None:
        raise KeyError(f"hit {hid} not present; have {[x['id'] for x in st['hits']]}")
    lx = h["x"] + h["w"] * (0.25 if part == "left" else 0.75 if part == "right" else 0.5)
    ly = h["y"] + h["h"] * 0.5
    return logical_to_screen(hwnd, st, lx, ly)


def screenshot(hwnd, path):
    from PIL import ImageGrab
    l, t, w, h = window_rect(hwnd)
    im = ImageGrab.grab(bbox=(l, t, l + w, t + h), all_screens=False)
    im.save(path)
    return im


def focus_window(hwnd):
    u.ShowWindow(hwnd, 9)  # SW_RESTORE
    u.SetForegroundWindow(hwnd)
    u.BringWindowToTop(hwnd)
    time.sleep(0.2)
