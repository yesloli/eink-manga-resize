<!--
Release 正文模板：softprops/action-gh-release 直接读这个文件（body_path）。
发新版本前把「本版本要点」整段换成新内容，下面的下载说明不用动。
-->

## 下载哪个？

| 文件 | 说明 |
|---|---|
| `eink-manga-resize-v2.2.0-windows-x64.exe` | **单文件便携版**（约 28 MB），双击即用 |
| `eink-manga-resize-v2.2.0-windows-x64-portable.zip` | 便携压缩包：`mrz-gui.exe` + `mrz-cli.exe` + 第三方许可证与声明 |

- 运行环境：**Windows 10 / 11 x64**。V2.x 已由 Rust 原生重写，**不再需要 Python、.NET Framework 或 WebView2 Runtime**。
- 图像缩放与 JPEG / PNG / WebP 编码**全部内置**（v2.2 起不再使用 ffmpeg），处理 EPUB / ZIP / CBZ / PDF 不需要任何外部缩放工具；处理 **MOBI / AZW3 / AZW** 需要另装 [Calibre](https://calibre-ebook.com/download_windows)。
- 首次处理 PDF 会在 `%LOCALAPPDATA%\MangaResize\runtime\pdfium\156.0.8076\` 释放内嵌 PDFium（约 7.4 MB）。
- 首次运行如遇 SmartScreen 提示，选「更多信息 → 仍要运行」——便携 EXE 未做代码签名，属正常现象。
- 与 v1.x 共用 `%APPDATA%\MangaResize\config.json`（Rust 版新增 `workers` 键，旧 `ffmpeg` 键自动忽略），可与旧版并存；迁移 / 回退见 `docs/MIGRATION.md`。
- 旧版 Python（经典版 + Studio）保留在 **v1.4** Release 与 `v1-legacy` 分支。

## 2.2.0 更新：内置编码器、移除 ffmpeg、线程可选、抽样复测

- **内置 JPEG 编码器更换**：`image` crate 编码器换为 `jpeg-encoder 0.7.1`（纯 Rust + AVX2），4:2:0 平均色度抽样 + 标准 IJG 量化表（档位直接沿用 Pillow 表）。单张真实插图编码 **80.6 → 26.3 ms**；4 本真实轻小说实录：JPEG 字节为 Python 的 **1.078×**，参考 PSNR **−0.25 dB**（2.1.1 为 −1.20 dB）、SSIM **−0.00027**（2.1.1 −0.0031）；图片尺寸 72/72、EPUB 结构与文本逐字节一致。
- **移除 ffmpeg 后端**：图像处理全部内置，不再需要安装 ffmpeg；CLI 去掉 `--ffmpeg / --no-ffmpeg`，外部工具面板只保留 Calibre 与 PDF 组件；旧配置里的 `ffmpeg` 键读取时自动丢弃。
- **处理线程可选 1 / 2 / 4 / 8 / 16**：界面「输出」卡片头部新增「线程」分段控件（默认 8），CLI 新增 `--workers`。4 本真实轻小说耗时：2 线程 3.51 s、4 线程 2.68 s、**8 线程 2.18 s**（旧版默认 ffmpeg 路径约 6.95 s）。
- **分层抽样快速复测**：新增覆盖全部 10 类语料的确定性抽样测试（21 本 / 44 例，含漫画旋转），8 线程约 15 s、与 Python 基线零差异；完整语料套件保留为发版前验证。
- **验收**：默认测试 264 项通过（另 9 项真实语料 ignored）；真实语料全量套件零差异；打包隔离验收 26/26；可见窗口冒烟 95/95 + 托盘 / 任务栏 19/19。

## 2.1.1 更新：Apple 风格界面重设计

- **Apple 风格主题**：更克制的浅灰蓝底 + 纯白大圆角卡片（18px）+ 细分隔线；文本层级（主/次/弱）对比度提升；标题与关键数字改为半粗体（Segoe UI Bold + 微软雅黑 Bold）。
- **修复未选中控件发暗/看不清**：混合颜色时误把预乘 alpha 当普通通道，导致未选中输出选项呈深灰、文字几乎不可见；已修正，未选中选项为浅灰底深色字，悬停高亮，选中为强调蓝 + 白字。
- **控件重绘**：Apple 灰底胶囊次要按钮、带阴影的蓝色主按钮、绿色开关（滑块动画）、白色圆钮滑杆（悬停放大）、分段控件蓝色滑块（0.16s 滑动）、弹窗 / Toast / 磁贴淡入与位移。

## 2.1 更新：画质对齐、性能与界面

- **内置 JPEG 画质对齐 v1.4**：重标定编码档位（v2.2 已被 jpeg-encoder 方案取代）。
- **ffmpeg 调用修复**（随后在 2.2 中整体移除外部 ffmpeg 方案）。
- **内置处理提速**：SIMD Lanczos3（`fast_image_resize`）+ 已压缩媒体 Stored 打包。
- **界面**：选中态改实心强调色 + 白字；新增分段滑块、开关、悬停、输出磁贴、Toast、模态弹窗动画。

## 2.0 更新：Rust 原生重写

- **原生界面（egui / eframe）**：浅 / 深 Liquid Glass 主题，Win10 标题栏同步暗色；漫画 / 轻小说两模块、目标面板、轻小说标定测试页与截图识别、输出三模式、日志、Toast / 模态弹窗。
- **单文件 EXE**：Windows GUI 子系统（无控制台）、静态 CRT、内嵌 PDFium；中文系统字体回退（微软雅黑 / 等线 / 黑体）。
- **系统集成**：拖放 / 命令行带路径、单实例交接、窗口与 EXE 图标、快捷键、**任务栏进度条**、**托盘图标 / 菜单 / 后台完成气泡**。
- **无头 CLI**：便携包附带 `mrz-cli.exe`（`scan` / `preview` / `apply` / `--selftest`）。
- **配置兼容**：与 v1.x 共用 `%APPDATA%\MangaResize\config.json`；机型库 10 品牌 / 94 项与自定义机型迁移一致。
- **验收**：真实语料全量零差异；打包隔离验收 26/26；可见冒烟 95/95 + 托盘 / 任务栏 19/19。

### 已知差异（相对 v1.4）

- 输出图片编码字节不同（尺寸 / 结构 / 文本一致）；不内嵌中文字体；未签名；暂未提供自定义机型界面（既有配置仍读取）。

**Full Changelog**: https://github.com/yesloli/eink-manga-resize/compare/v1.4...v2.2.0
