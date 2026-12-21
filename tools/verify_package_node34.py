#!/usr/bin/env python3
"""Node 34: verify the packaged single-file EXEs under isolated user dirs.

Everything runs against copies in `dist/mrz-portable-win64-<version>/`:
  * isolated APPDATA / LOCALAPPDATA / USERPROFILE / TEMP + minimal PATH
    (no real config, no repo directory, no ffmpeg/Calibre on PATH);
  * no visible window: the GUI is launched with the QA hook `MRZ_GUI_HIDDEN=1`
    (+ `MRZ_GUI_HITMAP_DUMP`), never shown, and killed after the state is read;
  * no dialogs, no screenshots, no registry, no browser.

Checks
  1. manifest/artifacts/zip hashes intact
  2. PE subsystem (GUI = 2, CLI = 3), import table (no Python/.NET/WebView2,
     no VCRUNTIME140 thanks to `+crt-static`), no build-machine path strings
  3. `mrz-gui.exe --selftest` isolated: 6 passed / 0 failed, nothing written
  4. `mrz-cli.exe --selftest` isolated: pdf: true, extracts the embedded PDFium
     DLL byte-identically to the vendored copy
  5. `mrz-cli.exe` scan/apply: synthetic EPUB (native scaling, --no-ffmpeg
     --no-calibre) and synthetic PDF (embedded PDFium only)
  6. `mrz-gui.exe` copied alone to an empty folder, hidden: loads an EPUB + a
     PDF (embedded PDFium extracted on first PDF use), no visible window,
     nothing written next to the EXE
  7. measurements: cold start (headless selftest / hidden window first frame /
     --version spawn), peak working set, CLI timings
  8. isolated directory audit (what the apps actually wrote)

Writes `reports/package-node34-run.json`; prints a short summary; exit code 0
only when every check passes.
"""

from __future__ import annotations

import argparse
import ctypes
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time
import zipfile
from ctypes import wintypes
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent
VENDOR_DLL = REPO / "vendor" / "pdfium" / "pdfium.dll"
PDFIUM_VERSION = "156.0.8076"
MUTEX_NAME = "Local\\MangaResizeRust.Gui.SingleInstance"
GUI_TITLE = "墨水屏阅读器点对点适配"

