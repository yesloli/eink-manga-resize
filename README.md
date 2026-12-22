<div align="center">
  <img src="assets/app_preview.png" width="108" alt="logo">
  <h1>墨水屏阅读器点对点适配</h1>
  <p><b>把漫画整页与轻小说插图重采样到你设备的物理分辨率，让阅读器不再插手缩放</b></p>
  <p>
    <img alt="license" src="https://img.shields.io/badge/license-MIT-green">
    <img alt="rust" src="https://img.shields.io/badge/rust-1.95%2B-orange">
    <img alt="platform" src="https://img.shields.io/badge/platform-Windows%2010%20%7C%2011-lightgrey">
    <img alt="version" src="https://img.shields.io/badge/version-v2.2.0-blue">
  </p>
</div>

![原生界面 · 浅色主题](assets/screenshots/rust-light.png)

> **V2.0 已由 Rust 原生重写**：单文件 EXE（约 28 MB，内嵌 PDFium），原生 egui/eframe 界面，**不再需要 Python、.NET Framework 或 WebView2 Runtime**。
> 与 v1.x 共用配置（`%APPDATA%\MangaResize\config.json`），可与旧版并存；v1.x Python 版源码与下载保留在 `v1.4` tag / Release 与 `v1-legacy` 分支。
> 并行安装、切换与回退见 [docs/MIGRATION.md](docs/MIGRATION.md)。

---

## 它解决什么问题

墨水屏阅读器显示图片时（漫画整页、轻小说插图都算），如果分辨率和屏幕对不上，阅读器就得自己做缩放。而阅读器用的往往是**最近邻**或**双线性**这类廉价算法，在只有黑白灰的墨水屏上代价很直观：

- **图片比屏幕小** → 放大后线条边缘出现阶梯状锯齿，网点糊成一团灰
- **图片比屏幕大** → 压缩后细线断裂、网点出现摩尔纹，反而更脏

解决办法很简单：**在电脑上先把图重采样到正好等于屏幕的像素数**。阅读器拿到 1:1 的图就不需要动它，直接按像素点对点显示，锯齿和摩尔纹自然消失。

这个工具做的就是这件事——批量、自动化、支持主流电子书格式。它还会连 EPUB 内部的尺寸声明一起改（否则阅读器仍会把图缩回去），并且针对漫画和轻小说分别用两套逻辑：漫画整页贴屏幕，轻小说插图贴版心。

## V2.0：Rust 原生重写

