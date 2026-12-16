# -*- coding: utf-8 -*-
"""生成 Studio 版图标（顶栏标记同款：渐变圆角方块 + 白色阅读器轮廓）。

用法：
    python studio/make_icon.py            # 输出 studio/studio.ico
小尺寸（<=32px）自动用加粗简化画法，避免细线和圆点糊成一团。
"""
import os
import sys
from PIL import Image, ImageDraw, ImageFilter

HERE = os.path.dirname(os.path.abspath(__file__))
OUT = os.path.join(HERE, "studio.ico")

S = 1024  # 母版尺寸，随后 Lanczos 缩到各档
C1 = (81, 88, 216)     # #5158d8
C2 = (124, 108, 245)   # #7c6cf5
SIZES = [(16, 16), (24, 24), (32, 32), (40, 40), (48, 48), (64, 64), (96, 96), (128, 128), (256, 256)]


def _bg_gradient(size=S):
    """对角渐变 + 左上柔光。小图先算 256 再放大，省时且无色带。"""
    n = 256
    base = Image.new("RGB", (n, n))
    px = base.load()
    for y in range(n):
        for x in range(n):
            t = (x + y) / (2.0 * (n - 1))
            t = t * t * (3 - 2 * t) * 0.35 + t * 0.65
            px[x, y] = (
                int(round(C1[0] + (C2[0] - C1[0]) * t)),
                int(round(C1[1] + (C2[1] - C1[1]) * t)),
                int(round(C1[2] + (C2[2] - C1[2]) * t)),
            )
    base = base.resize((size, size), Image.LANCZOS).convert("RGBA")
    # 左上柔光
    glow = Image.new("L", (size, size), 0)
    gd = ImageDraw.Draw(glow)
    gd.ellipse((-int(size * 0.35), -int(size * 0.45), int(size * 0.72), int(size * 0.58)), fill=64)
    glow = glow.filter(ImageFilter.GaussianBlur(size * 0.12))
    white = Image.new("RGBA", (size, size), (255, 255, 255, 0))
    white.putalpha(glow)
    base = Image.alpha_composite(base, white)
    return base


def _round_mask(size=S, radius=None):
    radius = int(size * 0.226) if radius is None else radius
    m = Image.new("L", (size, size), 0)
    ImageDraw.Draw(m).rounded_rectangle((0, 0, size - 1, size - 1), radius=radius, fill=255)
    return m


def _rline(d, p1, p2, width, fill):
    """带圆头的粗线。"""
    d.line([p1, p2], fill=fill, width=width)
    r = width / 2.0
    for (x, y) in (p1, p2):
        d.ellipse((x - r, y - r, x + r, y + r), fill=fill)


def _glyph_layer(simple=False):
    """白色阅读器图标，带轻微投影。"""
    layer = Image.new("RGBA", (S, S), (0, 0, 0, 0))
    d = ImageDraw.Draw(layer)
    white = (255, 255, 255, 255)
    if simple:
        box = (250, 150, 774, 874)
        radius = 150
        sw = 88
        d.rounded_rectangle(box, radius=radius, outline=white, width=sw)
        _rline(d, (388, 372), (636, 372), 80, white)
        d.ellipse((512 - 78, 650 - 78, 512 + 78, 650 + 78), fill=white)
    else:
        box = (262, 158, 762, 866)
        radius = 136
        sw = 72
        d.rounded_rectangle(box, radius=radius, outline=white, width=sw)
        _rline(d, (378, 318), (646, 318), 58, white)
        _rline(d, (378, 448), (560, 448), 58, white)
        d.ellipse((512 - 58, 700 - 58, 512 + 58, 700 + 58), fill=white)

    # 投影：把字形 alpha 模糊后垫在黑底下
    alpha = layer.split()[3]
    shadow = Image.new("RGBA", (S, S), (0, 0, 0, 0))
    shadow_a = alpha.filter(ImageFilter.GaussianBlur(18))
    shadow_a = shadow_a.point(lambda v: int(v * 0.30))
    shadow.paste((17, 24, 60, 255), (0, 20), shadow_a)
    return Image.alpha_composite(shadow, layer)


_MASTER = {}


def master(simple=False):
    if simple not in _MASTER:
        bg = _bg_gradient(S)
        icon = Image.alpha_composite(bg, _glyph_layer(simple))
        mask = _round_mask(S)
        icon.putalpha(mask)
        _MASTER[simple] = icon
    return _MASTER[simple]


def frame(size: int) -> Image.Image:
    src = master(simple=size <= 32)
    return src.resize((size, size), Image.LANCZOS)


def build(out=OUT):
    frames = [frame(sz) for sz, _ in SIZES]
    by_size = {f.size: f for f in frames}
    base = by_size[(256, 256)]
    append = [by_size[s] for s in SIZES if s != (256, 256)]
    base.save(out, format="ICO", sizes=SIZES, append_images=append)
    return out


if __name__ == "__main__":
    p = build(sys.argv[1] if len(sys.argv) > 1 else OUT)
    print("icon:", p, os.path.getsize(p), "bytes")
