# -*- coding: utf-8 -*-
"""
Studio 新界面路线的后端桥接。

只负责「状态 + 线程 + 事件队列 + 给前端的 JSON API」，
所有缩放 / 扫描 / 改写逻辑都复用 resize_core / novel_core / readers_db。

与经典界面共用同一份配置文件（%APPDATA%\\MangaResize\\config.json），
键名保持一致，两个界面可以交替打开同一批设置。
"""
from __future__ import annotations

import json
import os
import queue
import threading
import traceback
import webbrowser

import resize_core as core
import novel_core
import readers_db

APP_NAME = "墨水屏阅读器点对点适配"
UI_LABEL = "Studio"
# 与 manga_resize.py 的 APP_VER 保持同步（发版时两处一起改）
APP_VER = "1.4"
CALIBRE_URL = "https://calibre-ebook.com/download_windows"
KF8_EXT = (".mobi", ".azw3", ".azw", ".prc")


# ---------------------------------------------------------------------------
# 配置（与 manga_resize.py 相同的路径与键）
# ---------------------------------------------------------------------------

def config_path() -> str:
    base = os.environ.get("APPDATA") or os.path.expanduser("~")
    d = os.path.join(base, "MangaResize")
    try:
        os.makedirs(d, exist_ok=True)
    except Exception:
        pass
    return os.path.join(d, "config.json")


DEFAULT_CFG = {
    "mode": "auto",                 # auto | manual
    "brand": "掌阅 iReader",
    "model": "Ocean 3 Plus",
    "width": 1440,
    "height": 1920,
    "filter": "spline",
    "quality": 2,
    "out_mode": "same",             # same | custom | inplace
    "out_dir": "",
    "scan_subdirs": True,
    "overwrite": False,
    "rotate_spread": False,
    "rotate_dir": 1,
    "ffmpeg": "",
    "calibre": "",
    "last_dir": "",
    "geom": "",
    "custom_devices": {},
    "module": "comic",              # comic | novel
    "nv_w": 1440,
    "nv_h": 1920,
    "nv_col": 1300,
    "nv_rot_on": True,
    "nv_rot": 2,                    # 1=顺时针 2=逆时针
}

# 注意：last_dir 刻意不在这里——它只由 add_paths 在选完文件后更新；
# 前端拿着启动时的旧值回写会把它冲掉。
_STR_KEYS = ("mode", "brand", "model", "filter", "out_mode", "out_dir",
             "ffmpeg", "calibre", "geom", "module")
_INT_KEYS = ("width", "height", "quality", "rotate_dir", "nv_w", "nv_h",
             "nv_col", "nv_rot")
_BOOL_KEYS = ("scan_subdirs", "overwrite", "rotate_spread", "nv_rot_on")


def load_cfg() -> dict:
    cfg = dict(DEFAULT_CFG)
    try:
        with open(config_path(), encoding="utf-8") as f:
            data = json.load(f)
        if isinstance(data, dict):
            cfg.update(data)
    except Exception:
        pass
    return cfg


def save_cfg(cfg: dict) -> None:
    try:
        with open(config_path(), "w", encoding="utf-8") as f:
            json.dump(cfg, f, ensure_ascii=False, indent=2)
    except Exception:
        pass


def build_catalog(custom: dict) -> dict:
    cat = {}
    for brand, devs in readers_db.BRANDS.items():
        cat[brand] = [list(d) for d in devs]
    for brand, devs in (custom or {}).items():
        if not isinstance(devs, list):
            continue
        cat.setdefault(brand, [])
        names = {d[0] for d in cat[brand]}
        for d in devs:
            try:
                item = [str(d[0]), int(d[1]), int(d[2]),
                        float(d[3]) if len(d) > 3 and d[3] else 0.0,
                        int(d[4]) if len(d) > 4 and d[4] else 0,
                        bool(d[5]) if len(d) > 5 else True,
                        str(d[6]) if len(d) > 6 and d[6] else ""]
            except Exception:
                continue
            if item[0] in names:
                for i, e in enumerate(cat[brand]):
                    if e[0] == item[0]:
                        cat[brand][i] = item
                        break
            else:
                cat[brand].append(item)
                names.add(item[0])
    # 品牌与型号都按名称排序（含自定义项）
    return {
        b: sorted(devs, key=lambda d: readers_db.name_key(d[0]))
        for b, devs in sorted(cat.items(), key=lambda kv: readers_db.name_key(kv[0]))
    }


# ---------------------------------------------------------------------------
# 小工具
# ---------------------------------------------------------------------------