- **原生桌面界面**：egui / eframe 0.38，自绘 Liquid Glass 风格（浅 / 深两套主题，Win10 标题栏同步暗色）；中文系统字体回退（微软雅黑 / 等线 / 黑体）。
- **单文件 EXE，零运行时依赖**：`crates/mrz-gui` 以 `windows_subsystem = "windows"` 发布，内嵌 PDFium（首次处理 PDF 时释放到 `%LOCALAPPDATA%\MangaResize\runtime\pdfium\156.0.8076\`，约 7.4 MB）；静态 CRT，无 VC++ 运行库依赖。
- **完整功能对齐 v1.4**：漫画 / 轻小说两个模块、全部机型与屏幕参数（10 品牌 / 94 项合并项）、标定测试页与截图识别、输出三模式、原地覆盖二次确认、外部工具环境面板与手动路径、拖放文件/文件夹、命令行带路径、单实例交接、快捷键、任务栏进度条、托盘图标与完成气泡。
- **无头 CLI**：便携包附带 `mrz-cli.exe`（`scan` / `preview` / `apply` / `--selftest`），可用于脚本批处理与自动化校验。
- **全量对拍验收**：与 Python v1.4 基线在 481 本真实语料扫描、112 组漫画处理、121 本轻小说处理上**零差异**（结构 / 尺寸 / 文本 / 判定）。

![原生界面 · 深色主题](assets/screenshots/rust-dark.png)

## 功能

- **两种模式**：漫画（整页贴屏幕）/ 轻小说（插图页 / 图集页 / 混排页分别处理，纯文字页不动）
- **格式覆盖**：EPUB / ZIP / CBZ / PDF / MOBI / AZW3 / AZW / PRC —— 直接吃原始文件，输出同格式
- **机型自动匹配**：10 个品牌 / 94 项屏幕参数（同系列同规格多代合并为一行，含别名迁移）+ 手动指定宽高 + 12 条常用预设
- **不裁切**：等比撑满，画面永远完整；横跨页可选顺时针 / 逆时针 90°
- **轻小说专用标定**：生成 2.5 KB 标定测试页 EPUB，拷进阅读器截图后自动量出屏幕分辨率与版心宽度
- **文字书保护**：漫画模式下自动识别纯文字书并跳过
- **输出三模式**：同目录副本（加 `_H高` / `_H屏` 后缀）/ 指定文件夹 / 原地覆盖（二次确认）；覆盖已有输出、包含子目录均有独立开关
- **参数记忆**：设置保存在 `%APPDATA%\MangaResize\config.json`；与 v1.x 共用 23 个键，Rust 版另加 `workers`（处理线程 1/2/4/8/16，默认 8），旧 `ffmpeg` 键会被忽略
- **拖拽导入**：拖进窗口、拖到 EXE 图标，或命令行 `mrz-gui.exe 文件…`
- **快捷键**：`Ctrl+O` 添加文件、`Ctrl+Shift+O` 添加文件夹、`F5` 预演扫描、`Ctrl+Enter` 开始处理、`Ctrl+,` 外部工具
- **托盘与任务栏**：最小化后在托盘中左键唤回、右键 `显示主窗口 / 退出`；处理中任务栏按钮显示进度条（停止时变黄）；后台完成时弹气泡提示

## 快速开始

1. 到 [Releases](../../releases) 下载最新版本：
   - `eink-manga-resize-v2.2.0-windows-x64.exe`（单文件，约 28 MB，双击即用）
   - `eink-manga-resize-v2.2.0-windows-x64-portable.zip`（含 `mrz-gui.exe`、`mrz-cli.exe` 与第三方许可证 / 声明）
2. 拖动电子书或文件夹到窗口，或点「添加文件 / 添加文件夹」。
3. 选择目标设备（或手动填屏幕宽高）、轻小说版心、输出方式，点「预演扫描」确认，再点「开始处理」。

**环境要求**：Windows 10 / 11 x64。处理 EPUB / ZIP / CBZ / PDF 不需要任何外部工具；处理 MOBI / AZW3 / AZW 需要安装 [Calibre](https://calibre-ebook.com/download_windows)（需要 `ebook-convert.exe`）。
图像缩放与 JPEG/PNG/WebP 编码全部内置（v2.2 起不再使用 ffmpeg），无需安装任何缩放工具；界面「输出」卡片可把处理线程设为 1 / 2 / 4 / 8 / 16。
首次运行如遇 SmartScreen 提示，选「更多信息 → 仍要运行」——便携 EXE 未做代码签名，属正常现象。

## 与 v1.x（Python 版）的关系

| | v2.2.0（Rust 原生，当前） | v1.4（Python 旧版，保留） |
|---|---|---|
| 下载 | 本 Release | `v1.4` Release（经典版 + Studio 版） |
| 运行时 | **单 EXE，无额外运行时** | 经典版无依赖；Studio 需 WebView2 + .NET Framework 4.7.2+ |
| 配置 | `%APPDATA%\MangaResize\config.json` | 同一份配置，可互读共存 |
| 源码 | `main` 分支（Rust） | `v1.4` tag / `v1-legacy` 分支（Python） |

详细迁移、并行使用、切换默认与回退步骤见 **[docs/MIGRATION.md](docs/MIGRATION.md)**。

## 已知差异与限制（相对 v1.4 Python 版）

- **速度**：v2.2 起内置 JPEG 编码器换为 `jpeg-encoder`（编码 80.6 → 26.3 ms/张），处理线程可选 1/2/4/8/16（默认 8）。4 本真实轻小说：1 线程 4.90 s、2 线程 3.51 s、4 线程 2.68 s、8 线程 2.18 s（v2.1.1 内置 2 线程 4.17 s、旧默认 ffmpeg 6.95 s）；Python v1.4 内置约 5.2 s。默认测试 264 项通过 / 9 项 ignored（含新增 10 类分层抽样 `corpus_sample`，约 15 s）；既有语料扫描基线通过。
- **输出图片字节**：PNG / JPEG / WebP 编码器与 Pillow 不同（v2.2 内置 JPEG：真实轻小说 JPEG 字节约 1.078×、PSNR −0.25 dB、SSIM −0.00027；v2.1 为 1.01× / −1.2 dB / −0.003）；尺寸、EPUB 结构、文本与非图片条目逐字节一致。
- **字体**：不内嵌中文字体，依赖系统微软雅黑 / 等线 / 黑体；非中文 Windows 可能缺字。
- **机型管理**：保留并读取配置里的自定义机型（`custom_devices`）与别名迁移，但暂未提供「编辑自定义机型」的独立界面（v1.4 Studio 亦无）。
- **未签名 / 无安装器**：便携绿色包，无自动更新。
- **首次 PDF**：会向 `%LOCALAPPDATA%` 释放约 7.4 MB PDFium 缓存（之后复用；删掉后下次自动重建）。

## 从源码构建

需要：Rust 1.95+（`rust-toolchain.toml` 指定 stable，含 rustfmt / clippy）、MSVC Build Tools 2022 + Windows SDK（提供 `rc.exe` 生成 EXE 图标/版本资源）。

```bash
# 测试（默认 264 项通过；另 9 项真实语料测试需本地语料，见下）
cargo test --workspace -j 2 -- --test-threads=2

