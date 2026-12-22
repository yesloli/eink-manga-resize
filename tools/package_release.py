#!/usr/bin/env python3
"""Node 34: build and assemble the portable single-file package.

What it does
------------
1. Builds two self-contained release EXEs with the `bundled-pdfium` feature:
     mrz-gui.exe  (windowed subsystem, no console; icon/version resources; PDFium embedded)
     mrz-cli.exe  (console; same embedded PDFium)
2. Assembles `dist/mrz-portable-win64-<version>/`:
     mrz-gui.exe, mrz-cli.exe, README.txt, THIRD_PARTY_NOTICES.txt,
     licenses/pdfium/* (BSD-3 + third-party), licenses/RUST_CRATES.txt,
     licenses/MIT.txt, licenses/Apache-2.0.txt
3. Writes `dist/mrz-portable-win64-<version>.zip` (deterministic timestamps).
4. Writes `dist/package-node34-manifest.json` (sizes, sha256, build commands, rustc).

Usage (from anywhere):
    "python" tools/package_release.py
    ... tools/package_release.py --skip-build      # re-assemble from existing release EXEs

Build limits: CARGO_BUILD_JOBS=2 and `-j 2` (project 2-thread budget).
The script only writes/overwrites files (never bulk-deletes); stale extra files
in an existing dist folder are reported, not removed.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import time
import zipfile
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent
DIST = REPO / "dist"
VENDOR_DLL = REPO / "vendor" / "pdfium" / "pdfium.dll"
VENDOR_LICENSES = REPO / "vendor" / "pdfium" / "licenses"
PDFIUM_VERSION = "156.0.8076"
BUILD_JOBS = "2"
# Static MSVC C runtime (no VCRUNTIME140.dll / VC++ redistributable needed) and
# path remapping so no build-machine directory or user name is embedded in the
# EXEs (third-party generated bindings / panic locations).
RUSTFLAGS = (
    "-C target-feature=+crt-static"
    f" --remap-path-prefix={REPO}=repo"
    f" --remap-path-prefix={Path.home()}=user"
)
GUI_FEATURES = ["bundled-pdfium"]
CLI_FEATURES = ["bundled-pdfium"]


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def read_version() -> str:
    text = (REPO / "Cargo.toml").read_text(encoding="utf-8")
    m = re.search(r'\[workspace\.package\][\s\S]*?^version\s*=\s*"([^"]+)"', text, re.M)
    if not m:
        raise SystemExit("cannot read [workspace.package] version from Cargo.toml")
    return m.group(1)


def cargo_env() -> dict[str, str]:
    env = dict(os.environ)
    cargo_bin = str(Path.home() / ".cargo" / "bin")
    env["PATH"] = cargo_bin + os.pathsep + env.get("PATH", "")
    env["CARGO_BUILD_JOBS"] = BUILD_JOBS
    env["RUST_TEST_THREADS"] = BUILD_JOBS
    env["RAYON_NUM_THREADS"] = BUILD_JOBS
    # Static MSVC C runtime: the EXE then has no VCRUNTIME140.dll (VC++)
    # redistributable dependency; only OS DLLs (kernel32/user32/...) remain.
    env["RUSTFLAGS"] = RUSTFLAGS
    return env


def find_cargo(env: dict[str, str]) -> str:
    exe = shutil.which("cargo", path=env.get("PATH"))
    if not exe:
        raise SystemExit("cargo not found (expected under ~/.cargo/bin)")
    return exe


def run_logged(cmd: list[str], env: dict[str, str], log_path: Path) -> None:
    print(f"[build] {' '.join(cmd)}", flush=True)
    started = time.time()
    with open(log_path, "w", encoding="utf-8") as log:
        proc = subprocess.run(cmd, cwd=str(REPO), env=env, stdout=log, stderr=subprocess.STDOUT)
    secs = time.time() - started
    if proc.returncode != 0:
        tail = "\n".join(log_path.read_text(encoding="utf-8", errors="replace").splitlines()[-25:])
        raise SystemExit(f"build failed ({proc.returncode}) after {secs:.1f}s:\n{tail}")
    print(f"[build] ok in {secs:.1f}s (log: {log_path})", flush=True)


def rust_crates() -> list[dict[str, str]]:
    """Crates linked into the two EXEs + license ids from the local registry.

    Primary source: `cargo tree --locked --offline --target x86_64-pc-windows-msvc
    -p mrz-gui|mrz-cli --features bundled-pdfium --prefix none -e normal,build`
    (deterministic, independent of how much cargo had to recompile).
    Fallbacks: `Compiling` lines of the saved build logs, then Cargo.lock.
    License ids come from the locally extracted `Cargo.toml` (`license = ...`);
    crates whose source is not extracted locally show "(see crate source)".
    """
    src_roots = list((Path.home() / ".cargo" / "registry" / "src").glob("*"))
    found: dict[tuple[str, str], str] = {}

    env = cargo_env()
    try:
        cargo = find_cargo(env)
    except SystemExit:
        cargo = ""
    if cargo:
        for pkg in ("mrz-gui", "mrz-cli"):
            proc = subprocess.run(
                [
                    cargo, "tree", "--locked", "--offline",
                    "--target", "x86_64-pc-windows-msvc",
                    "-p", pkg, "--features", "bundled-pdfium",
                    "--prefix", "none", "-e", "normal,build",
                ],
                cwd=str(REPO), env=env, capture_output=True, text=True,
            )
            if proc.returncode != 0:
                print(f"[warn] cargo tree for {pkg} failed: {proc.stderr.strip()[:160]}")
                found.clear()
                break
            for line in proc.stdout.splitlines():
                m = re.match(r"^([A-Za-z0-9_.\-]+) v([0-9][^\s]*)", line.strip())
                if not m:
                    continue
                name, ver = m.group(1), m.group(2)
                if name in ("mrz-core", "mrz-cli", "mrz-gui"):
                    continue
                found[(name, ver)] = ""

    if not found:
        for log_name in ("build-gui-node34.log", "build-cli-node34.log"):
            log_path = DIST / log_name
            if not log_path.is_file():
                continue
            for line in log_path.read_text(encoding="utf-8", errors="replace").splitlines():
                m = re.match(r"\s+Compiling\s+(\S+)\s+v(\S+)", line)
                if m:
                    found[(m.group(1), m.group(2))] = ""
    if not found:
        lock = (REPO / "Cargo.lock").read_text(encoding="utf-8")
        for block in lock.split("[[package]]")[1:]:
            name_m = re.search(r'^name\s*=\s*"([^"]+)"', block, re.M)
            ver_m = re.search(r'^version\s*=\s*"([^"]+)"', block, re.M)
            if name_m and ver_m and re.search(r'^source\s*=', block, re.M):
                found[(name_m.group(1), ver_m.group(1))] = ""

    rows: list[dict[str, str]] = []
    for (name, ver) in sorted(found, key=lambda k: (k[0].lower(), k[1])):
        license_id = "(see crate source)"
        for root in src_roots:
            manifest = root / f"{name}-{ver}" / "Cargo.toml"
            if manifest.is_file():
                m = re.search(
                    r'^license\s*=\s*"([^"]+)"',
                    manifest.read_text(encoding="utf-8", errors="replace"),
                    re.M,
                )
                if m:
                    license_id = m.group(1)
                break
        rows.append({"name": name, "version": ver, "license": license_id})
    return rows


def copy_file(src: Path, dst: Path) -> None:
    dst.parent.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(src, dst)


def registry_license(filename: str) -> Path | None:
    """Find a canonical MIT / Apache-2.0 text in the local cargo registry."""
    roots = list((Path.home() / ".cargo" / "registry" / "src").glob("*"))
    preferred = ["serde-", "egui-", "eframe-", "image-", "regex-"]
    for prefix in preferred:
        for root in roots:
            for crate in sorted(root.glob(prefix + "*")):
                cand = crate / filename
                if cand.is_file():
                    return cand
    return None


def write_readme(path: Path, version: str) -> None:
    text = f"""墨水屏阅读器点对点适配 · 原生桌面版（Rust 重写线）v{version}