def normalize_device_cfg(cfg: dict, catalog: dict) -> dict:
    """配置里的品牌 / 型号若已不在目录中（机型库移除或同规格合并改名），回退到可用项。"""
    if not catalog:
        return cfg
    brand = cfg.get("brand") or ""
    if brand not in catalog:
        brand, model = readers_db.default_choice(catalog)
        cfg["brand"] = brand
        cfg["model"] = model
        return cfg
    model = readers_db.canonical_model(brand, cfg.get("model") or "")
    models = [d[0] for d in catalog.get(brand, [])]
    if models and model not in models:
        model = models[0]
    cfg["model"] = model
    return cfg


def _as_int(v, default, lo=None, hi=None):
    try:
        n = int(float(v))
    except Exception:
        n = default
    if lo is not None:
        n = max(lo, n)
    if hi is not None:
        n = min(hi, n)
    return n


def _as_bool(v, default=False):
    if isinstance(v, bool):
        return v
    if v is None:
        return default
    if isinstance(v, str):
        return v.strip().lower() in ("1", "true", "yes", "on")
    return bool(v)


def _as_paths(res) -> list:
    if not res:
        return []
    if isinstance(res, str):
        return [res]
    out = []
    try:
        for r in res:
            if isinstance(r, (list, tuple)):
                out.extend(str(x) for x in r)
            else:
                out.append(str(r))
    except Exception:
        return []
    return out


def _sanitize_cfg(raw, base: dict) -> dict:
    c = dict(base)
    if not isinstance(raw, dict):
        raw = {}
    for k in _STR_KEYS:
        if k in raw:
            v = raw[k]
            c[k] = "" if v is None else str(v)
    for k in _BOOL_KEYS:
        if k in raw:
            c[k] = _as_bool(raw[k], bool(base.get(k)))
    for k in _INT_KEYS:
        if k in raw:
            c[k] = _as_int(raw[k], _as_int(base.get(k), 0))
    if c.get("mode") not in ("auto", "manual"):
        c["mode"] = "auto"
    if c.get("module") not in ("comic", "novel"):
        c["module"] = "comic"
    if c.get("out_mode") not in ("same", "custom", "inplace"):
        c["out_mode"] = "same"
    if c.get("filter") not in core.FILTERS:
        c["filter"] = "spline"
    c["quality"] = max(1, min(8, _as_int(c.get("quality"), 2)))
    c["width"] = max(100, min(20000, _as_int(c.get("width"), 1440)))
    c["height"] = max(100, min(20000, _as_int(c.get("height"), 1920)))
    c["rotate_dir"] = 2 if _as_int(c.get("rotate_dir"), 1) == 2 else 1
    c["nv_w"] = max(200, min(20000, _as_int(c.get("nv_w"), 1440)))
    c["nv_h"] = max(200, min(20000, _as_int(c.get("nv_h"), 1920)))
    c["nv_col"] = max(100, min(20000, _as_int(c.get("nv_col"), 1300)))
    c["nv_rot"] = 2 if _as_int(c.get("nv_rot"), 2) == 2 else 1
    if not isinstance(c.get("custom_devices"), dict):
        c["custom_devices"] = dict(base.get("custom_devices") or {})
    return c


# ---------------------------------------------------------------------------
# 后端 API 对象（pywebview js_api）
# ---------------------------------------------------------------------------