# 调试运行
cargo run -p mrz-gui

# 发布构建与打包（单文件 EXE、静态 CRT、内嵌 PDFium、便携 zip + 许可证）
python tools/package_release.py
python tools/verify_package_node34.py   # 可选：隔离环境验收（需 MSVC dumpbin）
```

- 真实语料测试为 `#[ignore]`，通过环境变量 `MRZ_CORPUS_ROOT`（481 本测试库）与 `MRZ_LIGHT_CORPUS_ROOT` 指定；不设则跳过。测试基线与夹具在 `fixtures/` 与 `tools/oracle/baselines/`。
- 只跑界面相关：`cargo test -p mrz-gui -j 2 -- --test-threads=2`。
- 构建标记：`--features bundled-pdfium` 会把 `vendor/pdfium/pdfium.dll` 内嵌进 EXE；不启用该 feature 时开发构建使用仓库内 DLL 或 PATH。

## 项目结构

```
crates/
├── mrz-core/     # 处理引擎：扫描/判定/改写/图片/PDF/KF8/配置/任务引擎/标定
├── mrz-cli/      # 无头命令行：scan / preview / apply / drive / --selftest
└── mrz-gui/      # 原生界面：egui/eframe、主题、任务栏进度、托盘、对话框、测试
fixtures/         # 合成测试样本（EPUB/ZIP/PDF/图片/标定截图/配置）
vendor/pdfium/    # 内嵌 PDFium DLL 及其许可证
tools/            # 打包（package_release.py）、产物验收、GUI 冒烟脚本、基线
docs/MIGRATION.md # 与 v1.x 并存、迁移、切换与回退清单
```

## 致谢与许可证

- 本项目采用 [MIT License](LICENSE)。
- 内嵌 [PDFium](https://pdfium.googlesource.com/pdfium/) 二进制（BSD-3-Clause 及第三方组件），许可证全文见 `vendor/pdfium/licenses/` 与打包后的 `licenses/pdfium/`。
- Rust 依赖的许可证清单由打包脚本生成（`licenses/RUST_CRATES.txt`）。