====================================================

单文件可执行：mrz-gui.exe 内嵌窗口图标、版本资源与 PDFium（PDF 组件），
不需要安装 Python / .NET / WebView2 / Rust，也不依赖任何仓库目录或源码路径。
（首次处理 PDF 时会把内置 PDFium 释放到用户目录，见下。）

一、直接使用
  双击 mrz-gui.exe 启动。再次启动不会开第二个窗口：新传入的文件会交给
  正在运行的窗口并置前（单实例）。
  把 EPUB / ZIP / CBZ / PDF / MOBI / AZW3 拖进窗口，或：
    mrz-gui.exe <文件或文件夹> ...     命令行带路径打开
    mrz-gui.exe --selftest             无窗口自检（全部检查通过时退出码 0）
    mrz-gui.exe --version | --help
  界面：顶栏切换漫画 / 轻小说；添加文件后左侧为文件列表，右侧为当前
  选中文件的「目标 / 输出」面板；底部为预演扫描 / 开始处理 / 停止 / 打开输出文件夹。
  原地覆盖（直接改写源文件）前会弹确认；清空列表只清列表不删磁盘文件。

二、命令行工具 mrz-cli.exe（可选，同为单文件）
    mrz-cli.exe scan   [选项] <文件或目录>...    输出 JSON 扫描结果（不写文件）
    mrz-cli.exe preview [选项] <文件或目录>...   预演：需处理 / 跳过 / 失败
    mrz-cli.exe apply  [选项] <文件或目录>...    处理并写出（原地覆盖须 --yes）
    mrz-cli.exe drive  [选项] [--apply] <路径>... 无头引擎驱动（事件流）
    mrz-cli.exe --help                            全部选项与退出码
  常用选项：--module comic|novel  --screen WxH  --out-mode same|custom|inplace
            --out-dir DIR  --overwrite  --no-calibre  --workers 1|2|4|8|16
  退出码：0 成功；1 运行/部分失败；2 参数错误。