class StudioApi:
    def __init__(self):
        self._win = None
        self._lock = threading.RLock()
        self._cfg = load_cfg()
        self._catalog = build_catalog(self._cfg.get("custom_devices"))
        normalize_device_cfg(self._cfg, self._catalog)
        self._ffmpeg = core.find_ffmpeg(self._cfg.get("ffmpeg") or None)
        self._calibre = core.find_calibre(self._cfg.get("calibre") or None)
        self._files: list[str] = []
        self._infos: dict[str, dict] = {}
        self._evq: "queue.Queue[dict]" = queue.Queue()
        self._stop = threading.Event()
        self._busy = False
        self._phase = ""              # "" | "scan" | "run"
        self._worker = None
        self._rescan_pending = False
        self._dirty_rescan = set()
        self._calibre_warned = False
        self._startup: list[str] = []

    # ---------- 窗口挂接 ----------

    def attach(self, window, startup_paths=None):
        """window：StudioHost（或测试用假窗口），负责文件对话框与拖放。"""
        self._win = window
        if startup_paths:
            self._startup = [str(p) for p in startup_paths if p]

    # ---------- 事件 ----------

    def _emit(self, ev: dict):
        self._evq.put(ev)

    def _log(self, msg: str, level: str = "info"):
        self._emit({"type": "log", "msg": msg, "level": level})

    def poll(self):
        evs = []
        try:
            while len(evs) < 500:
                evs.append(self._evq.get_nowait())
        except queue.Empty:
            pass
        with self._lock:
            busy, phase = self._busy, self._phase
        return {"events": evs, "busy": busy, "phase": phase}

    # ---------- 环境 ----------

    def _env(self) -> dict:
        return {
            "ffmpeg": self._ffmpeg or "",
            "calibre": self._calibre or "",
            "pdf": bool(core.probe_pdf_renderer()),
        }

    def _env_logs(self) -> list:
        logs = []
        env = self._env()
        if env["ffmpeg"]:
            logs.append({"msg": "ffmpeg：%s" % env["ffmpeg"], "level": "muted"})
        else:
            logs.append({"msg": "未找到 ffmpeg，将退化为 Pillow 缩放（速度略慢）。",
                         "level": "warn"})
        if env["calibre"]:
            logs.append({"msg": "Calibre：%s" % env["calibre"], "level": "muted"})
        else:
            logs.append({"msg": "未找到 Calibre：MOBI / AZW3 无法处理，加入这类文件时会提示。",
                         "level": "warn"})
        if not env["pdf"]:
            logs.append({"msg": "缺少 PDF 组件（pypdfium2），PDF 无法处理。", "level": "warn"})
        logs.insert(0, {"msg": "%s · %s 预览版｜引擎与经典界面共用，设置也共用"
                              % (APP_NAME, UI_LABEL), "level": "info"})
        return logs

    # ---------- 启动 ----------

    def bootstrap(self):
        with self._lock:
            cfg = dict(self._cfg)
            startup = list(self._startup)
            self._startup = []
        return {
            "name": APP_NAME,
            "ui": UI_LABEL,
            "version": APP_VER,
            "env": self._env(),
            "cfg": cfg,
            "catalog": self._catalog,
            "presets": [list(p) for p in readers_db.PRESETS],
            "filters": list(core.FILTERS),
            "supported_ext": list(core.SUPPORTED_EXT),
            "calibre_url": CALIBRE_URL,
            "test_epub_name": novel_core.TEST_EPUB_NAME,
            "logs": self._env_logs(),
            "startup_paths": startup,
        }

    def redetect(self):
        self._ffmpeg = core.find_ffmpeg(self._cfg.get("ffmpeg") or None)
        self._calibre = core.find_calibre(self._cfg.get("calibre") or None)
        return {"env": self._env(), "logs": self._env_logs()[1:]}

    # ---------- 设置 ----------

    def save_settings(self, raw_cfg):
        with self._lock:
            self._cfg = _sanitize_cfg(raw_cfg, self._cfg)
            normalize_device_cfg(self._cfg, self._catalog)
            cfg = dict(self._cfg)
        save_cfg(cfg)
        self._ffmpeg = core.find_ffmpeg(cfg.get("ffmpeg") or None)
        self._calibre = core.find_calibre(cfg.get("calibre") or None)
        return {"ok": True, "cfg": cfg, "env": self._env()}

    def _device_of(self, cfg):
        brand = cfg.get("brand") or ""
        model = cfg.get("model") or ""
        for d in self._catalog.get(brand, []):
            if d and d[0] == model:
                return d
        return None

    def _target_from_cfg(self, cfg, module=None):
        module = module or cfg.get("module") or "comic"
        if module == "novel":
            return novel_core.NovelTarget(
                _as_int(cfg.get("nv_w"), 1440), _as_int(cfg.get("nv_h"), 1920),
                _as_int(cfg.get("nv_col"), 1300),
                rot_on=_as_bool(cfg.get("nv_rot_on"), True),
                rot_dir=2 if _as_int(cfg.get("nv_rot"), 2) == 2 else 1)
        if (cfg.get("mode") or "auto") == "auto":
            d = self._device_of(cfg)
            if d:
                return core.Target(d[1], d[2])
        return core.Target(_as_int(cfg.get("width"), 1440),
                           _as_int(cfg.get("height"), 1920))

    def update_comic_verdicts(self, raw_cfg=None):
        """漫画模式换目标只需重算判定，不用重新读包。"""
        with self._lock:
            cfg = _sanitize_cfg(raw_cfg, self._cfg) if raw_cfg is not None else dict(self._cfg)
            target = self._target_from_cfg(cfg, "comic")
            out = {}
            for p, info in self._infos.items():
                if not isinstance(info, dict):
                    continue
                if info.get("err"):
                    v = "读取失败"
                elif info.get("kind") == "text":
                    v = "文字版"
                elif info.get("n_img") and info.get("h_med") is not None:
                    v = core.verdict_of(info, target)
                else:
                    v = info.get("verdict", "")
                info["verdict"] = v
                out[p] = v
        return {"verdicts": out}

    # ---------- 文件列表 ----------

    def _pick(self, kind, **kw):
        if not self._win:
            return []
        try:
            return _as_paths(self._win.create_file_dialog(kind, **kw))
        except Exception as e:
            self._log("打开文件对话框失败：%s" % e, "err")
            return []

    def pick_files(self):
        res = self._pick(
            "OPEN",
            directory=self._cfg.get("last_dir") or "",
            allow_multiple=True,
            file_types=("支持的电子书 (*.epub;*.mobi;*.azw3;*.azw;*.prc;*.zip;*.cbz;*.pdf)",
                        "EPUB (*.epub)",
                        "Kindle (*.mobi;*.azw3;*.azw)",
                        "压缩包 (*.zip;*.cbz)",
                        "PDF (*.pdf)",
                        "全部文件 (*.*)"))
        return {"paths": res}

    def pick_folder(self):
        res = self._pick(
            "FOLDER",
            directory=self._cfg.get("last_dir") or "",
            allow_multiple=False)
        return {"paths": res}

    def _has_subdir(self, p) -> bool:
        if not os.path.isdir(p):
            return False
        try:
            with os.scandir(p) as it:
                return any(e.is_dir(follow_symlinks=False) for e in it)
        except OSError:
            return False

    def add_paths(self, paths):
        with self._lock:
            if self._busy and self._phase == "run":
                return {"ok": False, "error": "busy",
                        "message": "正在处理，等当前任务结束再添加"}
            recursive = _as_bool(self._cfg.get("scan_subdirs"), True)
        try:
            paths = [str(p) for p in (paths or []) if p]
        except Exception:
            paths = []
        found = core.collect(paths, recursive=recursive)
        if not found:
            msg = "没有找到支持的文件（%s）" % "、".join(core.SUPPORTED_EXT)
            self._log(msg, "warn")
            hint = ""
            if not recursive and any(self._has_subdir(p) for p in paths):
                hint = "这些目录下面还有子目录——打开「添加文件夹包含子目录」后再加一次。"
                self._log(hint, "warn")
            with self._lock:
                files = list(self._files)
            return {"ok": True, "added": 0, "files": files, "hint": hint}
        with self._lock:
            added = []
            for f in found:
                if f not in self._files:
                    self._files.append(f)
                    added.append(f)
            changed = bool(added)
            total = len(self._files)
            for p in paths:
                if os.path.isdir(p):
                    self._cfg["last_dir"] = p
                elif os.path.isfile(p):
                    self._cfg["last_dir"] = os.path.dirname(p)
            cfg = dict(self._cfg)
            if changed and self._phase == "scan":
                self._rescan_pending = True
            need_kf8 = 0
            if not self._calibre:
                need_kf8 = sum(1 for f in self._files
                               if f.lower().endswith(KF8_EXT))
            warn_calibre = bool(need_kf8 and not self._calibre_warned)
            if warn_calibre:
                self._calibre_warned = True
        save_cfg(cfg)
        hint = ""
        if changed:
            if recursive:
                self._log("加入 %d 个文件（共 %d 个），已含全部子目录" % (len(added), total))
            else:
                self._log("加入 %d 个文件（共 %d 个）" % (len(added), total))
                if any(self._has_subdir(p) for p in paths):
                    hint = "只扫了当前这一层，子目录里的文件没加进来。打开「添加文件夹包含子目录」可全部加入。"
                    self._log(hint, "warn")
        else:
            self._log("没有新增文件（共 %d 个）" % total, "muted")
        if warn_calibre:
            self._log("检测到 %d 个 MOBI / AZW3，但本机没找到 Calibre。" % need_kf8, "warn")
        self._emit({"type": "files", "files": list(self._files)})
        if changed:
            self.rescan()
        with self._lock:
            files = list(self._files)
        return {"ok": True, "added": len(added), "files": files, "hint": hint,
                "need_calibre": need_kf8 if warn_calibre else 0}

    def remove_file(self, path):
        with self._lock:
            if self._busy and self._phase == "run":
                return {"ok": False, "error": "busy", "message": "正在处理，暂不能移除"}
            self._files = [f for f in self._files if f != path]
            self._infos.pop(path, None)
            files = list(self._files)
        self._emit({"type": "files", "files": files})
        return {"ok": True, "files": files}

    def clear_files(self):
        with self._lock:
            if self._busy and self._phase == "run":
                return {"ok": False, "error": "busy", "message": "正在处理，暂不能清空"}
            self._files = []
            self._infos = {}
            self._rescan_pending = False
        self._emit({"type": "files", "files": []})
        return {"ok": True, "files": []}

    # ---------- 扫描 ----------

    def _scan_one(self, path, module, target):
        if module != "novel":
            try:
                return core.scan(path, target)
            except Exception as e:
                return {"path": path, "name": os.path.basename(path),
                        "ext": os.path.splitext(path)[1].lower(),
                        "size_mb": 0.0, "n_img": 0, "h_med": 0, "h_min": 0,
                        "h_max": 0, "verdict": "读取失败", "err": str(e)[:120]}
        ext = os.path.splitext(path)[1].lower()
        try:
            size = os.path.getsize(path) / 1048576.0
        except OSError:
            size = 0.0
        base = {"path": path, "name": os.path.basename(path), "ext": ext,
                "size_mb": size, "page": 0, "mixed": 0, "need": 0,
                "unrecognized": 0, "err": ""}
        if ext in KF8_EXT:
            base["need"] = None
            base["kind"] = "novel_kf8"
            return base
        if ext != ".epub":
            base["need"] = None
            base["err"] = "轻小说模式只处理 EPUB / MOBI / AZW3"
            return base
        try:
            info = novel_core.scan_novel(path, target)
            info.update({"path": path})
            return info
        except Exception as e:
            base["err"] = "读取失败：%s" % e
            return base

    def rescan(self):
        with self._lock:
            if not self._files:
                return {"ok": True, "empty": True}
            if self._busy:
                if self._phase == "scan":
                    self._rescan_pending = True
                    return {"ok": True, "queued": True}
                return {"ok": False, "error": "busy",
                        "message": "正在处理，任务结束后会自动重新扫描"}
            self._busy = True
            self._phase = "scan"
            self._stop.clear()
            self._worker = threading.Thread(target=self._scan_worker, daemon=True)
            self._worker.start()
        return {"ok": True, "started": True}

    def _scan_worker(self):
        module = "comic"
        try:
            with self._lock:
                module = self._cfg.get("module", "comic")
                target = self._target_from_cfg(self._cfg, module)
                files = list(self._files)
            self._emit({"type": "scan_start", "module": module, "total": len(files)})
            n = len(files)
            for i, f in enumerate(files, 1):
                if self._stop.is_set():
                    break
                with self._lock:
                    alive = f in self._files
                if not alive:
                    continue
                info = self._scan_one(f, module, target)
                with self._lock:
                    if f in self._files:
                        self._infos[f] = info
                self._emit({"type": "scan", "path": f, "info": info})
                self._emit({"type": "progress", "i": i, "n": n, "label": "正在扫描"})
        except Exception:
            self._log(traceback.format_exc(limit=3), "err")
        finally:
            with self._lock:
                self._busy = False
                self._phase = ""
                pending = self._rescan_pending
                self._rescan_pending = False
            self._emit({"type": "scan_done", "module": module})
            if pending and not self._stop.is_set():
                self.rescan()

    # ---------- 标定 ----------

    def gen_test_page(self):
        res = self._pick(
            "SAVE",
            directory=self._cfg.get("last_dir") or "",
            save_filename=novel_core.TEST_EPUB_NAME,
            file_types=("EPUB 电子书 (*.epub)",))
        if not res:
            return {"ok": False, "cancelled": True}
        path = res[0]
        if not path.lower().endswith(".epub"):
            path += ".epub"
        r = novel_core.build_test_epub(path)
        r = dict(r)
        r["guide"] = novel_core.GUIDE
        if r.get("ok"):
            self._log("已生成标定测试页：%s（%.1f KB）"
                      % (r.get("path"), r.get("size_kb", 0)), "ok")
        else:
            self._log(r.get("msg") or "生成失败", "err")
        return r

    def pick_shot(self):
        res = self._pick(
            "OPEN",
            directory=self._cfg.get("last_dir") or "",
            allow_multiple=False,
            file_types=("图片 (*.png;*.jpg;*.jpeg;*.bmp)", "全部文件 (*.*)"))
        if not res:
            return {"ok": False, "cancelled": True}
        path = res[0]
        try:
            r = novel_core.analyze_shot(path)
        except Exception as e:
            return {"ok": False, "reason": "识别失败：%s" % e}
        out = {"ok": bool(r.get("ok")), "reason": r.get("reason", ""),
               "warn": r.get("warn", ""), "path": path}
        if r.get("screen"):
            out["screen"] = list(r["screen"])
        for k in ("column", "ratio", "margin_l", "margin_r"):
            if r.get(k) is not None:
                out[k] = r[k]
        if r.get("block"):
            out["block"] = list(r["block"])
        if out["ok"]:
            self._log("截图识别：屏幕 %d×%d，版心 %d（%.1f%%）"
                      % (out["screen"][0], out["screen"][1], out.get("column", 0),
                         (out.get("ratio") or 0) * 100), "ok")
        else:
            self._log("截图识别失败：%s" % out["reason"], "warn")
        return out

    # ---------- 处理 ----------

    def start(self, apply=True, skip_kf8=False):
        apply = _as_bool(apply, True)
        skip_kf8 = _as_bool(skip_kf8, False)
        with self._lock:
            if self._busy:
                return {"ok": False, "error": "busy",
                        "message": "正在忙，等当前任务结束再试"}
            if not self._files:
                return {"ok": False, "error": "empty", "message": "先添加文件。"}
            cfg = _sanitize_cfg(dict(self._cfg), self._cfg)
            module = cfg.get("module", "comic")
            files = list(self._files)
        if module == "novel":
            target = self._target_from_cfg(cfg, "novel")
            if _as_int(cfg.get("nv_col"), 1300) > _as_int(cfg.get("nv_w"), 1440):
                return {"ok": False, "error": "config", "message": "版心宽不能大于屏幕宽。"}
        else:
            target = self._target_from_cfg(cfg, "comic")
            if cfg.get("mode") == "auto" and self._device_of(cfg) is None:
                return {"ok": False, "error": "config", "message": "请先选择阅读器型号。"}
        kf8 = [f for f in files if f.lower().endswith(KF8_EXT)]
        if kf8 and not self._calibre and not skip_kf8:
            return {"ok": False, "error": "calibre", "count": len(kf8)}
        skip_set = set(kf8) if (skip_kf8 and not self._calibre) else set()
        out_mode = cfg.get("out_mode", "same")
        out_dir = None
        if out_mode == "custom":
            out_dir = (cfg.get("out_dir") or "").strip()
            if not out_dir:
                return {"ok": False, "error": "config", "message": "请选择输出目录。"}
            try:
                os.makedirs(out_dir, exist_ok=True)
            except Exception as e:
                return {"ok": False, "error": "config",
                        "message": "输出目录不可用：%s" % e}
        if module == "novel":
            opts = core.Options(quality=2,
                                overwrite=bool(cfg.get("overwrite")),
                                ffmpeg=self._ffmpeg, calibre=self._calibre)
        else:
            opts = core.Options(filter_name=cfg.get("filter", "spline"),
                                quality=cfg.get("quality", 2),
                                overwrite=bool(cfg.get("overwrite")),
                                ffmpeg=self._ffmpeg, calibre=self._calibre,
                                rotate_spread=bool(cfg.get("rotate_spread")),
                                rotate_dir=cfg.get("rotate_dir", 1))
        with self._lock:
            self._busy = True
            self._phase = "run"
            self._stop.clear()
            self._dirty_rescan = set()
            worker = self._run_novel if module == "novel" else self._run_comic
            args = (apply, cfg, files, target, opts, out_dir, skip_set)
            self._worker = threading.Thread(target=worker, args=args, daemon=True)
            self._worker.start()
        return {"ok": True}

    def stop(self):
        self._stop.set()
        return {"ok": True}

    def _prog(self, i, n, name):
        self._emit({"type": "progress", "i": i, "n": n, "label": name})

    def _finish_run(self, done, skipped, failed, open_dir=""):
        with self._lock:
            self._busy = False
            self._phase = ""
            pending = self._rescan_pending or bool(self._dirty_rescan)
            self._rescan_pending = False
            self._dirty_rescan = set()
            stopped = self._stop.is_set()
        self._emit({"type": "done", "done": done, "skipped": skipped,
                    "failed": failed, "stopped": stopped, "open_dir": open_dir})
        if pending and not self._stop.is_set():
            self.rescan()

    def _run_comic(self, apply, cfg, files, target, opts, out_dir, skip_set):
        done = skipped = failed = 0
        inplace = cfg.get("out_mode") == "inplace"
        open_dir = "" if inplace else (out_dir or (os.path.dirname(files[0]) if files else ""))
        try:
            self._log("")
            self._log("── %s ──  目标：%s%s"
                      % ("开始处理" if apply else "预演扫描", target.label(),
                         "" if apply else "（不改动任何文件）"), "info")
            total = len(files)
            for idx, src in enumerate(files, 1):
                if self._stop.is_set():
                    self._log("已停止。", "warn")
                    break
                if src in skip_set:
                    self._log("  [%d/%d] %s  →  需要 Calibre，已跳过"
                              % (idx, total, os.path.basename(src)), "warn")
                    skipped += 1
                    self._prog(idx, total, os.path.basename(src))
                    continue
                try:
                    info = self._infos.get(src) or core.scan(src, target)
                except Exception as e:
                    self._log("  [%d/%d] %s  →  读取失败：%s"
                              % (idx, total, os.path.basename(src), e), "err")
                    failed += 1
                    self._prog(idx, total, os.path.basename(src))
                    continue
                verdict = info.get("verdict", "")
                name = os.path.basename(src)
                if info.get("err"):
                    self._log("  [%d/%d] %s  →  %s" % (idx, total, name, info["err"]), "err")
                    failed += 1
                    self._prog(idx, total, name)
                    continue
                if verdict == "文字版":
                    self._log("  [%d/%d] %s  →  文字版，跳过" % (idx, total, name), "muted")
                    skipped += 1
                    self._prog(idx, total, name)
                    continue
                if verdict == "点对点":
                    self._log("  [%d/%d] %s  →  已点对点，跳过" % (idx, total, name), "muted")
                    skipped += 1
                    self._prog(idx, total, name)
                    continue
                if not apply:
                    self._log("  [%d/%d] %s  →  需处理（%d 张，中位高 %d）"
                              % (idx, total, name, info.get("n_img", 0),
                                 info.get("h_med", 0)), "ok")
                    done += 1
                    self._prog(idx, total, name)
                    continue

                overwriting = False
                if inplace:
                    dst = src
                    dst_dir = os.path.dirname(src)
                    self._log("  [%d/%d] %s  →  原地覆盖源文件" % (idx, total, name), "warn")
                else:
                    dst_dir = out_dir or os.path.dirname(src)
                    dst = os.path.join(dst_dir, core.out_name(src, target))
                    if os.path.exists(dst):
                        if not opts.overwrite:
                            self._log("  [%d/%d] %s  →  输出已存在，跳过（未勾选覆盖）"
                                      % (idx, total, name), "warn")
                            skipped += 1
                            self._prog(idx, total, name)
                            continue
                        overwriting = True
                        try:
                            _sz = os.path.getsize(dst)
                            old_txt = ("%.1f MB" % (_sz / 1048576.0)) if _sz >= 1048576 \
                                else ("%d KB" % max(1, _sz // 1024))
                        except Exception:
                            old_txt = "大小未知"
                        try:
                            open(dst, "ab").close()
                        except Exception:
                            self._log("  [%d/%d] %s  →  输出文件被占用，无法覆盖"
                                      "（关掉正在看它的程序再试）" % (idx, total, name), "err")
                            failed += 1
                            self._prog(idx, total, name)
                            continue
                        self._log("  [%d/%d] %s  →  覆盖已有输出（原 %s）"
                                  % (idx, total, name, old_txt), "warn")

                self._log("  [%d/%d] %s" % (idx, total, name), "info")
                try:
                    r = core.process_file(
                        src, dst, target, opts,
                        log=lambda m, lv="info": self._log(
                            m if m.startswith("  ") else "  " + m, lv),
                        progress=lambda a, b: self._emit(
                            {"type": "sub", "a": a, "b": b}))
                    if r.ok:
                        self._log("      ✓ %s  %s  %.1f MB%s"
                                  % (os.path.basename(dst), r.msg, r.size_mb,
                                     "（已覆盖）" if overwriting else ""), "ok")
                        done += 1
                        if inplace:
                            with self._lock:
                                self._dirty_rescan.add(src)
                    else:
                        self._log("      ✗ %s" % r.msg, "err")
                        failed += 1
                except Exception as e:
                    msg = str(e).strip() or e.__class__.__name__
                    if isinstance(e, RuntimeError):
                        self._log("      ✗ %s" % msg, "err")
                    else:
                        self._log("      ✗ 出错：%s" % msg, "err")
                        self._log(traceback.format_exc(limit=2), "muted")
                    failed += 1
                self._prog(idx, total, name)
        except Exception:
            self._log(traceback.format_exc(limit=3), "err")
        finally:
            self._finish_run(done, skipped, failed, open_dir)

    def _run_novel(self, apply, cfg, files, target, opts, out_dir, skip_set):
        done = skipped = failed = 0
        inplace = cfg.get("out_mode") == "inplace"
        open_dir = "" if inplace else (out_dir or (os.path.dirname(files[0]) if files else ""))
        try:
            self._log("")
            self._log("── %s ──  轻小说：%s%s"
                      % ("开始处理" if apply else "预演扫描", target.label(),
                         "" if apply else "（不改动任何文件）"), "info")
            total = len(files)
            for idx, src in enumerate(files, 1):
                if self._stop.is_set():
                    self._log("已停止。", "warn")
                    break
                name = os.path.basename(src)
                with self._lock:
                    info = self._infos.get(src) or {}
                need = info.get("need")

                if apply and need == 0:
                    self._log("  [%d/%d] %s  →  已适配，跳过" % (idx, total, name), "muted")
                    skipped += 1
                    self._prog(idx, total, name)
                    continue

                if src in skip_set:
                    self._log("  [%d/%d] %s  →  需要 Calibre，已跳过" % (idx, total, name), "warn")
                    skipped += 1
                    self._prog(idx, total, name)
                    continue

                if info.get("err"):
                    self._log("  [%d/%d] %s  →  %s" % (idx, total, name, info["err"]), "err")
                    failed += 1
                    self._prog(idx, total, name)
                    continue

                if not apply:
                    if need is None:
                        self._log("  [%d/%d] %s  →  需 Calibre 转换后处理" % (idx, total, name),
                                  "warn")
                        done += 1
                    else:
                        self._log("  [%d/%d] %s  →  需处理 %d 张（插图页 %d / 混排 %d）"
                                  % (idx, total, name, need,
                                     info.get("page", 0), info.get("mixed", 0)), "ok")
                        done += 1
                    self._prog(idx, total, name)
                    continue

                overwriting = False
                if inplace:
                    dst = src
                    self._log("  [%d/%d] %s  →  原地覆盖源文件" % (idx, total, name), "warn")
                else:
                    d = out_dir or os.path.dirname(src)
                    stem, ext = os.path.splitext(os.path.basename(src))
                    dst = os.path.join(d, stem + target.suffix() + ext)
                    if os.path.exists(dst):
                        if not opts.overwrite:
                            self._log("  [%d/%d] %s  →  输出已存在，跳过（未勾选覆盖）"
                                      % (idx, total, name), "warn")
                            skipped += 1
                            self._prog(idx, total, name)
                            continue
                        overwriting = True
                        try:
                            _sz = os.path.getsize(dst)
                            old_txt = ("%.1f MB" % (_sz / 1048576.0)) if _sz >= 1048576 \
                                else ("%d KB" % max(1, _sz // 1024))
                        except Exception:
                            old_txt = "大小未知"
                        try:
                            open(dst, "ab").close()
                        except Exception:
                            self._log("  [%d/%d] %s  →  输出文件被占用，无法覆盖"
                                      "（关掉正在看它的程序再试）" % (idx, total, name), "err")
                            failed += 1
                            self._prog(idx, total, name)
                            continue
                        self._log("  [%d/%d] %s  →  覆盖已有输出（原 %s）"
                                  % (idx, total, name, old_txt), "warn")

                self._log("  [%d/%d] %s" % (idx, total, name), "info")
                try:
                    r = novel_core.process_novel(
                        src, dst, target, opts,
                        log=lambda m, lv="info": self._log(
                            m if m.startswith("  ") else "  " + m, lv),
                        progress=lambda a, b: self._emit(
                            {"type": "sub", "a": a, "b": b}))
                    if r.ok:
                        self._log("      ✓ %s  %s  %.1f MB%s"
                                  % (os.path.basename(dst), r.msg, r.size_mb,
                                     "（已覆盖）" if overwriting else ""), "ok")
                        done += 1
                        if inplace:
                            with self._lock:
                                self._dirty_rescan.add(src)
                    else:
                        self._log("      ✗ %s" % r.msg, "err")
                        failed += 1
                except Exception as e:
                    msg = str(e).strip() or e.__class__.__name__
                    self._log("      ✗ 出错：%s" % msg, "err")
                    failed += 1
                self._prog(idx, total, name)
        except Exception:
            self._log(traceback.format_exc(limit=3), "err")
        finally:
            self._finish_run(done, skipped, failed, open_dir)

    # ---------- 其它 ----------

    def set_theme(self, theme):
        """前端主题切换时同步宿主：窗口底色、WebView2 底色与标题栏深浅。"""
        th = "dark" if str(theme) == "dark" else "light"
        fn = getattr(self._win, "set_theme", None)
        if callable(fn):
            try:
                fn(th)
            except Exception:
                return {"ok": False}
        return {"ok": True}

    def open_url(self, url):
        try:
            u = str(url or "")
            if not u.lower().startswith(("http://", "https://")):
                return {"ok": False}
            webbrowser.open(u)
            return {"ok": True}
        except Exception:
            return {"ok": False}

    def open_folder(self, path):
        try:
            p = str(path or "")
            if p and os.path.isdir(p):
                os.startfile(p)  # noqa: S606  (Windows 资源管理器)
                return {"ok": True}
        except Exception:
            pass
        return {"ok": False}

