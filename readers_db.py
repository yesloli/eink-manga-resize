# -*- coding: utf-8 -*-
"""
阅读器分辨率数据库 v3（2026-12 更新：排序与同规格合并）。

数据来源（2026-12 更新）
-----------------------
- 掌阅 / 文石 / 汉王 / 科大讯飞 / 墨案 / 海信 / 大上 / 大我：
        各品牌官网、发布会通稿、京东 / 天猫商品参数页，与 IT之家、einkCN 等媒体报道交叉核对
- Kobo / 小米：官网规格页与发布稿
- 2026 年新增机型已补入：掌阅 Ocean 6 Turbo、文石 Picco / Palma 3 / Note Mini C /
        Go 10.3（Gen II）/ Go Color 7（Gen II）、汉王 M10C 二代 / M10 Max / M6 Pro、
        科大讯飞 AINOTE2 / Fika / 起点联名阅读器 Pro、墨案迷你阅 Ultra、
        海信 Hi Reader 2026 纪念版 / A10 系列、大我 BIGME B7 / B7 Pro / B10
- 2026-12 起不再收录：Amazon Kindle、Apple iPad、PocketBook、reMarkable、索尼 SONY
        以及「安卓平板 / 手机」通用占位（本工具面向墨水屏阅读器，通用平板类目标意义不大）

排序与合并规则
--------------
- 品牌、型号都按名称排序：运行时用 Windows zh-CN 排序规则（中文按拼音、英文按字母、
  数字按数值），见 ``name_key()``，所以列表顺序不依赖本文件里的书写顺序。
- 同一系列、且分辨率 / 屏幕尺寸 / ppi 完全相同的多代型号合并为一行，
  型号名用 " / " 连接，例如「Ocean 2 / Ocean 3 / ... / Ocean 6 Turbo」。
  代表机型的最新配置以示区别：彩屏款在备注写「含彩屏款」，合并项里只要有一款参数待核
  就整体标 certain=False。旧版本配置里保存的单个型号名通过 ``LEGACY_NAMES`` 映射回合并项。

分辨率统一写成「竖屏」，即 w = 短边、h = 长边。官方常写 1872×1404、
1980×2640 这类长边在前的顺序，本表一律记为 1404×1872、1980×2640。

certain = True  参数可靠，可直接用
certain = False 存在批次差异或官方未公开像素值，建议以设备实测为准

彩屏机型填的是黑白层分辨率——彩色层 PPI 减半，但图片仍按黑白层像素 1:1 呈现。
"""

import ctypes
import re
import sys

# ---------------------------------------------------------------------------
# 品牌 -> 型号列表
# 每条: (型号, 宽, 高, 屏幕英寸, PPI, 是否可靠, 备注)
# 同系列同规格的多代型号已合并为一行（用 " / " 连接）
# ---------------------------------------------------------------------------

