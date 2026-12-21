<!--
Release 正文模板：softprops/action-gh-release 直接读这个文件（body_path）。
发新版本前把「本版本要点」整段换成新内容，下面的下载说明不用动。
-->

## 下载哪个？

| 文件 | 说明 |
|---|---|
| `eink-manga-resize-v2.0-windows-x64.exe` | **单文件便携版**（约 27 MB），双击即用 |
| `eink-manga-resize-v2.0-windows-x64-portable.zip` | 便携压缩包：`mrz-gui.exe` + `mrz-cli.exe` + 第三方许可证与声明 |

- 运行环境：**Windows 10 / 11 x64**。V2.0 已由 Rust 原生重写，**不再需要 Python、.NET Framework 或 WebView2 Runtime**。
- 处理 EPUB / ZIP / CBZ / PDF 不需要任何外部工具；处理 **MOBI / AZW3 / AZW** 需要另装 [Calibre](https://calibre-ebook.com/download_windows)。
- 图片缩放会优先使用已安装的 `ffmpeg`；没有 ffmpeg 也能用内置缩放（较慢，结果一致）。
- 首次处理 PDF 会在 `%LOCALAPPDATA%\MangaResize\runtime\pdfium\156.0.8076\` 释放内嵌 PDFium（约 7.4 MB）。
- 首次运行如遇 SmartScreen 提示，选「更多信息 → 仍要运行」——便携 EXE 未做代码签名，属正常现象。
- 与 v1.x 共用 `%APPDATA%\MangaResize\config.json`，可与旧版并存；迁移 / 回退见 `docs/MIGRATION.md`。
- 旧版 Python（经典版 + Studio）保留在 **v1.4** Release 与 `v1-legacy` 分支。

## 2.0 更新：Rust 原生重写

- **原生界面（egui / eframe）**：浅 / 深 Liquid Glass 主题，Win10 标题栏同步暗色；漫画 / 轻小说两模块、目标面板、轻小说标定测试页与截图识别、输出三模式、日志、Toast / 模态弹窗。
- **单文件 EXE**：Windows GUI 子系统（无控制台）、静态 CRT、内嵌 PDFium；中文系统字体回退（微软雅黑 / 等线 / 黑体）。
- **系统集成**：拖放 / 命令行带路径、单实例交接、窗口与 EXE 图标、快捷键（Ctrl+O / Ctrl+Shift+O / F5 / Ctrl+Enter / Ctrl+,）、**任务栏进度条**、**托盘图标 / 菜单 / 后台完成气泡**。
- **无头 CLI**：便携包附带 `mrz-cli.exe`（`scan` / `preview` / `apply` / `--selftest`）。
- **配置兼容**：与 v1.x 共用 `%APPDATA%\MangaResize\config.json`（24 键、机型库 10 品牌 / 94 项、自定机型迁移一致）。
- **验收**：真实语料全量零差异（481 本扫描 ×2、112 组漫画处理、121 本轻小说处理）；打包隔离验收 26/26、可见冒烟 95/95 + 托盘 / 任务栏 19/19；默认测试 263 项通过。

### 已知差异（相对 v1.4）

- 原生缩放比 Python / Pillow 基线慢约 1.5–1.8×（正确性零差异，后续可优化）；
- 输出图片编码字节不同（尺寸 / 结构 / 文本一致）；不内嵌中文字体；未签名；暂未提供自定义机型编辑界面（既有配置仍读取）。

**Full Changelog**: https://github.com/yesloli/eink-manga-resize/compare/v1.4...v2.0