三、数据位置（首次运行自动创建，随用户账户）
  配置：%APPDATA%\\MangaResize\\config.json
  PDF 组件（首次需要时释放内置副本）：
    %LOCALAPPDATA%\\MangaResize\\runtime\\pdfium\\{PDFIUM_VERSION}\\pdfium.dll
    也可把 pdfium.dll 放在 mrz-gui.exe 同目录（优先使用），或设置 MRZ_PDFIUM_PATH。
  单实例交接收件箱：%LOCALAPPDATA%\\MangaResize\\gui-inbox（通常为空）

四、可选外部工具（不装也能用）
  图像缩放与 JPEG 编码全部内置（v2.2 起不再使用 ffmpeg）。
  Calibre（ebook-convert.exe）：处理 MOBI / AZW3 / KF8；未安装时加入这类
    文件会提示缺失，可跳过它们继续处理其他书。
  界面右上角「外部工具」可查看状态、选择可执行文件或恢复自动检测，
  路径写回配置并随设置保存。右侧「处理线程」可选 1 / 2 / 4 / 8 / 16。

五、快捷键
  Ctrl+O 添加文件   Ctrl+Shift+O 添加文件夹   F5 预演扫描   Ctrl+Enter 开始处理
  Ctrl+, 外部工具   Ctrl+A 全选   Delete 移除所选   Esc 取消编辑 / 关闭弹窗 / 取消选择

六、文件关联（可选；Windows 10 不允许程序静默改默认）
  tools\\register_file_associations.ps1 只登记「打开方式」候选，不改默认。
  验证：右键任一 EPUB → 打开方式 → 选择其他应用 → MangaResizeRust (native GUI)
  → 勾选「始终使用此应用」。撤销用 -Unregister。

七、许可与第三方组件
  PDFium 动态库（BSD-3-Clause，含 FreeType / ICU / libjpeg-turbo / libpng /
  lcms / zlib 等第三方组件）：见 licenses\\pdfium\\。
  Rust 第三方 crate 清单与许可证标识：见 licenses\\RUST_CRATES.txt；
  MIT / Apache-2.0 全文：licenses\\MIT.txt、licenses\\Apache-2.0.txt。
  本项目自身：MIT。
