<div align="center">
  <img src="assets/app_preview.png" width="108" alt="logo">
  <h1>墨水屏阅读器点对点适配</h1>
  <p><b>把漫画整页与轻小说插图重采样到你设备的物理分辨率，让阅读器不再插手缩放</b></p>
  <p>
    <img alt="license" src="https://img.shields.io/badge/license-MIT-green">
    <img alt="python" src="https://img.shields.io/badge/python-3.10%2B-blue">
    <img alt="platform" src="https://img.shields.io/badge/platform-Windows%2010%20%7C%2011-lightgrey">
  </p>
</div>

![Studio 新界面 · 漫画模式](assets/screenshots/studio-comic.png)

> 同一套处理引擎，两个界面版本：**经典版**（Tkinter，无需任何额外运行时依赖）与 **Studio**（Liquid Glass 新界面，需要 WebView2 Runtime + .NET Framework 4.7.2+）。详见 [两个界面版本](#两个界面版本)。

---

## 它解决什么问题

墨水屏阅读器显示图片时（漫画整页、轻小说插图都算），如果分辨率和屏幕对不上，阅读器就得自己做缩放。而阅读器用的往往是**最近邻**或**双线性**这类廉价算法，在只有黑白灰的墨水屏上，代价很直观：

- **图片比屏幕小** → 放大后线条边缘出现阶梯状锯齿，网点糊成一团灰
- **图片比屏幕大** → 压缩后细线断裂、网点出现摩尔纹，反而更脏

解决办法很简单：**在电脑上先把图重采样到正好等于屏幕的像素数**。阅读器拿到 1:1 的图就不需要动它，直接按像素点对点显示，锯齿和摩尔纹自然消失。

这个工具做的就是这件事——批量、自动化、支持主流电子书格式。它还会连 EPUB 内部的尺寸声明一起改（否则阅读器仍会把图缩回去），并且针对漫画和轻小说分别用两套逻辑：漫画整页贴屏幕，轻小说插图贴版心。

## 功能

- **两种模式**：漫画 / 轻小说，各自一套处理逻辑，互不干扰
- **格式覆盖**：EPUB / ZIP / CBZ / PDF / MOBI / AZW3 / AZW —— 直接吃原始文件，输出同格式
- **机型自动匹配**：内置 **10 个品牌 / 94 项** 的真实屏幕参数（2026-12 更新：新增今年新机，移除 Kindle / iPad / PocketBook / reMarkable / 索尼 / 安卓通用占位），品牌与型号按名称排序；同系列且分辨率、尺寸、ppi 完全相同的多代机型合并为一项（如 `Ocean 2 / Ocean 3 / ... / Ocean 6 Turbo`）
- **手动指定**：也可以直接填自己的屏幕宽高
- **不裁切**：等比撑满，画面永远完整，绝不切开或切掉
- **横跨页优化**（可选）：宽幅跨页自动转 90°，配合"把设备转过来看"，比捏合缩放舒服得多
- **轻小说专用标定**：从一张设备截图自动量出屏幕分辨率和版心宽度
- **文字书保护**：漫画模式下自动识别纯文字书并跳过，避免改坏版心
- **参数记忆**：品牌、型号、输出方式、算法、窗口位置全部记住，下次打开即上次状态
- **拖拽导入**：文件可以直接拖进窗口，也可以拖到 EXE 图标上打开
- **两个界面版本**：经典版（Tkinter，零运行时依赖）与 Studio（Liquid Glass 新界面，浅 / 深主题），处理引擎与配置完全共用
- **未识别图片可见**：轻小说扫描多出一列「未识别」，包内有但没被任何页面规则 / 封面认领的图片不再静默遗漏
- **单文件 EXE**：免安装，不写注册表；经典版约 25 MB，Studio 约 15 MB

![Studio 新界面 · 轻小说模式](assets/screenshots/studio-novel.png)

## 两个界面版本

同一个处理引擎，两套界面，共用同一份配置文件（`%APPDATA%\MangaResize\config.json`），两条线并行发布、可同时安装，想用哪个开哪个。

| | 经典版（Tkinter） | Studio（新界面） |
|---|---|---|
| 下载文件 | `eink-manga-resize-v1.4-windows-x64.exe` | `eink-manga-resize-studio-v1.4-windows-x64.exe` |
| 外观 | Apple 浅色调工具风 | **Liquid Glass** 玻璃风格，浅色 / 深色主题，单页设置面板、概览卡片、胶囊控件 |
| 系统依赖 | **无**，单文件直接运行 | **需要两个依赖**：Microsoft Edge WebView2 Runtime + .NET Framework 4.7.2 及以上 |
| 体积 | 约 25 MB | 约 15 MB |
| 功能 | 全部功能，含自定机型管理、手动指定 ffmpeg / Calibre 路径 | 核心功能齐全（同一套引擎）；暂缺自定机型管理与手动工具路径入口（仍读取经典版写入的设置） |

- 想省事、机器是精简版 / 老系统：选**经典版**，不依赖 WebView2 与 .NET。
- 喜欢现代界面、系统是正常更新的 Win10 / Win11：选 **Studio**（见下方下载说明）。缺依赖时 Studio 启动会弹窗说明缺哪个并给下载页，也可以随时改用经典版。

![经典版 · 漫画模式](assets/screenshots/comic-target.png)

## 支持的格式

| 格式 | 处理方式 | 说明 |
|---|---|---|
| **EPUB** | 解包 → 缩放图片 → 改写 CSS/HTML 尺寸声明 → 重打包 | 保持 `mimetype` 为首条且不压缩 |
| **ZIP / CBZ** | 解包 → 缩放 → 重打包 | 保持原目录结构 |
| **PDF** | 优先提取页面内嵌原图再缩放，提取不到才整页渲染 | 输出按 72 dpi 写入，1 pt = 1 px |
| **MOBI / AZW3 / AZW** | 经 Calibre `ebook-convert` 往返 EPUB | 需要安装 Calibre；不会去硬改 PDB 二进制 |

> **为什么 MOBI/AZW3 要过 Calibre**
> 这两种格式的正文是压缩流，图片索引在 MOBI 头和 NCX 里交叉引用。直接改二进制会破坏 ATPH/NCX，轻则目录错乱，重则设备打不开。宁可多一步转换，也不产出坏文件。

EPUB 这一路有几个容易漏的点，这里都处理了：

- CSS 里的 `max-width` / `max-height`（不改的话，图放大了阅读器也会缩回去）
- XHTML 里的 `<meta name="viewport" content="width=…, height=…">`
- SVG 包裹页的 `viewBox` 和 `<image width height>`（日系轻小说和漫画常用这种结构）

## 快速开始

### 方式一：直接用 EXE（推荐普通用户）

1. 到 [Releases](../../releases) 下载最新的 EXE（下载后的文件名是英文的，双击运行后界面是中文），按需求二选一：
   - **经典版**：`eink-manga-resize-v1.4-windows-x64.exe`（约 25 MB，单文件直接运行，**不需要任何额外运行时依赖**）
   - **Studio 新版界面**：`eink-manga-resize-studio-v1.4-windows-x64.exe`（约 15 MB，**需要下面两个系统组件**）
2. **Studio 版的两个依赖**（缺一不可）：
   - **Microsoft Edge WebView2 Runtime** —— 用来渲染 Studio 界面。Windows 10 1809+ / Windows 11 只要装有新版 Edge 一般都已经自带；
     缺失时可以从 [微软官方页面](https://developer.microsoft.com/zh-cn/microsoft-edge/webview2/) 安装 Evergreen Runtime。
   - **.NET Framework 4.7.2 或更高** —— WinForms 宿主与 pythonnet 桥接需要。Windows 10 1903+ / Windows 11 一般自带 4.8；
     缺失时从 [微软官方页面](https://dotnet.microsoft.com/zh-cn/download/dotnet-framework) 安装。
   - 正常的 Windows 10 / 11 无需手动安装这两项。精简版系统如果缺失，Studio 启动时会弹窗明确告诉你缺的是哪一个，
     可直接打开官方下载页；也可以直接下载**经典版**（不依赖 WebView2 与 .NET，任何 Win10 / 11 都能直接运行）。
3. 双击运行。首次启动请让 Windows Defender 的 SmartScreen 选「更多信息 → 仍要运行」——单文件 EXE 没有代码签名，属于正常现象
4. 如果需要处理 MOBI / AZW3，先装 [Calibre](https://calibre-ebook.com/download_windows)；处理其余格式不需要

### 方式二：从源码跑

```bash
git clone https://github.com/yesloli/eink-manga-resize.git
cd eink-manga-resize

# 经典版
pip install -r requirements.txt
python manga_resize.py

# Studio 版（仅 Windows，同样需要系统已装 WebView2 Runtime 与 .NET Framework 4.7.2+）
pip install -r requirements-studio.txt
python manga_resize_studio.py
```

需要 Python 3.10 以上。想让缩放走 ffmpeg，把 ffmpeg 放进 PATH 即可；没装也能用 Pillow 跑，速度并不慢，只是 JPEG 体积会略大一些。

## 使用流程

1. **加文件** —— 点「添加文件」/「添加文件夹」，或者直接把文件拖进窗口
2. **等扫描** —— 表格会显示每个文件的图片张数、中位高度和状态判定（需放大 / 需缩小 / 点对点 / 文字版）
3. **选目标** —— 「自动匹配阅读器」选品牌和型号，或「手动指定」填宽高
4. **点开始处理** —— 完成后列表会自动刷新，状态变成「点对点」

## 缩放规则

只有一条规则，等价于「等比装进屏幕框，不裁切」：

```
缩放比 s = min(屏幕宽 / 图宽, 屏幕高 / 图高)
输出尺寸 = (图宽 × s, 图高 × s)
```

哪个方向先到边就由哪个方向决定，另一边等比留白。以 1440 × 1920 的屏幕为例：

| 原图 | 输出 | 结果 |
|---|---|---|
| 895 × 1280（普通单页） | 1342 × 1920 | 高度贴满，左右留白 |
| 1000 × 1000（方图） | 1440 × 1440 | 宽度贴满，上下留白 |
| 2000 × 1000（横跨页） | 1440 × 720 | 宽度贴满，上下留白 |
| 1342 × 1920（已适配） | 1342 × 1920 | 判定点对点，跳过不动 |

> 早先版本提供过「高度对齐 / 宽度对齐 / 完整适配」三个选项，后来发现加上溢出保护之后三者化简是同一个 `min()`，等于三个按钮一个行为，已合并为单一规则。

### 横跨页优化（可选）

勾选后，宽高比大于 1.15 的横向图片会先转 90°，再按竖图撑满整页——于是跨页能占到近乎整个屏幕，而不是被压成一条。旋转在缩放之前用 ffmpeg 的 `transpose` 滤镜一次完成，不会二次重采样。

触发条件（三者同时满足）：开关打开、目标是竖屏、图片宽 ≥ 高 × 1.15。

日漫跨页是右页在前，转过来后从下往上读；方向反了就换成「左转 90°」。

## 轻小说模式

轻小说不能套用漫画那套规则，因为**一本书里同时存在三种页面**，各有各的目标宽度：

| 页面 | 显示宽度 | 处理 |
|---|---|---|
| 插图页（独占一屏） | 屏幕宽 1440 | 等比贴满屏幕，宽图转 90° |
| 图集页（整页只有图，可能连排多张） | 屏幕宽 1440 | 每张都按插图页处理 |
| 混排页（图文同页） | **版心宽 1300** | 内嵌图缩放到正好满版心，排版结构一点都不动 |
| 纯文字页 | — | 不碰 |

插图既可能写成 `<img>`，也可能被 `<svg>` 包住（日系轻小说大量如此）。两种都会被处理——
只认 `<img>` 的话，一本 16 张插图的书可能只有封面被改到。

漫画模式那套「全局改 CSS + 全局改 viewport」在轻小说上会直接把版心改坏，所以这里是独立的处理链。改完每一页都会做结构校验：原本能解析的页面，改后解析不了就放弃这次改动并提示，绝不产出坏文件。

**跨页旋转**可以关掉，方向也能选顺/逆时针（默认开启、逆时针）。判断阈值是宽高比 1.35——4:3 的横插画不会被转，只有真正的跨页才转。

### 插图页为什么不再写 `<meta viewport>`

插图页的显示尺寸由图片自身决定：`<svg>` 的宽高对齐图片实际像素并显式声明
`preserveAspectRatio="xMidYMid meet"`，`<img>` 则去掉宽高属性，只留
`max-width / max-height / object-fit: contain`。

不写 viewport 是刻意的。部分阅读器（例如 Calibre 自带的查看器）见到 viewport 会把
整页当作固定版式、再撑满窗口；窗口比例一旦偏离图片比例，插图就会被非等比拉伸。
掌阅这类阅读器本来就会忽略 viewport，删掉它对真机没有影响。

### 屏幕与版心怎么填

不用选机型，直接填两个数：

- **屏幕宽高**：可以到「漫画」模块选好机型，把那里显示的分辨率抄过来
- **版心宽**：正文区的宽度，比屏幕窄（左右有页边距）

拿不准就点两个按钮：

1. **生成测试页** —— 产出一个 2.5 KB 的 EPUB，里面是一段说明文字 + 一块横版纯黑色块。拷进阅读器打开、翻到那页、截图
2. **从截图识别** —— 选那张截图，自动算出屏幕分辨率和版心宽度并填进去

标定页为什么必须做成 EPUB，而不是一张图片：图片查看器一律满屏显示，量出来永远等于屏幕宽，版心测不到。只有「书里的图」才会按版心宽度渲染。

> 实测掌阅 Ocean 3 Plus：截图 1440×1920，版心 **1300**（90.3%），左右留白各 70px。
> 注意别去量正文页的墨迹边界——页眉页脚的页边距往往比正文窄得多，会把版心量偏大。

### 与漫画模式的差别

| | 漫画 | 轻小说 |
|---|---|---|
| 目标 | 一个（屏幕） | 两个（屏幕 + 版心） |
| 判定依据 | 全书图片中位高度 | 逐页分类 |
| CSS 处理 | 全局改写 | 只在插图页改 viewport，混排页不碰 |
| 文字书 | 自动跳过 | 正是处理对象 |

## 输出方式

| 方式 | 结果 |
|---|---|
| 与源文件同目录，名字加后缀 | `A.epub` → `A_1920高.epub` |
| 放到指定目录 | 输出到指定目录，文件名同样加后缀 |
| 直接覆盖源文件（名字不变） | 原地替换，文件名一个字都不改 |

三种方式都是**先写临时文件、成功后再原子替换**。中途失败时原文件原样保留，不会出现"旧的删了新的没写成"。

原地覆盖不可逆，点击开始前会二次确认；已经点对点的文件会自动跳过，不会被无意义地重编码一遍。

## 机型库

内置 **10 个品牌 / 94 项**（2026-12 更新，按名称排序）：

| 品牌 | 型号数 | 品牌 | 型号数 |
|---|---:|---|---:|
| 掌阅 iReader | 17 | 科大讯飞 | 7 |
| 文石 BOOX | 26 | 海信 Hisense | 6 |
| Kobo | 12 | 墨案 moaan | 4 |
| 汉王 Hanvon | 13 | 大上 Dasung | 3 |
| 小米 / 多看 | 4 | 大我 BIGME | 2 |

品牌与型号均按名称排序（中文按拼音、英文按字母、数字按数值）。**同系列且分辨率、屏幕尺寸、ppi 完全相同的多代机型合并为一项**，型号名用 ` / ` 连接（如 `Ocean 2 / Ocean 3 / ... / Ocean 6 Turbo`、`Clara HD / Clara 2E / Clara BW / Clara Colour`）；含彩屏款的合并项在备注里标注「含彩屏款」，口径完全相同的旧配置会自动迁移到对应合并项。

> 2026-12 起移除了 **Amazon Kindle、Apple iPad、PocketBook、reMarkable、索尼 SONY** 以及「安卓平板 / 手机」通用占位；需要的话仍可通过「管理型号…」手动添加自定义机型。原「大我 Dasung」按正确的品牌名更正为「大上 Dasung」（Paperlike 系列），并新增「大我 BIGME」品牌（B7 / B7 Pro / B10）。

数据来源与核对方式（更新至 2026-12）：

- **掌阅 / 文石 / 汉王 / 科大讯飞 / 墨案 / 海信 / 大上 / 大我** —— 各品牌官网、发布会通稿、京东 / 天猫商品参数页，与 IT之家、einkCN 等媒体报道交叉核对
- **Kobo / 小米** —— 官网规格页与发布稿
- 2026 年新补入的机型包括：掌阅 Ocean 6 Turbo / Air 3 Pro 泊渊版、文石 Picco / Palma 3 / Note Mini C / Go 10.3（Gen II）/ Go Color 7（Gen II）、汉王 M10C 二代 / M10 Max / M6 Pro、科大讯飞 AINOTE2 / Fika / 起点联名阅读器 Pro、墨案迷你阅 Ultra、海信 Hi Reader 2026 纪念版 / A10 系列、大我 BIGME B7 / B7 Pro / B10

每条都过了「对角线像素 ÷ 英寸 ≈ 标注 ppi」的一致性校验，偏差超过 6% 会报警。仍有 **13 个型号**存在批次差异或官方未公开像素值，标记为 `certain=False`，界面会显示橙色提示「该型号参数待核，建议以设备实测为准」。

**参数不对？** 主界面「管理型号…」里可以直接改任意型号或新增自己的设备，改完立刻生效并记住，不需要改代码。

## 外部依赖

| 依赖 | 用途 | 是否必需 |
|---|---|---|
| **ffmpeg** | 高质量缩放（swscale + spline），并发处理，JPEG 体积更小 | 可选。缺失时自动退回 Pillow（速度不慢，JPEG 体积略大） |
| **Calibre** | MOBI / AZW3 往返转换 | 仅这两种格式需要，其余格式无关 |
| **pypdfium2** | PDF 解析与渲染 | 仅 PDF 需要 |

程序启动时会在右上角显示三者的探测状态。找不到可以在「输出 → 外部工具」里手动指定路径，那里还有「重新检测」和「下载 Calibre」的入口。

### Studio 版额外系统依赖（仅 Studio 需要）

| 依赖 | 用途 | 缺失时 |
|---|---|---|
| **Microsoft Edge WebView2 Runtime** | 渲染 Studio 界面 | 启动弹窗说明缺哪个，可直接打开官方下载页，或改用经典版 |
| **.NET Framework 4.7.2 及以上** | WinForms 宿主与 pythonnet 桥接 | 同上 |

经典版不依赖这两项。正常 Windows 10 / 11 一般都自带；精简版系统或长期不更新的机器可能需要补装（或直接用经典版）。

## 常见问题

**Q：处理完体积变大了。**
正常。原文件可能用的是很低质量的 JPEG 或者更小的分辨率。本工具默认用质量 2（高保真）重新编码，想要小一点把「图像质量」调到 3，体积约省 15%，肉眼几乎看不出差别。再往上（4 以上）会在网点区出现块状噪点，不建议。

**Q：为什么有些文件被标成「文字版」跳过了？**
正文超过 2 万字的会被判定为纯文字书。本工具会改写整份 CSS 的 `max-width/max-height`，对文字书会造成版心崩塌，所以直接跳过。这个阈值写在 `resize_core.py` 的 `TEXT_LIMIT`。

**Q：勾了「覆盖已存在的输出文件」却没覆盖？**
先看日志。三种情况会分别打印：`覆盖已有输出`、`输出已存在，跳过（未勾选覆盖）`、`输出文件被占用，无法覆盖`。第三种是目标文件正被阅读器或资源管理器预览窗格打开着，关掉再试。另外注意输出名带目标高度后缀，换了型号就会生成 `_1696高` 这种新文件名，原来的文件自然不会被改动。

**Q：长条漫（比如 5:1）处理完变得很细？**
这是当前规则的固有限制。一张 5:1 的图要放进 3:4 的屏幕，等比不裁切的话只能缩到屏幕宽度的 27%，字会小到看不清。真正的解法是**按屏幕高度切分成多页**，但那样会改变页数、影响页码和目录锚点，所以没有默认开启。如果你手头条漫很多，可以提 issue 讨论。

**Q：支持 CBR / RAR 吗？**
不支持，需要 unrar 库。可以把 CBR 先转成 CBZ，本工具支持 CBZ。

**Q：会修改原文件吗？**
默认不会——输出名带后缀，原文件不动。只有主动选择「直接覆盖源文件」才会改写，且有二次确认。

**Q：配置文件在哪？**
`%APPDATA%\MangaResize\config.json`（Windows）。删掉即可恢复出厂设置。

## 从源码构建 EXE

```bash
pip install -r requirements-dev.txt -r requirements-studio.txt
python build_icon.py                                      # 重新生成经典版图标（可选，仓库里已有成品）
python studio/make_icon.py                                # 重新生成 Studio 图标（可选）
pyinstaller --noconfirm --clean manga_resize.spec         # 经典版 → dist/墨水屏阅读器点对点适配.exe
pyinstaller --noconfirm --clean manga_resize_studio.spec  # Studio 版 → dist/墨水屏阅读器点对点适配 Studio.exe
```

- 经典版打包配置里排除了 PyMuPDF 全家桶（会连 onnxruntime / numpy 一起拖进来，体积翻几倍），PDF 只依赖 pypdfium2。
- Studio 版打包配置自带 `studio/web` 前端、`studio/lib`（WebView2 互操作 DLL，已随仓库提交）、pythonnet 运行时与 pypdfium2，
  不依赖 pywebview；同时排除用不到的 AVIF 与 OpenSSL，单文件约 14.9 MB。

**自检**：两个 EXE 都内置了无头自检入口：

```bash
墨水屏阅读器点对点适配.exe --selftest report.txt [可选目录]
墨水屏阅读器点对点适配 Studio.exe --selftest report_studio.txt
```

经典版确认冻结后 ffmpeg / Calibre / pdfium / tkdnd 是否都在；Studio 版确认前端资源、图标、WebView2 DLL、宿主、后端引擎与机型库是否齐全。

## 项目结构

```
eink-manga-resize/
├── manga_resize.py             # 经典版入口（Tkinter）
├── manga_resize_studio.py      # Studio 入口（WinForms + WebView2）
├── resize_core.py              # 处理引擎：格式分派、尺寸规划、ffmpeg 并发、EPUB 改写
├── novel_core.py               # 轻小说处理链：四类页面判定、改写、标定
├── readers_db.py               # 机型数据库（10 品牌 / 94 项，按名称排序、同规格合并）
├── build_icon.py               # 经典版图标生成
├── manga_resize.spec           # 经典版 PyInstaller 配置
├── manga_resize_studio.spec    # Studio 版 PyInstaller 配置
├── requirements.txt            # 经典版运行时依赖
├── requirements-studio.txt     # Studio 源码运行 / 打包依赖
├── requirements-dev.txt        # 打包依赖（-r requirements.txt）
├── studio/
│   ├── backend.py              # 状态 / 线程 / 事件队列 / 给前端的 JSON API
│   ├── host.py                 # WinForms + WebView2 宿主
│   ├── preflight.py            # 启动环境自检（.NET / WebView2 缺失提示框）
│   ├── make_icon.py            # Studio 图标生成
│   ├── studio.ico
│   ├── lib/                    # WebView2 互操作 DLL（随仓库）
│   └── web/                    # 原生 HTML / CSS / JS（无构建）
└── assets/
    ├── app.ico
    ├── app_header.png
    └── screenshots/
```

引擎部分（`resize_core.py` / `novel_core.py` / `readers_db.py`）互相独立，`resize_core.py` 可以单独 import 当库用：

```python
import resize_core as core

target = core.Target(1440, 1920)
opts = core.Options(ffmpeg=core.find_ffmpeg(), rotate_spread=True)
core.process_file("in.epub", "out.epub", target, opts, log=print)
```

## 已知限制

- **仅保证 Windows 10/11**。代码里没有平台绑定的逻辑，理论上 Linux / macOS 也能跑，但未测试
- **长条漫会被压小**，见 FAQ
- **CBR / RAR 不支持**
- **MOBI/AZW3 依赖 Calibre**，无 Calibre 时这两种格式会被跳过并提示，不会产出坏文件
- 机型库有 13 个型号参数待核，靠社区校正
- **Studio 版需要两个系统组件**：Microsoft Edge WebView2 Runtime 与 .NET Framework 4.7.2+；精简版系统可能缺失（启动会弹窗提示，可改用经典版），不支持 Win7
- **Studio 版暂缺**自定机型管理界面与手动指定 ffmpeg / Calibre 路径入口（用经典版设置好即可生效）
- 单文件 EXE 无代码签名，首次运行会有 SmartScreen 提示

## 参与贡献

最需要帮忙的是**补充和校正机型参数**——如果你手上有设备，用「管理型号…」里的实际值对照一下，发现不一致就提 issue，附上品牌、型号、分辨率、屏幕尺寸即可。

欢迎 PR。改代码前建议先开 issue 说明意图，避免方向不一致。详见 [CONTRIBUTING.md](CONTRIBUTING.md)。

## 致谢

- 机型参数参考了 [bookfere.com](https://bookfere.com)、[太平洋产品报价库](https://product.pconline.com.cn/ebook/)、[eink-crop-studio](https://github.com/Estela-Zelin84/eink-crop-studio) 以及各厂商官网
- 缩放由 [FFmpeg](https://ffmpeg.org) 的 swscale 完成
- PDF 渲染用 [pypdfium2](https://github.com/pypdfium2-team/pypdfium2)（PDFium）
- MOBI/AZW3 转换用 [Calibre](https://calibre-ebook.com)

## License

[MIT](LICENSE)

---

<div align="center"><sub>English: A batch image resizer that rescales manga pages to your e-ink device's native resolution, so the reader never has to scale them itself. Supports EPUB / ZIP / CBZ / PDF / MOBI / AZW3, with a built-in database of 94 entries across 10 brands (models sharing the same series, resolution, size and ppi are merged). Two GUIs ship side by side: a classic Tkinter build with no runtime dependencies, and Studio (WinForms + WebView2, requires Microsoft Edge WebView2 Runtime and .NET Framework 4.7.2+). GUI in Chinese; code and comments are in Chinese too.</sub></div>
