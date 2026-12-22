# GUI 冒烟脚本（需要真实窗口，运行前请确认）

两个脚本基于 `wlib.py`（SendInput 真实键鼠输入 + Win32 窗口枚举 + `MRZ_GUI_HITMAP_DUMP` 状态快照 + 截屏）。

## 1. `visible_smoke_31_33.py`（窗口 / 对话框 / 快捷键 / 弹窗 / 工具环境，95 项）

```bash
# 被测 exe：默认 target/debug/mrz-gui.exe，可用 MRZ_GUI_EXE 指定（建议 release/打包版）
MRZ_GUI_EXE=dist/mrz-portable-win64-0.1.0/mrz-gui.exe \
MRZ_SMOKE_SHOTS=/tmp/mrz-shots \
  python tools/gui_smoke/visible_smoke_31_33.py
```

- 使用真实文件 / 文件夹 / 保存 / 选图 / 选 EXE 对话框与 SendInput；**会移动鼠标、抢焦点并截屏**。
- 真实 `%APPDATA%\MangaResize\config.json` 开头备份、结束恢复；收件箱 / 临时文件在独立运行目录。
- 环境面板选择步骤需要系统有 Calibre（`ebook-convert.exe`，可用 `MRZ_CALIBRE` 指定）；v2.2 起不再使用 ffmpeg；部分步骤通过 `MRZ_PROBE_ROOT` 空沙箱模拟工具缺失。
- 不会打开浏览器、资源管理器或写注册表（Calibre 下载页按钮不点击）。

## 2. `visible_smoke_tray_taskbar.py`（任务栏进度 + 托盘，19 项）

```bash
MRZ_GUI_EXE=dist/mrz-portable-win64-0.1.0/mrz-gui.exe \
MRZ_SMOKE_TRAY_SHOTS=/tmp/mrz-tray-shots \
  python tools/gui_smoke/visible_smoke_tray_taskbar.py
```

- 隔离 `APPDATA`；生成合成 96 / 32 页漫画 EPUB，内置编码器处理；全屏截图与任务栏 / 右下角裁剪。
- 覆盖：托盘溢出面板图标可见、左键回调恢复最小化窗口、右键菜单 `显示主窗口` / `退出`、任务栏绿条 / 停止黄条 / 完成后清除、后台完成托盘气泡、退出码 0。
- 托盘左键 / 右键通过投递 Shell 等价回调消息驱动（不是物理点托盘图标）；Win10 新托盘图标默认在溢出面板。
- 依赖 Python + Pillow（`ImageGrab`）。

注意：可见窗口、弹窗、托盘 / 通知、截屏、真实拖放会抢焦点——只在你确认后才运行。