_RAW_BRANDS = {
    "Kobo": [
        ("Aura / Aura Edition 2",                 758, 1024,  6.00, 212, True, ""),
        ("Aura H2O / Edition 2",                 1080, 1440,  6.80, 265, True, ""),
        ("Aura One",                             1404, 1872,  7.80, 300, True, ""),
        ("Clara HD / Clara 2E / Clara BW / Clara Colour",  1072, 1448,  6.00, 300, True, "含彩屏款"),
        ("Elipsa / Elipsa 2E",                   1404, 1872, 10.30, 227, True, ""),
        ("Forma",                                1440, 1920,  8.00, 300, True, ""),
        ("Glo",                                   758, 1024,  6.00, 212, True, ""),
        ("Glo HD",                               1072, 1448,  6.00, 300, True, ""),
        ("Libra H2O / Libra 2 / Libra Colour",   1264, 1680,  7.00, 300, True, "含彩屏款"),
        ("Nia",                                   758, 1024,  6.00, 212, True, ""),
        ("Sage",                                 1440, 1920,  8.00, 300, True, ""),
        ("Touch / Mini",                          758, 1024,  6.00, 212, True, ""),
    ],
    "大上 Dasung": [
        ("Paperlike 13K",                        2400, 3200, 13.30, 300, True, ""),
        ("Paperlike 103",                        1404, 1872, 10.30, 228, True, ""),
        ("Paperlike HD",                         1650, 2200, 13.30, 200, True, ""),
    ],
    "大我 BIGME": [
        ("B7 / B7 Color / B7 Pro",               1264, 1680,  7.00, 300, True, "含彩屏款"),
        ("B10",                                  1860, 2480, 10.30, 300, True, "彩屏 Kaleido 3，2026，4G"),
    ],
    "海信 Hisense": [
        ("A5 / A5 Pro",                           720, 1440,  5.84, 276, True, ""),
        ("A7",                                    900, 1800,  6.70, 300, True, ""),
        ("A7 CC",                                1200, 1600,  6.70, 282, True, "彩屏"),
        ("A9",                                    824, 1648,  6.10, 300, True, ""),
        ("A10 Pro / A10 Ultra",                   824, 1648,  6.13, 300, True, "2026-08，5G 墨水屏手机；Ultra 带磁吸彩屏"),
        ("Hi Reader 2026 纪念版",                    900, 1800,  6.70, 300, True, "2026-03，经典复刻，手机造型"),
    ],
    "汉王 Hanvon": [
        ("Clear 6 / M6",                          758, 1024,  6.00, 212, True, ""),
        ("Clear 6 Pro / Pro+ / 二代",              1072, 1448,  6.00, 300, True, "二代 2026-09，纯平"),
        ("Clear 7 / Turbo+",                     1264, 1680,  7.00, 300, True, "Turbo+ 2025-07"),
        ("EA10",                                 1404, 1872, 10.30, 227, True, ""),
        ("M6 Pro",                               1072, 1448,  6.00, 300, True, "2026-11，录写本，带前光"),
        ("M10",                                  1860, 2480, 10.30, 300, True, ""),
        ("M10 Max",                              2400, 3200, 13.30, 300, False, "2026-11，13.3 英寸大屏；分辨率按 300ppi 推算"),
        ("M10C / M10C 二代",                       1860, 2480, 10.30, 300, False, "含彩屏款"),
        ("N6 Pro",                               1072, 1448,  6.00, 300, True, ""),
        ("N10",                                  1404, 1872, 10.30, 227, True, ""),
        ("N10 mini / 二代",                        1404, 1872,  7.80, 300, True, "二代 2026-01，减屏层"),
        ("N10 Pro 二/三代",                         1860, 2480, 10.30, 300, True, ""),
        ("S6",                                    600,  800,  6.00, 167, True, ""),
    ],
    "科大讯飞": [
        ("蝉翼 AINOTE2",                           1920, 2560, 10.65, 300, True, "2026-04，4.2mm 超薄"),
        ("起点联名阅读器 Pro",                          1264, 1680,  7.00, 300, True, "2026-10，7 英寸 Carta 1300"),
        ("阅读器 Fika",                              824, 1648,  6.13, 300, True, "2026-05，手机形态，4G"),
        ("智能办公本 Air",                            1404, 1872,  7.80, 300, False, "7.8 英寸"),
        ("智能办公本 MAX2",                           2400, 3200, 13.30, 300, True, "2026-02，13.3 英寸 300ppi"),
        ("智能办公本 X2",                             1404, 1872, 10.30, 227, True, ""),
        ("智能办公本 X3 / 智能办公本 X5 Pro",              1920, 2560, 10.65, 300, False, ""),
    ],
    "墨案 moaan": [
        ("inkPalm 5 / 5 Pro",                     720, 1280,  5.20, 282, True, "手机形态"),
        ("MIX7",                                 1264, 1680,  7.00, 300, False, ""),
        ("W7",                                   1404, 1872, 10.30, 227, False, ""),
        ("迷你阅 Ultra",                             824, 1648,  6.13, 300, True, "彩屏 Kaleido 3，2026-02"),
    ],
    "文石 BOOX": [
        ("Go 6",                                 1072, 1448,  6.00, 300, True, ""),
        ("Go 7",                                 1264, 1680,  7.00, 300, True, ""),
        ("Go 10.3 / Go 10.3（Gen II / Lumi）",     1860, 2480, 10.30, 300, True, ""),
        ("Go Color 7 / Gen II",                  1264, 1680,  7.00, 300, True, "彩屏，Gen II 2026"),
        ("Leaf 1 / Leaf 2 / Leaf 3 / Leaf 5 / Leaf 5+ / Leaf 5C",  1264, 1680,  7.00, 300, True, "含彩屏款"),
        ("Max Lumi / 2 / 3",                     1650, 2200, 13.30, 207, True, ""),
        ("Mira Pro",                             3200, 1800, 25.30, 150, False, "墨水屏显示器，横屏"),
        ("Note 1 / 2 / 3",                       1404, 1872, 10.30, 227, True, ""),
        ("Note Air 1 / Note Air 2 / Note Air 3 / Note Air 5",  1404, 1872, 10.30, 227, True, ""),
        ("Note Air 4C / Note Air 5C / Note Air 6 C",  1860, 2480, 10.30, 300, True, "含彩屏款"),
        ("Note Max",                             2400, 3200, 13.30, 300, True, ""),
        ("Note Mini C",                          1536, 2048,  8.52, 300, True, "彩屏 Kaleido 3，2026-09"),
        ("Note X2 / X3",                         1404, 1872, 10.30, 227, True, ""),
        ("Note X5 / X6",                         1860, 2480, 10.30, 300, True, ""),
        ("Note X5 mini",                         1404, 1872,  7.80, 300, True, ""),
        ("Nova 1 / Nova 2 / Nova 3 / Nova 5 / Nova Air / Nova Air 2",  1404, 1872,  7.80, 300, True, ""),
        ("Page",                                 1264, 1680,  7.00, 300, True, ""),
        ("Palma / Palma 2 / Palma 2 Pro / Palma 3",   824, 1648,  6.13, 300, True, "手机形态"),
        ("Picco",                                 480,  800,  3.97, 235, True, "2026-11，Linux 口袋机"),
        ("Poke 2 / Poke 3 / Poke 4 / Poke 5 / Poke 6 / Poke 7",  1072, 1448,  6.00, 300, True, ""),
        ("T10C+ / T13C",                         2400, 3200, 13.30, 300, False, "彩屏"),
        ("Tab Mini C",                           1404, 1872,  7.80, 300, True, "彩屏"),
        ("Tab Ultra",                            1404, 1872, 10.30, 227, True, ""),
        ("Tab Ultra C",                          1860, 2480, 10.30, 300, True, "彩屏"),
        ("Tab X",                                1650, 2200, 13.30, 207, True, ""),
        ("Tab X C",                              2400, 3200, 13.30, 300, True, "彩屏"),
    ],
    "小米 / 多看": [
        ("多看电纸书 Pro / 多看电纸书 Pro 2",              1404, 1872,  7.80, 300, False, ""),
        ("多看电纸书（初代）",                             758, 1024,  6.00, 212, False, "2019"),
        ("小米电纸书 7",                              1264, 1680,  7.00, 300, False, ""),
        ("小米电纸书 Note",                           1404, 1872, 10.30, 227, False, ""),
    ],
    "掌阅 iReader": [
        ("A6",                                   1072, 1448,  6.00, 300, True, ""),
        ("Air 3 Pro / 泊渊版",                      1440, 1920,  8.20, 293, True, "2026-08 默白（无前光）/ 2026-09 泊渊（带前光）"),
        ("C6",                                   1072, 1448,  6.00, 300, True, "彩屏"),
        ("Light 4C",                             1072, 1448,  6.00, 300, True, "彩屏"),
        ("Light（初代）/ Light 2 / 3 青春版 / Light 4 / Light 4 Turbo",   758, 1024,  6.00, 212, True, ""),
        ("Neo",                                   768, 1024,  6.00, 212, True, ""),
        ("Neo 2 / 2 Pro / Neo 3 / Neo 3 Pro / Neo 3 Ultra",  1072, 1448,  6.00, 300, True, ""),
        ("Ocean 2 / Ocean 3 / Ocean 4 / Ocean 4 Turbo / Ocean 4C / Ocean 5 / Ocean 5 Pro / Ocean 5C / Ocean 6 Pro / Ocean 6 Turbo",  1264, 1680,  7.00, 300, True, "含彩屏款"),
        ("Ocean 3 Plus / Ocean 4 Plus 典藏版",      1440, 1920,  8.00, 300, True, ""),
        ("Ocean（初代）",                            1072, 1448,  6.80, 265, False, "2019，6.8 英寸"),
        ("Smart / Smart 2 / Smart 3 / Smart 4 / Smart 5 / Smart X / Smart X Pro / Smart X2",  1404, 1872, 10.30, 227, True, ""),
        ("Smart 5 Pro / Smart 5C / Smart 6 Pro / Smart 6C Pro",  1860, 2480, 10.30, 300, True, "含彩屏款"),
        ("Smart X3 / Smart X5 Ultra",            1920, 2560, 10.65, 300, True, ""),
        ("T6",                                   1072, 1448,  6.00, 300, True, ""),
        ("Tango",                                 842, 1648,  6.13, 300, True, "手机形态"),
        ("Tango 2 / Tango 2 Pro",                 824, 1648,  6.13, 300, True, "手机形态"),
        ("Tango 2S",                              788, 1576,  5.84, 300, True, "手机形态，2026-09"),
    ],
}