"""
    # UTF-8 with BOM so every Win10 Notepad build detects the encoding.
    path.write_text(text, encoding="utf-8-sig", newline="\r\n")


def write_notices(path: Path, version: str, crates: list[dict[str, str]]) -> None:
    lines = [
        f"墨水屏阅读器点对点适配（MangaResizeRust）v{version} — 第三方组件声明",
        "",
        "1) PDFium (embedded pdfium.dll, version " + PDFIUM_VERSION + ")",
        "   License: BSD-3-Clause (Copyright 2014 The PDFium Authors) and bundled",
        "   third-party components. Full license texts: licenses/pdfium/.",
        "   Source: pdfium-binaries build, vendored from the pypdfium2 wheel.",
        "   The DLL is embedded in mrz-gui.exe / mrz-cli.exe and extracted to",
        "   %LOCALAPPDATA%\\MangaResize\\runtime\\pdfium\\" + PDFIUM_VERSION + "\\pdfium.dll",
        "   on first use. Placing pdfium.dll next to the EXE overrides it.",
        "",
        "2) Rust crates (registry dependencies linked into the EXEs)",
        "   Dual-licensed crates are used under MIT OR Apache-2.0; see",
        "   licenses/MIT.txt and licenses/Apache-2.0.txt for the standard texts.",
        "",
    ]
    for c in crates:
        lines.append(f"   {c['name']} {c['version']} — {c['license']}")
    if not crates:
        lines.append("   (crate list unavailable — cargo metadata failed during packaging)")
    lines += [
        "",
        "3) Project license: MIT.",
        "",
    ]
    path.write_text("\n".join(lines), encoding="utf-8-sig", newline="\r\n")


def assemble(version: str, rustc: str, cargo_ver: str, crates: list[dict[str, str]]) -> tuple[Path, list[Path]]:
    folder = DIST / f"mrz-portable-win64-{version}"
    folder.mkdir(parents=True, exist_ok=True)
    for name in ("mrz-gui.exe", "mrz-cli.exe"):
        copy_file(REPO / "target" / "release" / name, folder / name)
    write_readme(folder / "README.txt", version)
    write_notices(folder / "THIRD_PARTY_NOTICES.txt", version, crates)
    for src in sorted(VENDOR_LICENSES.iterdir()):
        if src.is_file():
            copy_file(src, folder / "licenses" / "pdfium" / src.name)
    (folder / "licenses" / "RUST_CRATES.txt").write_text(
        "\n".join(f"{c['name']} {c['version']} — {c['license']}" for c in crates) + "\n",
        encoding="utf-8", newline="\n"
    )
    for fname in ("LICENSE-MIT", "LICENSE-APACHE"):
        src = registry_license(fname)
        if src:
            copy_file(src, folder / "licenses" / ("MIT.txt" if fname == "LICENSE-MIT" else "Apache-2.0.txt"))
        else:
            print(f"[warn] canonical {fname} not found in cargo registry; skipped")
    files = sorted(p for p in folder.rglob("*") if p.is_file())
    return folder, files


def make_zip(folder: Path, files: list[Path], zip_path: Path) -> None:
    tmp = zip_path.with_name(zip_path.name + ".tmp")
    with zipfile.ZipFile(tmp, "w", compression=zipfile.ZIP_DEFLATED, compresslevel=9) as zf:
        for p in files:
            arc = f"{folder.name}/{p.relative_to(folder).as_posix()}"
            zi = zipfile.ZipInfo(arc, date_time=(2026, 12, 21, 0, 0, 0))
            zi.compress_type = zipfile.ZIP_DEFLATED
            zi.external_attr = (0o644 & 0xFFFF) << 16
            zi.create_system = 0
            zf.writestr(zi, p.read_bytes())
    os.replace(tmp, zip_path)


def main() -> int:
    ap = argparse.ArgumentParser(description="Build & package mrz-gui / mrz-cli (node 34)")
    ap.add_argument("--skip-build", action="store_true", help="reuse existing target/release EXEs")
    args = ap.parse_args()

    version = read_version()
    DIST.mkdir(exist_ok=True)
    env = cargo_env()
    cargo = find_cargo(env)
    # Absolute path: CreateProcess search over the inherited MSYS-style PATH
    # is unreliable for bare names on this machine.
    rustc_exe = shutil.which("rustc", path=env.get("PATH")) or "rustc"
    rustc = subprocess.run([rustc_exe, "--version"], env=env, capture_output=True, text=True).stdout.strip()
    cargo_ver = subprocess.run([cargo, "--version"], env=env, capture_output=True, text=True).stdout.strip()

    gui_log = DIST / "build-gui-node34.log"
    cli_log = DIST / "build-cli-node34.log"
    if not args.skip_build:
        run_logged(
            [cargo, "build", "--release", "-p", "mrz-gui", "--features", ",".join(GUI_FEATURES), "-j", BUILD_JOBS],
            env, gui_log,
        )
        run_logged(
            [cargo, "build", "--release", "-p", "mrz-cli", "--features", ",".join(CLI_FEATURES), "-j", BUILD_JOBS],
            env, cli_log,
        )
    for name in ("mrz-gui.exe", "mrz-cli.exe"):
        if not (REPO / "target" / "release" / name).is_file():
            raise SystemExit(f"missing target/release/{name}; run without --skip-build first")

    if not VENDOR_DLL.is_file():
        raise SystemExit(f"missing vendored PDFium DLL: {VENDOR_DLL}")

    crates = rust_crates()
    folder, files = assemble(version, rustc, cargo_ver, crates)
    zip_path = DIST / f"mrz-portable-win64-{version}.zip"
    make_zip(folder, files, zip_path)

    artifacts = []
    for p in files:
        artifacts.append({
            "name": p.relative_to(folder).as_posix(),
            "path": str(p),
            "size": p.stat().st_size,
            "sha256": sha256_file(p),
        })
    manifest = {
        "node": 34,
        "version": version,
        "built_at": time.strftime("%Y-%m-%d %H:%M:%S"),
        "rustc": rustc,
        "cargo": cargo_ver,
        "build_env": {"CARGO_BUILD_JOBS": BUILD_JOBS, "RUSTFLAGS": RUSTFLAGS, "cargo_args": ["-j", BUILD_JOBS]},
        "build_commands": [
            f'RUSTFLAGS="{RUSTFLAGS}" cargo build --release -p mrz-gui --features {",".join(GUI_FEATURES)} -j {BUILD_JOBS}',
            f'RUSTFLAGS="{RUSTFLAGS}" cargo build --release -p mrz-cli --features {",".join(CLI_FEATURES)} -j {BUILD_JOBS}',
        ],
        "subsystem": {"mrz-gui.exe": "WINDOWS_GUI (2)", "mrz-cli.exe": "WINDOWS_CUI (3)"},
        "embedded_pdfium": {
            "version": PDFIUM_VERSION,
            "vendor_path": str(VENDOR_DLL),
            "size": VENDOR_DLL.stat().st_size,
            "sha256": sha256_file(VENDOR_DLL),
            "runtime_extract": f"%LOCALAPPDATA%\\MangaResize\\runtime\\pdfium\\{PDFIUM_VERSION}\\pdfium.dll",
        },
        "fonts": "system fonts (egui system_font_provider: Microsoft YaHei fallback DengXian/SimHei; no bundled fonts)",
        "folder": str(folder),
        "folder_size": sum(a["size"] for a in artifacts),
        "artifacts": artifacts,
        "zip": {
            "path": str(zip_path),
            "size": zip_path.stat().st_size,
            "sha256": sha256_file(zip_path),
            "entries": len(files),
        },
        "rust_crates_count": len(crates),
    }
    manifest_path = DIST / "package-node34-manifest.json"
    manifest_path.write_text(json.dumps(manifest, ensure_ascii=False, indent=2) + "\n", encoding="utf-8", newline="\n")

    print(f"[package] folder: {folder} ({manifest['folder_size']:,} B)")
    for a in artifacts:
        print(f"  {a['name']:<32} {a['size']:>10,} B  {a['sha256'][:16]}…")
    print(f"[package] zip:    {zip_path} ({manifest['zip']['size']:,} B, {manifest['zip']['sha256'][:16]}…)")
    print(f"[package] manifest: {manifest_path}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
