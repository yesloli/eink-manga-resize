# 开发与验证工具

| 脚本 | 用途 |
|---|---|
| `package_release.py` | 构建 release 单文件 EXE（`bundled-pdfium`、静态 CRT、路径重映射）→ `dist/mrz-portable-win64-0.1.0/`、`.zip` 与 `manifest` |
| `verify_package_node34.py` | 打包产物隔离环境验收（PE 子系统、导入表、自检、CLI 处理 EPUB/PDF、GUI 隐藏载入、无屏幕可见窗口） |
| `register_file_associations.ps1` | 可选的当前用户「打开方式」登记（不改默认关联；`-Unregister` 撤销） |
| `gui_smoke/wlib.py` + `visible_smoke_31_33.py` | 真实可见窗口冒烟（窗口 / 对话框 / 快捷键 / 轻小说面板 / 弹窗 / 托盘等；会短暂打开真实窗口，运行前请确认） |
| `gui_smoke/visible_smoke_tray_taskbar.py` | 任务栏进度与托盘图标 / 菜单 / 气泡的可见冒烟（19 项） |
| `oracle/baselines/*.json` | 默认测试引用的对拍基线（由 Python v1.4 生成；与 `fixtures/` 一起提供） |

## 打包

```bash
python tools/package_release.py                # 构建 + 组装 + zip + manifest
python tools/package_release.py --skip-build   # 仅重新组装（复用 target/release）
python tools/verify_package_node34.py          # 可选：隔离验收
```

需要：Rust 1.95+、MSVC Build Tools + Windows SDK（`rc.exe`；验收另需 `dumpbin.exe`）、Python 3.10+（仅标准库）。
`package_release.py` 的产物位于 `dist/`（已 gitignore）；许可证清单通过 `cargo tree` 针对
`x86_64-pc-windows-msvc` 生成，并附带 `vendor/pdfium/licenses/` 与 MIT / Apache-2.0 全文。

## 真实语料对拍（可选）

8 项真实语料测试标记为 `#[ignore]`，需要本地准备测试库并通过环境变量指定目录：

```bash
export MRZ_CORPUS_ROOT=/path/to/测试样本         # 481 本（含 manifest.json）
export MRZ_LIGHT_CORPUS_ROOT=/path/to/日轻翻译   # 121 本（可选，部分轻小说对拍用）
cargo test -p mrz-core --test comic_scan_corpus -j 2 -- --ignored --nocapture --test-threads=2
```

不设环境变量时默认测试集仍完整通过（263 项）。基线 JSON 在 `tools/oracle/baselines/`，其中元数据里的路径已脱敏。