# 旧型号名 -> 合并后的型号名（只列被合并过的条目，供旧配置迁移）
LEGACY_NAMES = {
    "Kobo": {
        "Aura": "Aura / Aura Edition 2",
        "Aura Edition 2": "Aura / Aura Edition 2",
        "Clara HD": "Clara HD / Clara 2E / Clara BW / Clara Colour",
        "Clara 2E": "Clara HD / Clara 2E / Clara BW / Clara Colour",
        "Clara BW": "Clara HD / Clara 2E / Clara BW / Clara Colour",
        "Clara Colour": "Clara HD / Clara 2E / Clara BW / Clara Colour",
        "Libra H2O": "Libra H2O / Libra 2 / Libra Colour",
        "Libra 2": "Libra H2O / Libra 2 / Libra Colour",
        "Libra Colour": "Libra H2O / Libra 2 / Libra Colour",
        "Elipsa": "Elipsa / Elipsa 2E",
        "Elipsa 2E": "Elipsa / Elipsa 2E",
    },
    "大我 BIGME": {
        "B7 / B7 Color": "B7 / B7 Color / B7 Pro",
        "B7 Pro": "B7 / B7 Color / B7 Pro",
    },
    "汉王 Hanvon": {
        "M10C": "M10C / M10C 二代",
        "M10C 二代": "M10C / M10C 二代",
    },
    "科大讯飞": {
        "智能办公本 X3": "智能办公本 X3 / 智能办公本 X5 Pro",
        "智能办公本 X5 Pro": "智能办公本 X3 / 智能办公本 X5 Pro",
    },
    "文石 BOOX": {
        "Poke 2 / 3": "Poke 2 / Poke 3 / Poke 4 / Poke 5 / Poke 6 / Poke 7",
        "Poke 4 / 5": "Poke 2 / Poke 3 / Poke 4 / Poke 5 / Poke 6 / Poke 7",
        "Poke 6 / 7": "Poke 2 / Poke 3 / Poke 4 / Poke 5 / Poke 6 / Poke 7",
        "Leaf 1 / 2 / 3": "Leaf 1 / Leaf 2 / Leaf 3 / Leaf 5 / Leaf 5+ / Leaf 5C",
        "Leaf 5 / 5+": "Leaf 1 / Leaf 2 / Leaf 3 / Leaf 5 / Leaf 5+ / Leaf 5C",
        "Leaf 5C": "Leaf 1 / Leaf 2 / Leaf 3 / Leaf 5 / Leaf 5+ / Leaf 5C",
        "Palma": "Palma / Palma 2 / Palma 2 Pro / Palma 3",
        "Palma 2 / 2 Pro": "Palma / Palma 2 / Palma 2 Pro / Palma 3",
        "Palma 3": "Palma / Palma 2 / Palma 2 Pro / Palma 3",
        "Nova 1 / 2 / 3": "Nova 1 / Nova 2 / Nova 3 / Nova 5 / Nova Air / Nova Air 2",
        "Nova Air / Air 2": "Nova 1 / Nova 2 / Nova 3 / Nova 5 / Nova Air / Nova Air 2",
        "Nova 5": "Nova 1 / Nova 2 / Nova 3 / Nova 5 / Nova Air / Nova Air 2",
        "Note Air 1 / 2 / 3": "Note Air 1 / Note Air 2 / Note Air 3 / Note Air 5",
        "Note Air 5": "Note Air 1 / Note Air 2 / Note Air 3 / Note Air 5",
        "Note Air 4C": "Note Air 4C / Note Air 5C / Note Air 6 C",
        "Note Air 5C": "Note Air 4C / Note Air 5C / Note Air 6 C",
        "Note Air 6 C": "Note Air 4C / Note Air 5C / Note Air 6 C",
        "Go 10.3": "Go 10.3 / Go 10.3（Gen II / Lumi）",
        "Go 10.3（Gen II / Lumi）": "Go 10.3 / Go 10.3（Gen II / Lumi）",
    },
    "小米 / 多看": {
        "多看电纸书 Pro": "多看电纸书 Pro / 多看电纸书 Pro 2",
        "多看电纸书 Pro 2": "多看电纸书 Pro / 多看电纸书 Pro 2",
    },
    "掌阅 iReader": {
        "Ocean 3 Plus": "Ocean 3 Plus / Ocean 4 Plus 典藏版",
        "Ocean 4 Plus 典藏版": "Ocean 3 Plus / Ocean 4 Plus 典藏版",
        "Ocean 2": "Ocean 2 / Ocean 3 / Ocean 4 / Ocean 4 Turbo / Ocean 4C / Ocean 5 / Ocean 5 Pro / Ocean 5C / Ocean 6 Pro / Ocean 6 Turbo",
        "Ocean 3": "Ocean 2 / Ocean 3 / Ocean 4 / Ocean 4 Turbo / Ocean 4C / Ocean 5 / Ocean 5 Pro / Ocean 5C / Ocean 6 Pro / Ocean 6 Turbo",
        "Ocean 4": "Ocean 2 / Ocean 3 / Ocean 4 / Ocean 4 Turbo / Ocean 4C / Ocean 5 / Ocean 5 Pro / Ocean 5C / Ocean 6 Pro / Ocean 6 Turbo",
        "Ocean 4 Turbo": "Ocean 2 / Ocean 3 / Ocean 4 / Ocean 4 Turbo / Ocean 4C / Ocean 5 / Ocean 5 Pro / Ocean 5C / Ocean 6 Pro / Ocean 6 Turbo",
        "Ocean 4C": "Ocean 2 / Ocean 3 / Ocean 4 / Ocean 4 Turbo / Ocean 4C / Ocean 5 / Ocean 5 Pro / Ocean 5C / Ocean 6 Pro / Ocean 6 Turbo",
        "Ocean 5": "Ocean 2 / Ocean 3 / Ocean 4 / Ocean 4 Turbo / Ocean 4C / Ocean 5 / Ocean 5 Pro / Ocean 5C / Ocean 6 Pro / Ocean 6 Turbo",
        "Ocean 5 Pro": "Ocean 2 / Ocean 3 / Ocean 4 / Ocean 4 Turbo / Ocean 4C / Ocean 5 / Ocean 5 Pro / Ocean 5C / Ocean 6 Pro / Ocean 6 Turbo",
        "Ocean 5C": "Ocean 2 / Ocean 3 / Ocean 4 / Ocean 4 Turbo / Ocean 4C / Ocean 5 / Ocean 5 Pro / Ocean 5C / Ocean 6 Pro / Ocean 6 Turbo",
        "Ocean 6 Pro": "Ocean 2 / Ocean 3 / Ocean 4 / Ocean 4 Turbo / Ocean 4C / Ocean 5 / Ocean 5 Pro / Ocean 5C / Ocean 6 Pro / Ocean 6 Turbo",
        "Ocean 6 Turbo": "Ocean 2 / Ocean 3 / Ocean 4 / Ocean 4 Turbo / Ocean 4C / Ocean 5 / Ocean 5 Pro / Ocean 5C / Ocean 6 Pro / Ocean 6 Turbo",
        "Light（初代）": "Light（初代）/ Light 2 / 3 青春版 / Light 4 / Light 4 Turbo",
        "Light 2 / 3 青春版": "Light（初代）/ Light 2 / 3 青春版 / Light 4 / Light 4 Turbo",
        "Light 4": "Light（初代）/ Light 2 / 3 青春版 / Light 4 / Light 4 Turbo",
        "Light 4 Turbo": "Light（初代）/ Light 2 / 3 青春版 / Light 4 / Light 4 Turbo",
        "Neo 2 / 2 Pro": "Neo 2 / 2 Pro / Neo 3 / Neo 3 Pro / Neo 3 Ultra",
        "Neo 3": "Neo 2 / 2 Pro / Neo 3 / Neo 3 Pro / Neo 3 Ultra",
        "Neo 3 Pro": "Neo 2 / 2 Pro / Neo 3 / Neo 3 Pro / Neo 3 Ultra",
        "Neo 3 Ultra": "Neo 2 / 2 Pro / Neo 3 / Neo 3 Pro / Neo 3 Ultra",
        "Tango 2": "Tango 2 / Tango 2 Pro",
        "Tango 2 Pro": "Tango 2 / Tango 2 Pro",
        "Smart": "Smart / Smart 2 / Smart 3 / Smart 4 / Smart 5 / Smart X / Smart X Pro / Smart X2",
        "Smart 2": "Smart / Smart 2 / Smart 3 / Smart 4 / Smart 5 / Smart X / Smart X Pro / Smart X2",
        "Smart X": "Smart / Smart 2 / Smart 3 / Smart 4 / Smart 5 / Smart X / Smart X Pro / Smart X2",
        "Smart X Pro": "Smart / Smart 2 / Smart 3 / Smart 4 / Smart 5 / Smart X / Smart X Pro / Smart X2",
        "Smart X2": "Smart / Smart 2 / Smart 3 / Smart 4 / Smart 5 / Smart X / Smart X Pro / Smart X2",
        "Smart 3": "Smart / Smart 2 / Smart 3 / Smart 4 / Smart 5 / Smart X / Smart X Pro / Smart X2",
        "Smart 4": "Smart / Smart 2 / Smart 3 / Smart 4 / Smart 5 / Smart X / Smart X Pro / Smart X2",
        "Smart 5": "Smart / Smart 2 / Smart 3 / Smart 4 / Smart 5 / Smart X / Smart X Pro / Smart X2",
        "Smart 5 Pro": "Smart 5 Pro / Smart 5C / Smart 6 Pro / Smart 6C Pro",
        "Smart 5C": "Smart 5 Pro / Smart 5C / Smart 6 Pro / Smart 6C Pro",
        "Smart 6 Pro": "Smart 5 Pro / Smart 5C / Smart 6 Pro / Smart 6C Pro",
        "Smart 6C Pro": "Smart 5 Pro / Smart 5C / Smart 6 Pro / Smart 6C Pro",
        "Smart X3": "Smart X3 / Smart X5 Ultra",
        "Smart X5 Ultra": "Smart X3 / Smart X5 Ultra",
    },
}