now = time.strftime("%Y-%m-%d %H:%M:%S")


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def sha256_bytes(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


# ----------------------------------------------------------------- ctypes bits
k32 = ctypes.WinDLL("kernel32", use_last_error=True)

kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
user32 = ctypes.WinDLL("user32", use_last_error=True)


class PMC(ctypes.Structure):
    _fields_ = [
        ("cb", wintypes.DWORD),
        ("PageFaultCount", wintypes.DWORD),
        ("PeakWorkingSetSize", ctypes.c_size_t),
        ("WorkingSetSize", ctypes.c_size_t),
        ("QuotaPeakPagedPoolUsage", ctypes.c_size_t),
        ("QuotaPagedPoolUsage", ctypes.c_size_t),
        ("QuotaPeakNonPagedPoolUsage", ctypes.c_size_t),
        ("QuotaNonPagedPoolUsage", ctypes.c_size_t),
        ("PagefileUsage", ctypes.c_size_t),
        ("PeakPagefileUsage", ctypes.c_size_t),
    ]


k32.OpenProcess.argtypes = [wintypes.DWORD, wintypes.BOOL, wintypes.DWORD]
k32.OpenProcess.restype = wintypes.HANDLE
k32.CloseHandle.argtypes = [wintypes.HANDLE]
k32.CloseHandle.restype = wintypes.BOOL
k32.K32GetProcessMemoryInfo.argtypes = [wintypes.HANDLE, ctypes.POINTER(PMC), wintypes.DWORD]
k32.K32GetProcessMemoryInfo.restype = wintypes.BOOL
kernel32.OpenMutexW.argtypes = [wintypes.DWORD, wintypes.BOOL, wintypes.LPCWSTR]
kernel32.OpenMutexW.restype = wintypes.HANDLE
kernel32.CloseHandle.argtypes = [wintypes.HANDLE]
kernel32.CloseHandle.restype = wintypes.BOOL


def mem_info(pid: int) -> dict | None:
    h = k32.OpenProcess(0x0410, False, pid)  # QUERY_INFORMATION | VM_READ
    if not h:
        return None
    try:
        pmc = PMC()
        pmc.cb = ctypes.sizeof(PMC)
        if not k32.K32GetProcessMemoryInfo(h, ctypes.byref(pmc), pmc.cb):
            return None
        return {
            "working_set_mb": round(pmc.WorkingSetSize / 1048576, 1),
            "peak_working_set_mb": round(pmc.PeakWorkingSetSize / 1048576, 1),
            "private_mb": round(pmc.PagefileUsage / 1048576, 1),
        }
    finally:
        k32.CloseHandle(h)


def mutex_held() -> bool:
    """True when another mrz-gui instance already holds the session mutex."""
    h = kernel32.OpenMutexW(0x00100000, False, MUTEX_NAME)
    if h:
        kernel32.CloseHandle(h)
        return True
    return False


user32.EnumWindows.argtypes = [ctypes.c_void_p, wintypes.LPARAM]
user32.EnumWindows.restype = wintypes.BOOL
user32.GetWindowThreadProcessId.argtypes = [wintypes.HWND, ctypes.POINTER(wintypes.DWORD)]
user32.IsWindowVisible.argtypes = [wintypes.HWND]
user32.IsWindowVisible.restype = wintypes.BOOL
user32.GetClassNameW.argtypes = [wintypes.HWND, wintypes.LPWSTR, ctypes.c_int]
user32.GetWindowTextW.argtypes = [wintypes.HWND, wintypes.LPWSTR, ctypes.c_int]
user32.GetWindowLongW.argtypes = [wintypes.HWND, ctypes.c_int]
user32.GetWindowLongW.restype = ctypes.c_long
user32.GetWindowRect.argtypes = [wintypes.HWND, ctypes.c_void_p]


def windows_for_pid(pid: int) -> list[dict]:
    found: list[dict] = []
    proc = ctypes.WINFUNCTYPE(wintypes.BOOL, wintypes.HWND, wintypes.LPARAM)

    def cb(hwnd, _lparam):
        owner = wintypes.DWORD()
        user32.GetWindowThreadProcessId(hwnd, ctypes.byref(owner))
        if owner.value == pid:
            cls = ctypes.create_unicode_buffer(128)
            txt = ctypes.create_unicode_buffer(256)
            user32.GetClassNameW(hwnd, cls, 128)
            user32.GetWindowTextW(hwnd, txt, 256)
            rect = wintypes.RECT()
            user32.GetWindowRect(hwnd, ctypes.byref(rect))
            ex = int(user32.GetWindowLongW(hwnd, -20)) & 0xFFFFFFFF
            visible = bool(user32.IsWindowVisible(hwnd))
            # User-visible top-level window: WS_VISIBLE and not a tool window
            # (winit's 16x16 "Winit Thread Event Target" helper is
            # WS_EX_TOOLWINDOW, never shown on screen or in the taskbar).
            onscreen = visible and not (ex & 0x00000080)
            found.append(
                {
                    "hwnd": int(hwnd),
                    "visible": visible,
                    "onscreen": onscreen,
                    "ex_style": hex(ex),
                    "class": cls.value,
                    "title": txt.value,
                    "rect": [rect.left, rect.top, rect.right - rect.left, rect.bottom - rect.top],
                }
            )
        return True

    user32.EnumWindows(proc(cb), 0)
    return found


# ------------------------------------------------------------------- PE bits
def pe_subsystem(path: Path) -> int:
    with open(path, "rb") as f:
        head = f.read(1024)
        if head[:2] != b"MZ":
            raise ValueError("not a PE (no MZ)")
        pe_off = int.from_bytes(head[0x3C:0x40], "little")
        f.seek(pe_off)
        pe = f.read(24 + 70)
    if pe[:4] != b"PE\0\0":
        raise ValueError("not a PE (no PE signature)")
    opt_size = int.from_bytes(pe[20:22], "little")
    if opt_size < 70:
        raise ValueError("optional header too small")
    return int.from_bytes(pe[24 + 68 : 24 + 70], "little")


def dumpbin_path() -> Path | None:
    env = os.environ.get("MSVC_DUMPBIN")
    if env and Path(env).is_file():
        return Path(env)
    roots = [
        Path(r"C:\Program Files (x86)\Microsoft Visual Studio"),
        Path(r"C:\Program Files\Microsoft Visual Studio"),
    ]
    for root in roots:
        if not root.is_dir():
            continue
        for dumpbin in sorted(root.glob("*/BuildTools/VC/Tools/MSVC/*/bin/Hostx64/x64/dumpbin.exe"), reverse=True):
            return dumpbin
        for dumpbin in sorted(root.glob("*/*/VC/Tools/MSVC/*/bin/Hostx64/x64/dumpbin.exe"), reverse=True):
            return dumpbin
    return None


def pe_imports(exe: Path) -> list[str]:
    db = dumpbin_path()
    if not db:
        raise RuntimeError("dumpbin.exe not found (set MSVC_DUMPBIN)")
    out = subprocess.run(
        [str(db), "/nologo", "/dependents", str(exe)], capture_output=True, timeout=60
    ).stdout.decode("gbk", "replace")
    dlls: list[str] = []
    in_deps = False
    for line in out.splitlines():
        text = line.strip()
        if text.lower().startswith("image has the following dependencies"):
            in_deps = True
            continue
        if not in_deps:
            continue
        low = text.lower()
        if low.startswith("summary") or low.startswith("dump of file"):
            break
        if not text:
            continue  # blank line right after the header / between rows
        m = re.fullmatch(r"([A-Za-z0-9_.\-]+\.dll)", text, re.I)
        if m:
            dlls.append(m.group(1))
        elif dlls:
            break
    return dlls


FORBIDDEN_IMPORT_TOKENS = (
    "python",
    "webview",
    "mscoree",
    "hostfxr",
    "hostpolicy",
    "coreclr",
    "clr.dll",
    "vcruntime",
    "msvcp",
    "ucrtbase",
)


# ---------------------------------------------------------------- isolation
class Iso:
    """Isolated user dirs + minimal PATH for one verification scenario."""

    def __init__(self, root: Path, tag: str):
        self.root = root / tag
        self.appdata = self.root / "AppData" / "Roaming"
        self.localappdata = self.root / "AppData" / "Local"
        self.home = self.root / "Home"
        self.tmp = self.root / "Tmp"
        self.work = self.root / "Work"
        self.inbox = self.root / "Inbox"
        for d in (self.appdata, self.localappdata, self.home, self.tmp, self.work, self.inbox):
            d.mkdir(parents=True, exist_ok=True)

    def env(self, **extra: str) -> dict[str, str]:
        env = dict(os.environ)
        env["APPDATA"] = str(self.appdata)
        env["LOCALAPPDATA"] = str(self.localappdata)
        env["USERPROFILE"] = str(self.home)
        env["HOME"] = str(self.home)
        env["TEMP"] = str(self.tmp)
        env["TMP"] = str(self.tmp)
        env["MRZ_GUI_INBOX"] = str(self.inbox)
        env["PATH"] = r"C:\Windows\System32;C:\Windows"
        for k in (
            "MRZ_PROBE_ROOT",
            "MRZ_PDFIUM_PATH",
            "MRZ_GUI_HITMAP_DUMP",
            "MRZ_GUI_HIDDEN",
            "RUSTFLAGS",
        ):
            env.pop(k, None)
        env.update(extra)
        return env

    def pdfium_cache(self) -> Path:
        return self.localappdata / "MangaResize" / "runtime" / "pdfium" / PDFIUM_VERSION / "pdfium.dll"

    def tree(self) -> list[dict]:
        rows = []
        for p in sorted(self.root.rglob("*")):
            if p.is_file():
                rows.append(
                    {
                        "rel": p.relative_to(self.root).as_posix(),
                        "size": p.stat().st_size,
                    }
                )
        return rows


def run(cmd: list[str], env: dict[str, str], cwd: Path, timeout: float = 120.0) -> subprocess.CompletedProcess:
    return subprocess.run(cmd, env=env, cwd=str(cwd), capture_output=True, timeout=timeout)


def dec(b: bytes) -> str:
    return b.decode("utf-8", "replace")


def wait_dump(path: Path, pred, timeout: float) -> tuple[dict, float]:
    started = time.perf_counter()
    last_err = ""
    while time.perf_counter() - started < timeout:
        if path.exists():
            try:
                data = json.loads(path.read_text(encoding="utf-8"))
                if pred(data):
                    return data, (time.perf_counter() - started) * 1000.0
            except (OSError, json.JSONDecodeError) as exc:
                last_err = str(exc)
        time.sleep(0.005)
    raise TimeoutError(f"dump {path.name} not ready in {timeout}s (last error: {last_err})")


# ------------------------------------------------------------------ checks
class Checks:
    def __init__(self) -> None:
        self.rows: list[dict] = []

    def add(self, name: str, ok: bool, detail: object = "") -> bool:
        self.rows.append({"name": name, "ok": bool(ok), "detail": detail})
        print(f"  [{'PASS' if ok else 'FAIL'}] {name} — {detail}", flush=True)
        return bool(ok)

    @property
    def failed(self) -> list[dict]:
        return [r for r in self.rows if not r["ok"]]


def main() -> int:
    ap = argparse.ArgumentParser(description="Verify packaged mrz-gui / mrz-cli (node 34)")
    ap.add_argument("--exe-dir", default=None, help="packaged folder (default: from dist manifest)")
    ap.add_argument("--out", default=str(REPO / "reports" / "package-node34-run.json"))
    ap.add_argument("--keep", action="store_true", help="keep the temp isolation root (never deleted anyway)")
    args = ap.parse_args()

    manifest_path = REPO / "dist" / "package-node34-manifest.json"
    if not manifest_path.is_file():
        raise SystemExit(f"missing {manifest_path}; run tools/package_release.py first")
    manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    version = manifest["version"]
    pkg = Path(args.exe_dir) if args.exe_dir else Path(manifest["folder"])
    gui = pkg / "mrz-gui.exe"
    cli = pkg / "mrz-cli.exe"
    for p in (gui, cli):
        if not p.is_file():
            raise SystemExit(f"missing packaged exe: {p}")

    if mutex_held():
        raise SystemExit("another mrz-gui instance is running (session mutex held); close it first")

    root = Path(tempfile.mkdtemp(prefix="mrz_pkg_verify_node34_", dir=tempfile.gettempdir()))
    checks = Checks()
    raw: dict = {"temp_root": str(root)}
    measurements: dict = {}
    vendor_sha = sha256_file(VENDOR_DLL)
    vendor_size = VENDOR_DLL.stat().st_size

    # ---------------------------------------------------------- 1. artifacts
    print("[1] artifacts / manifest / zip", flush=True)
    bad_artifacts = []
    for a in manifest["artifacts"]:
        p = pkg / a["name"]
        if not p.is_file() or p.stat().st_size != a["size"] or sha256_file(p) != a["sha256"]:
            bad_artifacts.append(a["name"])
    checks.add("manifest_artifacts_intact", not bad_artifacts, f"{len(manifest['artifacts'])} files, bad={bad_artifacts}")
    zip_path = Path(manifest["zip"]["path"])
    zip_ok = zip_path.is_file() and zip_path.stat().st_size == manifest["zip"]["size"] and sha256_file(zip_path) == manifest["zip"]["sha256"]
    checks.add("zip_hash_matches_manifest", zip_ok, f"{zip_path.name} {manifest['zip']['size']:,} B sha256 {manifest['zip']['sha256'][:16]}…")
    zip_names = []
    if zip_path.is_file():
        with zipfile.ZipFile(zip_path) as zf:
            zip_names = zf.namelist()
            bad_crc = zf.testzip()
        checks.add(
            "zip_contents_complete",
            bad_crc is None and f"{pkg.name}/mrz-gui.exe" in zip_names and len(zip_names) == manifest["zip"]["entries"],
            f"{len(zip_names)} entries, testzip={bad_crc}",
        )
    raw["zip_entries"] = zip_names
    raw["packaged_files"] = [
        {"name": p.relative_to(pkg).as_posix(), "size": p.stat().st_size} for p in sorted(pkg.rglob("*")) if p.is_file()
    ]
    pkg_has_dll = any(p.name.lower() == "pdfium.dll" for p in pkg.rglob("*"))
    checks.add("package_has_no_loose_pdfium_dll", not pkg_has_dll, "PDFium only inside the EXEs (+licenses text)")

    # --------------------------------------------- 2. PE subsystem / imports
    print("[2] PE subsystem / import table / build-path strings", flush=True)
    sub_gui = pe_subsystem(gui)
    sub_cli = pe_subsystem(cli)
    checks.add("pe_subsystem_gui_windowed", sub_gui == 2, f"mrz-gui.exe subsystem={sub_gui} (expect 2 WINDOWS_GUI)")
    checks.add("pe_subsystem_cli_console", sub_cli == 3, f"mrz-cli.exe subsystem={sub_cli} (expect 3 WINDOWS_CUI)")
    imports = {"mrz-gui.exe": pe_imports(gui), "mrz-cli.exe": pe_imports(cli)}
    raw["imports"] = imports
    for exe_name, dlls in imports.items():
        offending = [d for d in dlls if any(tok in d.lower() for tok in FORBIDDEN_IMPORT_TOKENS)]
        checks.add(f"imports_no_external_runtime::{exe_name}", bool(dlls) and not offending, f"{len(dlls)} DLLs, forbidden={offending}")
        print(f"      {exe_name} imports: {', '.join(dlls)}", flush=True)
    needle_texts = [
        "vendor\\\\pdfium",
        "vendor/pdfium",
        "MangaResizeRust\\\\target",
    ]
    needles = []
    for t in needle_texts:
        needles.append((t + " [utf8]", t.encode("utf-8")))
        needles.append((t + " [utf16]", t.encode("utf-16-le")))
    build_path_hits = {}
    for exe in (gui, cli):
        data = exe.read_bytes()
        hits = [label for label, nd in needles if nd in data]
        build_path_hits[exe.name] = hits
    raw["build_path_hits"] = build_path_hits
    checks.add(
        "exe_no_build_machine_path",
        all(not v for v in build_path_hits.values()),
        f"searched build dir/vendor paths in both EXEs: {build_path_hits}",
    )
    raw["exe_sizes"] = {"mrz-gui.exe": gui.stat().st_size, "mrz-cli.exe": cli.stat().st_size}
    raw["exe_sha256"] = {"mrz-gui.exe": sha256_file(gui), "mrz-cli.exe": sha256_file(cli)}

    # ------------------------------------------------- 3. GUI headless selftest
    print("[3] mrz-gui.exe --selftest (isolated dirs, minimal PATH)", flush=True)
    iso = Iso(root, "gui_selftest")
    r = run([str(gui), "--selftest"], iso.env(), iso.work)
    out = dec(r.stdout)
    err = dec(r.stderr)
    raw["gui_selftest"] = {"returncode": r.returncode, "stdout": out, "stderr": err}
    checks.add("selftest_gui_exit_zero", r.returncode == 0 and not err.strip(), f"exit={r.returncode} stderr={err.strip()[:80]!r}")
    checks.add(
        "selftest_gui_all_checks_pass",
        "result: 6 passed, 0 failed" in out and out.count("[PASS]") == 6,
        "6/6 PASS in output" if "result: 6 passed, 0 failed" in out else out[-200:],
    )
    gui_tree = [t for t in iso.tree() if t["rel"].startswith(("AppData/", "Home/", "Tmp/", "Inbox/"))]
    checks.add("selftest_gui_writes_nothing_to_user_dirs", not gui_tree, f"isolated user dirs: {gui_tree}")
    raw["iso_gui_selftest_tree"] = iso.tree()

    # ------------------------------------------------- 4. CLI selftest + PDFium
    print("[4] mrz-cli.exe --selftest (isolated, embedded PDFium extraction)", flush=True)
    iso = Iso(root, "cli_selftest")
    report = iso.work / "selftest.txt"
    r = run([str(cli), "--selftest", str(report)], iso.env(), iso.work)
    out = dec(r.stdout)
    report_text = report.read_text(encoding="utf-8") if report.is_file() else ""
    raw["cli_selftest"] = {"returncode": r.returncode, "stdout": out, "stderr": dec(r.stderr), "report": report_text}
    checks.add("selftest_cli_exit_zero", r.returncode == 0, f"exit={r.returncode}")
    checks.add(
        "selftest_cli_pdf_true",
        bool(re.search(r"^\s*pdf: true\s*$", report_text, re.M)) and "result: 5 passed, 0 failed" in report_text,
        "env pdf: true, 5 passed / 0 failed" if "result: 5 passed, 0 failed" in report_text else report_text[-200:],
    )
    cache = iso.pdfium_cache()
    cache_ok = cache.is_file() and cache.stat().st_size == vendor_size and sha256_file(cache) == vendor_sha
    cache_siblings = sorted(p.name for p in cache.parent.iterdir()) if cache.parent.is_dir() else []
    checks.add("selftest_cli_extracts_embedded_pdfium", cache_ok, f"{cache.relative_to(iso.root).as_posix()} {cache.stat().st_size if cache.is_file() else 0:,} B sha256 {sha256_file(cache)[:16] if cache.is_file() else '-'}…")
    checks.add("pdfium_cache_clean", cache_siblings == ["pdfium.dll"], f"cache dir siblings={cache_siblings}")
    raw["iso_cli_selftest_tree"] = iso.tree()

    # ------------------------------------------------------ 5. CLI scan/apply
    print("[5] mrz-cli.exe scan/apply: synthetic EPUB (native) and PDF (embedded PDFium)", flush=True)
    iso = Iso(root, "cli_books")
    epub = iso.work / "book.epub"
    shutil.copyfile(REPO / "fixtures" / "epubs" / "ep03_gallery_min_side.epub", epub)
    epub_sha_in = sha256_file(epub)
    r = run([str(cli), "scan", "--module", "comic", "--screen", "1440x1920", "book.epub"], iso.env(), iso.work)
    scan_doc = json.loads(dec(r.stdout)) if r.returncode == 0 else {}
    info0 = (scan_doc.get("files") or [{}])[0].get("info", {}) if scan_doc else {}
    raw["cli_scan_epub"] = {"returncode": r.returncode, "doc": scan_doc, "stderr": dec(r.stderr)}
    checks.add(
        "cli_scan_epub_ok",
        r.returncode == 0 and scan_doc.get("ok") is True and scan_doc.get("count") == 1 and info0.get("err") == "" and info0.get("n_img", 0) > 0,
        f"exit={r.returncode} ok={scan_doc.get('ok')} n_img={info0.get('n_img')} verdict={info0.get('verdict')}",
    )
    r = run(
        [
            str(cli), "apply", "--module", "comic", "--screen", "1440x1920",
            "--out-mode", "custom", "--out-dir", "out", "--no-ffmpeg", "--no-calibre", "--json", "book.epub",
        ],
        iso.env(), iso.work,
    )
    events = []
    for line in dec(r.stdout).splitlines():
        line = line.strip()
        if line.startswith("{"):
            try:
                events.append(json.loads(line))
            except json.JSONDecodeError:
                pass
    done = next((e for e in reversed(events) if e.get("type") == "done"), None)
    produced = sorted((iso.work / "out").glob("*.epub")) if (iso.work / "out").is_dir() else []
    out_ok = False
    out_names: list[str] = []
    if produced:
        out_epub = produced[0]
        with zipfile.ZipFile(out_epub) as zf:
            out_names = zf.namelist()[:4]
        out_ok = out_epub.stat().st_size > 1000 and sha256_file(out_epub) != epub_sha_in and bool(out_names)
    raw["cli_apply_epub"] = {
        "returncode": r.returncode, "done": done, "stderr": dec(r.stderr),
        "logs": [e for e in events if e.get("type") == "log"][:12],
        "produced": [p.name for p in produced],
    }
    checks.add(
        "cli_apply_epub_native_ok",
        r.returncode == 0 and bool(done) and done.get("failed") == 0 and done.get("done", 0) >= 1 and out_ok,
        f"exit={r.returncode} done={done} produced={[p.name for p in produced]} entries={out_names}",
    )

    pdf = iso.work / "doc.pdf"
    shutil.copyfile(REPO / "fixtures" / "pdfs" / "basic.pdf", pdf)
    pdf_sha_in = sha256_file(pdf)
    r = run([str(cli), "scan", "--module", "comic", "--screen", "600x800", "doc.pdf"], iso.env(), iso.work)
    pscan = json.loads(dec(r.stdout)) if r.returncode == 0 else {}
    pinfo = (pscan.get("files") or [{}])[0].get("info", {}) if pscan else {}
    raw["cli_scan_pdf"] = {"returncode": r.returncode, "doc": pscan, "stderr": dec(r.stderr)}
    checks.add(
        "cli_scan_pdf_ok",
        r.returncode == 0 and pscan.get("ok") is True and pscan.get("count") == 1 and pinfo.get("err") == "" and pinfo.get("n_img", 0) >= 1,
        f"exit={r.returncode} ok={pscan.get('ok')} n_img={pinfo.get('n_img')} verdict={pinfo.get('verdict')}",
    )
    r = run(
        [
            str(cli), "apply", "--module", "comic", "--screen", "600x800",
            "--out-mode", "custom", "--out-dir", "outpdf", "--json", "doc.pdf",
        ],
        iso.env(), iso.work,
    )
    events = []
    for line in dec(r.stdout).splitlines():
        line = line.strip()
        if line.startswith("{"):
            try:
                events.append(json.loads(line))
            except json.JSONDecodeError:
                pass
    p_done = next((e for e in reversed(events) if e.get("type") == "done"), None)
    pdfs = sorted((iso.work / "outpdf").glob("*.pdf")) if (iso.work / "outpdf").is_dir() else []
    pdf_out_ok = False
    if pdfs:
        b = pdfs[0].read_bytes()
        pdf_out_ok = b[:5] == b"%PDF-" and len(b) > 1000 and sha256_bytes(b) != pdf_sha_in
    cache = iso.pdfium_cache()
    raw["cli_apply_pdf"] = {
        "returncode": r.returncode, "done": p_done, "stderr": dec(r.stderr),
        "produced": [p.name for p in pdfs],
        "extracted_pdfium": cache.is_file() and sha256_file(cache) == vendor_sha,
    }
    checks.add(
        "cli_apply_pdf_embedded_pdfium_ok",
        r.returncode == 0 and bool(p_done) and p_done.get("failed") == 0 and p_done.get("done", 0) >= 1 and pdf_out_ok
        and cache.is_file() and sha256_file(cache) == vendor_sha,
        f"exit={r.returncode} done={p_done} produced={[p.name for p in pdfs]} extracted={cache.is_file()}",
    )
    raw["iso_cli_books_tree"] = iso.tree()

    # ------------------------------------ 6. GUI hidden: single exe, EPUB+PDF
    print("[6] mrz-gui.exe copied alone -> hidden window, loads EPUB + PDF", flush=True)
    iso = Iso(root, "gui_hidden")
    apponly = iso.root / "apponly"
    apponly.mkdir()
    gui_copy = apponly / "mrz-gui.exe"
    shutil.copyfile(gui, gui_copy)
    app_sha_before = sha256_file(gui_copy)
    book = iso.work / "book.epub"
    doc = iso.work / "doc.pdf"
    shutil.copyfile(REPO / "fixtures" / "epubs" / "ep03_gallery_min_side.epub", book)
    shutil.copyfile(REPO / "fixtures" / "pdfs" / "basic.pdf", doc)
    state_path = iso.root / "state_gui.json"
    env = iso.env(MRZ_GUI_HIDDEN="1", MRZ_GUI_HITMAP_DUMP=str(state_path))
    started = time.perf_counter()
    proc = subprocess.Popen(
        [str(gui_copy), str(book), str(doc)], env=env, cwd=str(iso.work),
        stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
    )
    try:
        def loaded(d: dict) -> bool:
            files = d.get("files") or []
            infos = d.get("infos") or {}
            if len(files) != 2 or d.get("scanning") or len(infos) != 2 or d.get("busy"):
                return False
            return all(isinstance(v, dict) and (v.get("err") in ("", None)) for v in infos.values())

        try:
            data, waited_ms = wait_dump(state_path, loaded, timeout=40.0)
            load_err = ""
        except TimeoutError as exc:
            data, waited_ms, load_err = {}, 0.0, str(exc)
        wins = windows_for_pid(proc.pid)
        time.sleep(0.8)
        mem = mem_info(proc.pid)
        alive = proc.poll() is None
        if load_err:
            excerpt = (
                state_path.read_text(encoding="utf-8", errors="replace")[:3000]
                if state_path.exists()
                else "(no dump file written)"
            )
            raw["gui_hidden"] = {"error": load_err, "state_excerpt": excerpt, "alive": alive}
        else:
            raw["gui_hidden"] = {
                "loaded_after_ms": round(waited_ms, 1),
                "total_ms": round((time.perf_counter() - started) * 1000, 1),
                "windows": wins,
                "alive_when_read": alive,
                "memory": mem,
                "infos": {Path(k).name: v for k, v in (data.get("infos") or {}).items()},
                "logs_tail": (data.get("logs") or [])[-8:],
                "footer": data.get("footer"),
                "theme": data.get("theme"),
            }
        checks.add(
            "gui_hidden_loads_epub_and_pdf",
            alive and not load_err and len(data.get("files") or []) == 2 and len(data.get("infos") or {}) == 2,
            f"files=2 infos=2 after {waited_ms:.0f} ms, alive={alive}" if not load_err else load_err,
        )
        onscreen = [w for w in wins if w["onscreen"]]
        main_win = [w for w in wins if w["class"] == "Window Class"]
        checks.add(
            "gui_hidden_no_visible_window",
            bool(main_win) and not onscreen and all(not w["visible"] for w in main_win),
            f"{len(wins)} windows, main={[(w['class'], w['visible'], w['rect']) for w in main_win]}, onscreen={len(onscreen)}",
        )
        cache = iso.pdfium_cache()
        cache_ok = cache.is_file() and cache.stat().st_size == vendor_size and sha256_file(cache) == vendor_sha
        cache_siblings = sorted(p.name for p in cache.parent.iterdir()) if cache.parent.is_dir() else []
        checks.add(
            "gui_hidden_extracts_embedded_pdfium",
            cache_ok and cache_siblings == ["pdfium.dll"],
            f"{cache.relative_to(iso.root).as_posix()} {cache.stat().st_size if cache.is_file() else 0:,} B sha256 {sha256_file(cache)[:16] if cache.is_file() else '-'}… siblings={cache_siblings}",
        )
        apponly_files = sorted(p.name for p in apponly.iterdir())
        gui_unchanged = sha256_file(gui_copy) == app_sha_before and pkg_sha_before_same(gui, app_sha_before)
        checks.add(
            "gui_single_exe_stays_self_contained",
            apponly_files == ["mrz-gui.exe"] and gui_unchanged,
            f"app-only folder={apponly_files}, exe unchanged={gui_unchanged}",
        )
        raw["iso_gui_hidden_tree"] = iso.tree()
        raw["iso_gui_hidden_apponly"] = apponly_files
    finally:
        if proc.poll() is None:
            proc.kill()
        proc.wait(timeout=10)
        time.sleep(0.2)

    # ---------------------------------------------------- 7. measurements
    print("[7] measurements: cold start / memory / CLI timings", flush=True)

    def version_wall_ms(n: int = 5) -> list[float]:
        vals = []
        for _ in range(n):
            isox = Iso(root, f"ver_{len(vals)}")
            t0 = time.perf_counter()
            rr = run([str(gui), "--version"], isox.env(), isox.work, timeout=30)
            dt = (time.perf_counter() - t0) * 1000.0
            if rr.returncode == 0:
                vals.append(round(dt, 1))
        return vals

    measurements["version_spawn_ms"] = version_wall_ms()

    headless = []
    for i in range(3):
        isox = Iso(root, f"cold_headless_{i}")
        t0 = time.perf_counter()
        rr = run([str(gui), "--selftest"], isox.env(), isox.work, timeout=60)
        wall = (time.perf_counter() - t0) * 1000.0
        txt = dec(rr.stdout)
        elapsed = re.search(r"elapsed=([\d.]+)ms", txt)
        peak = re.search(r"peak_working_set=([\d.]+)MB", txt)
        headless.append(
            {
                "wall_ms": round(wall, 1),
                "internal_elapsed_ms": float(elapsed.group(1)) if elapsed else None,
                "peak_working_set_mb": float(peak.group(1)) if peak else None,
                "exit": rr.returncode,
            }
        )
    measurements["headless_selftest_cold_start"] = headless

    windowed = []
    for i in range(3):
        isox = Iso(root, f"cold_window_{i}")
        st = isox.root / "state_cold.json"
        env = isox.env(MRZ_GUI_HIDDEN="1", MRZ_GUI_HITMAP_DUMP=str(st))
        t0 = time.perf_counter()
        p = subprocess.Popen([str(gui)], env=env, cwd=str(isox.work), stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        try:
            first_ms = None
            first_data = None
            while time.perf_counter() - t0 < 30.0:
                if p.poll() is not None:
                    break
                if st.exists():
                    try:
                        d = json.loads(st.read_text(encoding="utf-8"))
                        if len(d.get("hits") or []) > 5:
                            first_ms = (time.perf_counter() - t0) * 1000.0
                            first_data = d
                            break
                    except (OSError, json.JSONDecodeError):
                        pass
                time.sleep(0.003)
            time.sleep(1.0)
            wins = windows_for_pid(p.pid) if p.poll() is None else []
            mem = mem_info(p.pid) if p.poll() is None else None
            visible = any(w["onscreen"] for w in wins)
            windowed.append(
                {
                    "first_frame_ms": round(first_ms, 1) if first_ms is not None else None,
                    "hits": len((first_data or {}).get("hits") or []),
                    "memory_after_1s": mem,
                    "windows": len(wins),
                    "any_visible": visible,
                    "main_visible": any(w["visible"] for w in wins if w["class"] == "Window Class"),
                    "exit": p.poll(),
                }
            )
        finally:
            if p.poll() is None:
                p.kill()
            p.wait(timeout=10)
            time.sleep(0.2)
    measurements["hidden_window_cold_start"] = windowed

    cli_times = []
    for _ in range(2):
        isox = Iso(root, f"cli_time_{len(cli_times)}")
        shutil.copyfile(REPO / "fixtures" / "pdfs" / "basic.pdf", isox.work / "doc.pdf")
        t0 = time.perf_counter()
        rr = run([str(cli), "scan", "--module", "comic", "doc.pdf"], isox.env(), isox.work)
        cli_times.append({"scan_pdf_ms": round((time.perf_counter() - t0) * 1000.0, 1), "exit": rr.returncode})
    measurements["cli_scan_pdf_ms"] = cli_times
    raw["measurements"] = measurements

    checks.add(
        "hidden_window_cold_start_ok",
        len(windowed) == 3
        and all(
            w["first_frame_ms"] is not None
            and w["hits"] > 5
            and not w["any_visible"]
            and w["memory_after_1s"] is not None
            and w["memory_after_1s"]["peak_working_set_mb"] > 0
            for w in windowed
        ),
        "; ".join(
            f"{w['first_frame_ms']} ms, peak {w['memory_after_1s']['peak_working_set_mb'] if w['memory_after_1s'] else None} MB"
            for w in windowed
        ),
    )
    checks.add(
        "headless_selftest_cold_start_ok",
        all(h["exit"] == 0 and h["internal_elapsed_ms"] and h["peak_working_set_mb"] for h in headless),
        "; ".join(f"wall {h['wall_ms']} ms / internal {h['internal_elapsed_ms']} ms / peak {h['peak_working_set_mb']} MB" for h in headless),
    )

    # ------------------------------------------------------------- output
    failed = checks.failed
    doc = {
        "node": 34,
        "generated_at": now,
        "version": version,
        "exe_dir": str(pkg),
        "temp_root": str(root),
        "summary": {"passed": len(checks.rows) - len(failed), "failed": len(failed)},
        "checks": checks.rows,
        "measurements": measurements,
        "raw": raw,
    }
    out_path = Path(args.out)
    out_path.parent.mkdir(parents=True, exist_ok=True)
    out_path.write_text(json.dumps(doc, ensure_ascii=False, indent=2) + "\n", encoding="utf-8", newline="\n")
    print(f"\nRESULT: {doc['summary']['passed']} passed, {doc['summary']['failed']} failed -> {out_path}", flush=True)
    if failed:
        for f in failed:
            print(f"  FAILED {f['name']}: {f['detail']}")
        return 1
    return 0


def pkg_sha_before_same(path: Path, sha: str) -> bool:
    return path.is_file() and sha256_file(path) == sha


if __name__ == "__main__":
    sys.exit(main())
