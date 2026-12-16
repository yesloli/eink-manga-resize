<!--
Release 正文模板：softprops/action-gh-release 直接读这个文件（body_path）。
发新版本前把「本版本要点」整段换成新内容，下面的下载说明不用动。
-->

## 下载哪个？

| 版本 | 文件 | 大小 | 运行环境 |
|---|---|---|---|
| **经典版**（Tkinter） | `eink-manga-resize-v1.4-windows-x64.exe` | 约 25 MB | **无额外运行时依赖**，双击即用 |
| **Studio 版**（新界面） | `eink-manga-resize-studio-v1.4-windows-x64.exe` | 约 15 MB | **需要下面两个系统组件** |

### ⚠ Studio 版需要两个依赖（缺一不可）

- **Microsoft Edge WebView2 Runtime** —— 用于渲染 Studio 界面（Win10 1809+ / Win11 通常随 Edge 自带）
- **.NET Framework 4.7.2 或更高** —— 用于 WinForms 宿主与 pythonnet 桥接（Win10 1903+ / Win11 一般自带 4.8）

正常的 Windows 10 / 11 一般已经自带这两项，不用额外安装。精简版、长期不更新的系统如果缺失：
Studio 启动时会弹窗说明缺的是哪一个，并可直接打开官方下载页；也可以改用**经典版**——经典版不依赖
WebView2 与 .NET，任何 Win10/11 都能直接运行。

程序内的界面名是「墨水屏阅读器点对点适配」（Studio 版标题带 `· Studio`）。两个版本共用同一套处理引擎
和同一份配置文件（`%APPDATA%\MangaResize\config.json`），可以并存，想用哪个开哪个。

处理 MOBI / AZW3 需要另外安装 [Calibre](https://calibre-ebook.com/download_windows)；
处理 EPUB / ZIP / CBZ / PDF 不需要任何额外工具。

首次运行如遇 SmartScreen 提示，选「更多信息 → 仍要运行」——单文件 EXE 未做代码签名，属正常现象。

---

## 1.4 更新

### 新增：Studio 新界面（Liquid Glass 风格）

- 独立入口 `manga_resize_studio.py` + `studio/`：自写 WinForms + WebView2 宿主（不依赖 pywebview），
  原生 HTML/CSS/JS 前端；扫描、判定、重采样全部复用同一套 `resize_core` / `novel_core` / `readers_db`。
- 界面：极光渐变底 + 半透明玻璃面板 + 悬浮胶囊顶栏/操作栏；浅色 / 深色两套主题（切换时同步 Windows 标题栏）；
  左侧概览卡片 + 文件列表 + 可折叠日志，右侧单页检查器（目标设备 / 横跨页旋转 / 渲染 / 输出全在一列）。
- 轻小说屏幕与版心可视化、输出三模式与实时文件名预览、原地覆盖二次确认、Calibre 缺失提示、拖放、Toast。
- 启动自检：缺 .NET Framework 4.7.2+ 或 WebView2 Runtime 时弹原生提示框说明缺什么、给下载页，并提示可改用经典版。
- 单文件 EXE 约 14.9 MB；暂缺「自定机型管理界面」和「手动指定 ffmpeg / Calibre 路径」入口
  （这两项仍是经典版专属，Studio 会读取经典版写入的自定机型与工具路径）。

### 经典版：审美升级

- 配色与 ttk 样式换成 Apple 浅色调（`#f5f5f7` 底、白卡片、`#007aff` 系统蓝）；
- 按钮改浅灰填充 + 描边，选中的「漫画 / 轻小说」与「目标 / 输出」页签为实心蓝 + 白字，一眼可辨。

### 修复与改进（两版共用引擎）

- **Pillow 回退路径此前不吃质量参数**：永远按 JPEG quality 95 编码。现在按档位映射
  （`PILLOW_QUALITY`：1→96 … 8→65），默认档位 q=2 的输出体积与 ffmpeg `-q:v 2` 基本一致。
- **扫描结果新增「未识别」列**（轻小说模式）：包内有、但没被任何页面规则或 OPF 封面认领的图片数，
  排除 `__MACOSX/` 与 `._*` 资源叉，把漏网盲区显性化。
- README 中关于 ffmpeg / Pillow 速度的措辞按实测更正。

### 构建与发布

- GitHub Actions 现在同时打包两个版本，Release 附件为
  `eink-manga-resize-v1.4-windows-x64.exe`（经典版）与 `eink-manga-resize-studio-v1.4-windows-x64.exe`（Studio 版），
  打包后都会跑无头自检。

全部历史更新见 [CHANGELOG.md](https://github.com/yesloli/eink-manga-resize/blob/main/CHANGELOG.md)。