# 配置缺失 / 失效时优先回退到的默认设备
PREFERRED_BRAND = "掌阅 iReader"
PREFERRED_MODEL = "Ocean 3 Plus"

# ---------------------------------------------------------------------------
# 名称排序：Windows 下走 LCMapStringEx("zh-CN") 排序键
# ---------------------------------------------------------------------------

_LCMAP_SORTKEY = 0x00000400
_SORT_DIGITSASNUMBERS = 0x00000008
_LINGUISTIC_IGNORECASE = 0x00000010
_SORT_FLAGS = _LCMAP_SORTKEY | _SORT_DIGITSASNUMBERS | _LINGUISTIC_IGNORECASE
_lcmap = None
_name_key_cache = {}


def _lcmap_func():
    global _lcmap
    if _lcmap is None:
        fn = ctypes.windll.kernel32.LCMapStringEx
        fn.argtypes = [ctypes.c_wchar_p, ctypes.c_uint32, ctypes.c_wchar_p,
                       ctypes.c_int, ctypes.c_void_p, ctypes.c_int,
                       ctypes.c_void_p, ctypes.c_void_p, ctypes.c_void_p]
        fn.restype = ctypes.c_int
        _lcmap = fn
    return _lcmap


def name_key(name):
    """名称排序键：中文按拼音、英文按字母（不区分大小写）、数字按数值。

    Windows 下用系统 zh-CN 排序规则（与资源管理器一致）；其他平台退回
    「不区分大小写 + 数字分段」的简单自然序。
    """
    cached = _name_key_cache.get(name)
    if cached is not None:
        return cached
    key = None
    if sys.platform == "win32":
        try:
            fn = _lcmap_func()
            need = fn("zh-CN", _SORT_FLAGS, name, len(name), None, 0, None, None, 0)
            if need > 0:
                buf = ctypes.create_string_buffer(need)
                fn("zh-CN", _SORT_FLAGS, name, len(name), buf, need, None, None, 0)
                key = buf.raw
        except Exception:
            key = None
    if key is None:
        parts = re.split(r"(\d+)", name.casefold())
        key = tuple((0, int(p)) if p.isdigit() else (1, p) for p in parts if p != "")
    _name_key_cache[name] = key
    return key


