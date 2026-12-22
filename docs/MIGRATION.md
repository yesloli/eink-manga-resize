# 迁移、并行安装与切换清单（v1.x Python → v2.0 Rust）

> 适用：从 v1.x（经典版 / Studio 版 Python）升级到 v2.0（Rust 原生单文件 EXE）。
> 原则：**v2.0 不自动替换你桌面上的任何旧版程序，也不修改默认文件关联**；两版可并行，随时可回退。

## 1. 两版差异一览

| 项目 | v1.x（Python） | v2.0（Rust） |
|---|---|---|
| 程序 | 经典版 Tkinter / Studio（WebView2 + .NET） | `mrz-gui.exe`（原生单文件） |
| 配置 | `%APPDATA%\MangaResize\config.json` | **同一文件**（23 个共用键 + Rust 专属 `workers`；旧 `ffmpeg` 键自动忽略） |
| 自定义机型 | 经典版写入 `custom_devices` | 读取并保留该键（暂未提供编辑界面） |
| 工具路径 | `ffmpeg` / `calibre` 键 | 仅读取 `calibre`（环境面板可修改）；v2.2 起不再使用 `ffmpeg` |
| 输出规则 | 三模式、`_H高` / `_H屏` 后缀 | 完全一致 |
| 外部依赖 | Python 打包内置；Studio 需 WebView2 + .NET | 仅系统 DLL；图像处理全部内置（v2.2 起无 ffmpeg）；MOBI/AZW3 需 Calibre |

## 2. 并行安装（推荐先这样做）

1. 下载 `eink-manga-resize-v2.0-windows-x64.exe`（或便携 zip），放到任意文件夹，例如
   `%LOCALAPPDATA%\Programs\MangaResizeV2\mrz-gui.exe`。
2. 双击运行。首次启动会读取现有 `%APPDATA%\MangaResize\config.json`（包含机型、工具路径、自定机型）；
   环境面板可确认 Calibre / PDFium 状态，并按需手动指定 Calibre 路径。
3. 把 v2.0 快捷方式放到桌面或固定到任务栏；**旧版 Studio / 经典版保持原样**。
4. 两版都可处理同一批书，但建议不要同时处理同一本文件（覆盖输出会互相竞争）。配置写入是「最后写入者生效」，
   改完参数后切回另一版时，注意重新打开或确认当前参数。

## 3. 替换默认 Studio 的步骤（由你手动决定，节点不自动执行）

> 适用于确认 v2.0 稳定后，想让它成为日常主程序时。

1. **备份旧版**：把桌面「墨水屏阅读器点对点适配」目录里的旧 EXE 重命名（如加 `.bak-v14`）或移动到 `backup\`。
2. 把 `mrz-gui.exe` 复制到桌面常用目录，改名为你习惯的名称（或保留 `mrz-gui.exe`），更新快捷方式指向。
3. 如果旧版 EXE 仍在原位置并占用同名快捷方式，先删除/改名旧快捷方式再建立新快捷方式。
4. 需要文件关联时（可选，拖入文件用法不需要）：以当前用户运行
   `tools\register_file_associations.ps1 -ExePath "<v2.0 的 exe 路径>"`。
   脚本仅登记 HKCU「打开方式」列表，不改默认；然后在资源管理器右键 `.epub` → 打开方式 → 选择其他应用 →
   `MangaResizeRust (native GUI)` → 勾选「始终使用此应用」。撤销用 `-Unregister`。
5. 旧的 Python 版程序可以不删，留作回退；`v1.4` 的 Release 下载保持不变。

## 4. 回退方法

- **程序回退**：关闭 v2.0 → 把之前改名/移动的旧版 EXE 改回原位（或重新运行 `v1.4` 下载的 EXE）。旧版文件未被修改。
- **配置回退**：v2.0 写的 `config.json` 与 v1.x 同结构（键名、取值范围兼容；未知的新键会被旧版忽略，保存时会按旧版默认清洗）。
  如需完全恢复旧配置，可把升级前备份的 `config.json` 复制回 `%APPDATA%\MangaResize\config.json`。
  建议在首次切换前手动复制一份 `config.json.bak-v14`。
- **缓存清理**：`%LOCALAPPDATA%\MangaResize\runtime\` 是 v2.0 的 PDFium 缓存，删除安全，下次用时自动重建。
- **注册表**：若运行过关联脚本，用 `-Unregister` 撤销；不运行则无任何注册表改动。

## 5. 已知限制 / 回退触发条件

- 内置处理速度：v2.2 起 4 本真实轻小说 2 线程 3.51 s、8 线程 2.18 s（Python 5.18 s）；处理线程可在「输出」卡片选 1/2/4/8/16。
- 内置编码字节与 Pillow 不同：v2.2 JPEG 体积约 1.078×、PSNR −0.25 dB、SSIM −0.00027；尺寸、EPUB 结构、文本与非图片条目一致。
- 不内嵌中文字体，依赖系统安装的微软雅黑 / 等线 / 黑体。
- 未签名，可能有 SmartScreen 提示；无安装器、无自动更新。
- 未提供自定义机型编辑界面（配置中的既有自定义机型仍被读取）。
- 若遇到旧版能处理而 v2.0 异常的书：保留原文件，直接回退到 v1.4，并将样本与现象反馈（不覆盖原文件时可用输出目录模式保留现场）。

## 6. 最终切换检查清单

- [ ] 已把 v2.0 的 exe 与旧版分开放置，旧版可随时启动（回退路径验证过）
- [ ] 已备份 `%APPDATA%\MangaResize\config.json`（例如复制为 `config.json.bak-v14`）
- [ ] v2.2 启动后环境面板显示 Calibre（按需）/ PDFium 正常
- [ ] 用 1–2 本真实漫画与轻小说跑「预演扫描」→「开始处理」，确认输出在同目录副本 / 指定目录下正常
- [ ] 轻小说：标定测试页 / 截图识别或手动版心 已确认；原地覆盖有二次确认
- [ ] 已确认已知限制（速度、未签名、字体）可接受
- [ ] 若设置文件关联：右键「打开方式」已选 `MangaResizeRust (native GUI)`；不需要则保持不注册
- [ ] 可选：从桌面移除旧版快捷方式（旧 EXE 文件保留在备份目录）

## 7. 参考

- v2.0 源码与说明：本仓库 `main` 分支 · [README.md](../README.md)
- v1.4 Python 源码 / 说明：`v1.4` tag 或 `v1-legacy` 分支上的 `README.md`
- 命令行批量用法：`mrz-cli.exe --help`（便携 zip 中附带）
