# 参与贡献

感谢愿意搭把手。这个项目最缺的不是代码，而是**准确的设备参数**。

## 最有价值的贡献：校正机型参数

内置机型库在 `readers_db.py`，格式如下：

```python
# (型号, 宽, 高, 英寸, ppi, 参数是否可靠, 备注)
("Ocean 3 Plus", 1440, 1920, 8.00, 300, True, "8 英寸"),
```

约定：

- **分辨率一律写竖屏**，即 `w = 短边`、`h = 长边`。官方常写 `1872×1404`、`1980×2640` 这种长边在前的顺序，本表统一记为 `1404×1872`、`1980×2640`
- **彩屏机型填黑白层分辨率**。彩色层 PPI 减半，但图片仍按黑白层像素 1:1 呈现
- **拿不准就把第 6 项写 `False`**，界面会显示「参数待核」，不会假装确定

自检方法：对角线像素 ÷ 英寸 应该约等于标注的 ppi。

```python
import math, readers_db
math.hypot(1440, 1920) / 8.00   # → 300.0，与 300 ppi 吻合
```

偏差超过 6% 基本可以确定有一项写错了。

如果你手上有设备，更简单的路径是：主界面「管理型号…」→ 选中型号 → 按实际值改 → 把改后的数字发到 issue。我会同步进 `readers_db.py`。

## 提 issue

- **参数错误**：请附品牌、型号、分辨率、屏幕尺寸，最好有官网或包装背面的照片
- **格式处理失败**：请说明格式、设备型号、文件大概多大、日志窗口里的报错原文。能提供样本文件最好（注意不要上传有版权的完整书籍，截取几页即可）
- **功能建议**：先说清使用场景，比说"希望支持 XX"有用得多

## 提 PR

- 改代码前建议先开 issue 说明意图，避免方向不一致白做
- 提交前请确认 `python -m py_compile manga_resize.py resize_core.py novel_core.py readers_db.py manga_resize_studio.py studio/backend.py studio/host.py studio/preflight.py` 通过
- 涉及处理逻辑的改动，请在 PR 描述里写清如何验证的（用了什么格式、多少页、输出尺寸是多少）
- 代码风格：跟随现有代码，注释用中文，解释**为什么**这么写而不是**做了什么**

### 几个容易踩的坑

- **不要在 ffmpeg 的 `-vf` 里用 `zscale`**，它在 4:2:0 像素格式上会直接报错
- **EPUB 的 `mimetype` 必须是 zip 里第一条且用 STORED（不压缩）**，否则阅读器直接判为非法
- **改写 SVG 页面时 `viewBox` 和 `<image width height>` 要一起改**，只改一个的话图会缩在角落里
- **输出文件不要直接覆盖**，统一走 `resize_core._commit()` 的临时文件 + 原子替换，否则中途失败会丢原件
- **截图调试时不要在 Tk 回调里 `time.sleep`**，事件循环被阻塞会导致 ttk 原生控件（Radio/Check）来不及重绘，`PrintWindow` 抓到空白

## 开发环境

```bash
pip install -r requirements-dev.txt
python manga_resize.py                # 直接跑
python build_icon.py                  # 重新生成图标
pyinstaller --noconfirm --clean manga_resize.spec
```

`build_icon.py` 需要一款带「漫」字的中文字体。脚本会按顺序查找 Windows/macOS/Linux 的常见路径，都找不到时读环境变量 `MRZ_FONT`。