def _sorted_brands(raw):
    out = {}
    for brand in sorted(raw, key=name_key):
        out[brand] = sorted(raw[brand], key=lambda d: name_key(d[0]))
    return out


BRANDS = _sorted_brands(_RAW_BRANDS)

# (品牌, 旧型号名) -> 合并后的型号名
ALIASES = {}
for _brand, _mapping in LEGACY_NAMES.items():
    for _old_name, _new_name in _mapping.items():
        ALIASES[(_brand, _old_name)] = _new_name


# 常见"标准"尺寸，供手动模式快速填入
PRESETS = [
    ("1920 高（掌阅 Ocean 3 Plus，8 寸）", 1920),
    ("1872 高（10.3 寸 227ppi）", 1872),
    ("2480 高（10.3 寸 300ppi）", 2480),
    ("2560 高（10.65 寸 300ppi）", 2560),
    ("1696 高（7 寸 300ppi）", 1696),
    ("1680 高（7 寸 300ppi，Carta 1300）", 1680),
    ("1648 高（6.13 寸 300ppi 手机形态）", 1648),
    ("1448 高（6 寸 300ppi）", 1448),
    ("1024 高（6 寸 212ppi）", 1024),
    ("800 高（6 寸 167ppi）", 800),
    ("2640 高（11 寸 300ppi）", 2640),
    ("3200 高（13.3 寸 300ppi）", 3200),
]


def all_brands():
    return list(BRANDS.keys())


def devices(brand):
    return BRANDS.get(brand, [])


def canonical_model(brand, model):
    """旧配置里保存的型号名 -> 合并后目录中的型号名（未合并过的原样返回）。"""
    if not model:
        return model
    return ALIASES.get((brand, model), model)


def default_choice(catalog):
    """配置里的品牌/型号失效时给的默认项：优先掌阅 Ocean 3 Plus（或其合并项）。"""
    if PREFERRED_BRAND in catalog:
        brand = PREFERRED_BRAND
    else:
        brand = next(iter(catalog), "")
    names = [d[0] for d in catalog.get(brand, [])]
    model = canonical_model(brand, PREFERRED_MODEL)
    if model not in names:
        model = names[0] if names else ""
    return brand, model


def find_model(brand, model):
    model = canonical_model(brand, model)
    for d in BRANDS.get(brand, []):
        if d[0] == model:
            return d
    return None
