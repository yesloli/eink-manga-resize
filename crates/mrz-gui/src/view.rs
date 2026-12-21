//! Pure view-model helpers mirroring the Python Studio front-end logic
//! (node 28): statistics, row cells, status pills, toolbar/footer texts and
//! resolution presets. Kept free of egui types so they are unit-testable.

use std::collections::HashMap;

use mrz_core::catalog::DynamicDevice;
use mrz_core::comic::Target;
use mrz_core::config::Config;
use serde_json::Value;

/// Semantic tone for text / badges.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Accent,
    Success,
    Warning,
    Danger,
    Info,
    Neutral,
    Muted,
}

/// File type badge derived from a path (`fmtOf` in Studio).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FmtInfo {
    /// Upper-case extension shown in the 格式 column (`EPUB`, `CBZ`, ...).
    pub ext: String,
    /// Text inside the 36×36 badge.
    pub badge: String,
    /// Tone of the badge.
    pub tone: Tone,
}

/// One status pill.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusView {
    pub text: String,
    pub tone: Tone,
    pub dot: bool,
    pub spinner: bool,
}

/// Aggregated counts mirroring Studio `computeStats()`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScanStats {
    pub total: usize,
    pub need: usize,
    pub need_imgs: i64,
    pub ok: usize,
    pub bad: usize,
    pub text: usize,
    pub kf8: usize,
    pub unrec: i64,
    pub scanning: usize,
}

/// Python `fmtOf(path)`.
pub fn fmt_of(path: &str) -> FmtInfo {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    let ext = match name.rsplit_once('.') {
        Some((stem, e)) if !stem.is_empty() && !e.is_empty() => {
            let ok = e.chars().all(|c| c.is_ascii_alphanumeric());
            if ok {
                e.to_uppercase()
            } else {
                "FILE".to_owned()
            }
        }
        _ => "FILE".to_owned(),
    };
    let low = ext.to_lowercase();
    match low.as_str() {
        "zip" | "cbz" => FmtInfo {
            badge: ext.clone(),
            ext,
            tone: Tone::Warning,
        },
        "pdf" => FmtInfo {
            ext,
            badge: "PDF".to_owned(),
            tone: Tone::Danger,
        },
        "mobi" | "azw3" | "azw" | "prc" => FmtInfo {
            badge: ext.clone(),
            ext,
            tone: Tone::Info,
        },
        "epub" => FmtInfo {
            ext,
            badge: "EPUB".to_owned(),
            tone: Tone::Accent,
        },
        _ => FmtInfo {
            badge: ext.chars().take(4).collect(),
            ext,
            tone: Tone::Neutral,
        },
    }
}

pub fn is_kf8_path(path: &str) -> bool {
    let low = path.to_lowercase();
    [".mobi", ".azw3", ".azw", ".prc"]
        .iter()
        .any(|e| low.ends_with(e))
}

/// Studio `infoMatchesModule`: novel infos carry `need`, comic infos don't.
pub fn info_matches_module(info: &Value, module: &str) -> bool {
    let has_need = info.get("need").is_some();
    if module == "novel" {
        has_need
    } else {
        !has_need
    }
}

fn basename(path: &str) -> String {
    path.rsplit(['/', '\\']).next().unwrap_or(path).to_owned()
}

fn dirname(path: &str) -> String {
    match path.rfind(['/', '\\']) {
        Some(0) => path[..1].to_owned(),
        Some(i) => path[..i].to_owned(),
        None => String::new(),
    }
}

fn fnum(v: Option<&Value>) -> Option<f64> {
    v.and_then(Value::as_f64)
}

fn inum(v: Option<&Value>) -> Option<i64> {
    v.and_then(|x| x.as_i64())
}

/// Studio `statusInfo(path, info, valid, scanning)`.
pub fn status_view(
    path: &str,
    info: Option<&Value>,
    module: &str,
    no_calibre: bool,
    scanning: bool,
) -> StatusView {
    let valid = info.is_some_and(|i| info_matches_module(i, module));
    if !valid {
        return StatusView {
            text: if scanning { "扫描中" } else { "未扫描" }.to_owned(),
            tone: Tone::Muted,
            dot: false,
            spinner: scanning,
        };
    }
    let info = info.unwrap();
    if scanning {
        return StatusView {
            text: "扫描中".to_owned(),
            tone: Tone::Muted,
            dot: false,
            spinner: true,
        };
    }
    let kf8 = is_kf8_path(path);
    let err = info.get("err").and_then(Value::as_str).unwrap_or("");
    if module == "novel" {
        if !err.is_empty() {
            return StatusView {
                text: "读取失败".to_owned(),
                tone: Tone::Danger,
                dot: true,
                spinner: false,
            };
        }
        match info.get("need") {
            None | Some(Value::Null) => {
                if no_calibre && kf8 {
                    StatusView {
                        text: "需 Calibre".to_owned(),
                        tone: Tone::Warning,
                        dot: true,
                        spinner: false,
                    }
                } else {
                    StatusView {
                        text: "转换后处理".to_owned(),
                        tone: Tone::Info,
                        dot: true,
                        spinner: false,
                    }
                }
            }
            Some(v) if v.as_i64() == Some(0) => StatusView {
                text: "已适配".to_owned(),
                tone: Tone::Success,
                dot: true,
                spinner: false,
            },
            Some(v) => StatusView {
                text: format!("需处理 {} 张", v.as_i64().unwrap_or(0)),
                tone: Tone::Warning,
                dot: true,
                spinner: false,
            },
        }
    } else {
        if !err.is_empty() {
            return StatusView {
                text: "读取失败".to_owned(),
                tone: Tone::Danger,
                dot: true,
                spinner: false,
            };
        }
        if no_calibre && kf8 {
            return StatusView {
                text: "需 Calibre".to_owned(),
                tone: Tone::Warning,
                dot: true,
                spinner: false,
            };
        }
        let v = info.get("verdict").and_then(Value::as_str).unwrap_or("");
        let (tone, text) = match v {
            "点对点" => (Tone::Success, v.to_owned()),
            "需放大" | "需缩小" => (Tone::Warning, v.to_owned()),
            "读取失败" => (Tone::Danger, v.to_owned()),
            "文字版" | "无图片" => (Tone::Muted, v.to_owned()),
            other => (
                Tone::Muted,
                if other.is_empty() {
                    "—".to_owned()
                } else {
                    other.to_owned()
                },
            ),
        };
        StatusView {
            text,
            tone,
            dot: true,
            spinner: false,
        }
    }
}

/// Header labels per module (`renderTableHead` + trailing remove column).
pub fn column_headers(module: &str) -> Vec<&'static str> {
    if module == "novel" {
        vec![
            "文件",
            "格式",
            "体积",
            "插图页",
            "混排页",
            "未识别",
            "状态",
            "",
        ]
    } else {
        vec!["文件", "格式", "体积", "图片", "高度", "状态", ""]
    }
}

/// A fully prepared table row (egui-free).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RowModel {
    pub path: String,
    /// Baseline file name (闪示用).
    pub name: String,
    /// Directory shown beneath the name.
    pub dir: String,
    pub fmt: FmtInfo,
    /// Cells after 文件: 格式, 体积, then module-specific columns.
    pub cells: Vec<String>,
    /// `h_min`–`h_max` sub-line of the 高度 column (comic, when present).
    pub height_range: Option<String>,
    pub status: StatusView,
}

/// Build one row model mirroring Studio `rowInner`.
pub fn row_model(
    path: &str,
    info: Option<&Value>,
    module: &str,
    no_calibre: bool,
    scanning: bool,
) -> RowModel {
    let valid = info.is_some_and(|i| info_matches_module(i, module));
    let fmt = fmt_of(path);
    let size_mb = info.and_then(|i| fnum(i.get("size_mb"))).unwrap_or(0.0);
    let size = if valid && size_mb != 0.0 {
        format!("{size_mb:.1} MB")
    } else {
        "—".to_owned()
    };
    let mut cells = vec![fmt.ext.clone(), size];
    let mut height_range = None;
    if module == "novel" {
        let nd = !valid
            || info
                .map(|i| i.get("need").map(Value::is_null).unwrap_or(true))
                .unwrap_or(true);
        let num = |key: &str| -> String {
            if nd {
                "—".to_owned()
            } else {
                info.and_then(|i| inum(i.get(key))).unwrap_or(0).to_string()
            }
        };
        cells.push(num("page"));
        cells.push(num("mixed"));
        cells.push(num("unrecognized"));
    } else if !valid {
        cells.push("—".to_owned());
        cells.push("—".to_owned());
    } else {
        let info = info.unwrap();
        let kind = info.get("kind").and_then(Value::as_str).unwrap_or("");
        if kind == "text" {
            cells.push("—".to_owned());
            cells.push("—".to_owned());
        } else {
            cells.push(
                info.get("n_img")
                    .and_then(Value::as_u64)
                    .map(|n| n.to_string())
                    .unwrap_or_else(|| "—".to_owned()),
            );
            let h_med = info.get("h_med").and_then(Value::as_i64).unwrap_or(0);
            if h_med != 0 {
                cells.push(h_med.to_string());
                let h_min = info.get("h_min").and_then(Value::as_i64).unwrap_or(0);
                let h_max = info.get("h_max").and_then(Value::as_i64).unwrap_or(0);
                height_range = Some(format!("{h_min}–{h_max}"));
            } else {
                cells.push("—".to_owned());
            }
        }
    }
    RowModel {
        path: path.to_owned(),
        name: basename(path),
        dir: dirname(path),
        fmt,
        cells,
        height_range,
        status: status_view(path, info, module, no_calibre, scanning),
    }
}

/// Studio `computeStats()`.
pub fn compute_stats(
    files: &[String],
    infos: &HashMap<String, Value>,
    module: &str,
    no_calibre: bool,
) -> ScanStats {
    let novel = module == "novel";
    let mut out = ScanStats {
        total: files.len(),
        ..Default::default()
    };
    for p in files {
        let Some(info) = infos.get(p) else {
            out.scanning += 1;
            continue;
        };
        if !info_matches_module(info, module) {
            out.scanning += 1;
            continue;
        }
        let kf8 = is_kf8_path(p);
        let err = info.get("err").and_then(Value::as_str).unwrap_or("");
        if !err.is_empty() {
            out.bad += 1;
            continue;
        }
        if novel {
            match info.get("need") {
                None | Some(Value::Null) => {
                    if no_calibre && kf8 {
                        out.kf8 += 1;
                    }
                }
                Some(v) if v.as_i64() == Some(0) => out.ok += 1,
                Some(v) => {
                    out.need += 1;
                    out.need_imgs += v.as_i64().unwrap_or(0);
                }
            }
            out.unrec += info
                .get("unrecognized")
                .and_then(Value::as_i64)
                .unwrap_or(0);
        } else {
            if no_calibre && kf8 {
                out.kf8 += 1;
                continue;
            }
            match info.get("verdict").and_then(Value::as_str).unwrap_or("") {
                "点对点" => out.ok += 1,
                "需放大" | "需缩小" => out.need += 1,
                "文字版" => out.text += 1,
                _ => {}
            }
        }
    }
    out
}

/// Studio `updateToolbarSub()`.
pub fn toolbar_subtitle(stats: &ScanStats, has_files: bool, module: &str) -> String {
    if !has_files {
        return "还没有文件 · 添加或拖入 EPUB / ZIP / PDF / MOBI".to_owned();
    }
    let novel = module == "novel";
    let mut parts = vec![format!("{} 本书", stats.total)];
    if stats.scanning > 0 {
        parts.push(format!("扫描中 {} 本", stats.scanning));
    } else if stats.need > 0 {
        parts.push(format!("{} 本待处理", stats.need));
    } else if stats.bad > 0 {
        parts.push(format!("失败 {} 本", stats.bad));
    } else {
        parts.push(
            if novel {
                "全部已适配"
            } else {
                "全部就绪"
            }
            .to_owned(),
        );
    }
    if stats.text > 0 {
        parts.push(format!("文字版 {} 本", stats.text));
    }
    if stats.kf8 > 0 {
        parts.push(format!("需 Calibre {} 本", stats.kf8));
    }
    if novel && stats.unrec > 0 {
        parts.push(format!("未识别图 {} 张", stats.unrec));
    }
    if stats.bad > 0 {
        parts.push(format!("失败 {} 本", stats.bad));
    }
    parts.join(" · ")
}

/// Studio `scanSummaryText()` -> (text, tone).
pub fn scan_summary_text(stats: &ScanStats, has_files: bool, module: &str) -> (String, Tone) {
    if !has_files {
        return (
            "就绪 · 添加或拖入 EPUB / ZIP / PDF / MOBI 开始".to_owned(),
            Tone::Muted,
        );
    }
    if module == "novel" {
        let mut parts = Vec::new();
        let mut need = format!("需处理 {} 本", stats.need);
        if stats.need > 0 {
            need.push_str(&format!("（共 {} 张）", stats.need_imgs));
        }
        parts.push(need);
        parts.push(format!("已适配 {} 本", stats.ok));
        if stats.kf8 > 0 {
            parts.push(format!("需 Calibre {} 本", stats.kf8));
        }
        if stats.bad > 0 {
            parts.push(format!("失败 {} 本", stats.bad));
        }
        let clean = stats.need == 0 && stats.bad == 0;
        let text = if clean {
            format!("扫描完成：全部已适配（{} 本）", stats.ok)
        } else {
            format!("扫描完成：{}", parts.join(" · "))
        };
        let tone = if stats.bad > 0 {
            Tone::Danger
        } else if clean {
            Tone::Success
        } else {
            Tone::Warning
        };
        return (text, tone);
    }
    let mut parts = Vec::new();
    if stats.need > 0 {
        parts.push(format!("需处理 {} 本", stats.need));
    }
    if stats.ok > 0 {
        parts.push(format!("点对点 {} 本", stats.ok));
    }
    if stats.text > 0 {
        parts.push(format!("文字版 {} 本", stats.text));
    }
    if stats.kf8 > 0 {
        parts.push(format!("需 Calibre {} 本", stats.kf8));
    }
    if stats.bad > 0 {
        parts.push(format!("失败 {} 本", stats.bad));
    }
    let clean = stats.need == 0 && stats.bad == 0;
    let text = if clean {
        format!(
            "扫描完成：全部点对点或无需处理（{} 本）",
            stats.ok + stats.text
        )
    } else {
        format!("扫描完成：{}", parts.join(" · "))
    };
    let tone = if stats.bad > 0 {
        Tone::Danger
    } else if clean {
        Tone::Success
    } else {
        Tone::Warning
    };
    (text, tone)
}

/// Footer status while idle / scanning (`updateBusyStatus` idle part).
pub fn footer_status(
    stats: &ScanStats,
    has_files: bool,
    module: &str,
    scanning: bool,
    progress: Option<(usize, usize)>,
) -> (String, Tone) {
    if scanning {
        let text = match progress {
            Some((i, n)) if i > 0 => format!("正在扫描 {}/{}", i.min(n), n),
            Some((_, n)) if n > 0 => format!("准备扫描…（共 {n} 本）"),
            _ => "准备扫描…".to_owned(),
        };
        return (text, Tone::Accent);
    }
    scan_summary_text(stats, has_files, module)
}

/// Labels for the render filter drop-down (same order/text as Studio).
pub const FILTERS: [(&str, &str); 4] = [
    ("spline", "Spline（推荐 · 锐利自然）"),
    ("lanczos", "Lanczos（经典锐利）"),
    ("bicubic", "Bicubic（平滑）"),
    ("bilinear", "Bilinear（柔和）"),
];

pub fn filter_label(filter: &str) -> &'static str {
    FILTERS
        .iter()
        .find(|(k, _)| *k == filter)
        .map(|(_, v)| *v)
        .unwrap_or(FILTERS[0].1)
}

/// Studio `S.presets` (label, height); width is derived as `round(h*0.375)*2`.
pub const PRESETS: [(&str, i64); 12] = [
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
];

/// Preset width for a given preset height (`Math.round(h * 0.75 / 2) * 2`).
pub fn preset_width(height: i64) -> i64 {
    ((height as f64 * 0.375).round() as i64) * 2
}

/// Device info shown in the 目标设备 card (Studio `updateComicTargetUI`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceView {
    /// `W × H` (or `—` when no device row is selected).
    pub resolution: String,
    /// `英寸 · ppi` (or `分辨率` / `未选择型号` fallbacks).
    pub meta: String,
    /// Non-redundant note text, if any.
    pub note: Option<String>,
    /// True when the model's parameters are marked "to be verified".
    pub uncertain: bool,
}

/// Studio regex: a note like `8 英寸 [,] 300 ppi` is redundant with the meta line.
pub fn redundant_note(note: &str) -> bool {
    let s: String = note.chars().filter(|c| !c.is_whitespace()).collect();
    let Some((a, b)) = s.split_once("英寸") else {
        return false;
    };
    let num = |x: &str| !x.is_empty() && x.chars().all(|c| c.is_ascii_digit() || c == '.');
    if !num(a) {
        return false;
    }
    let b = b.trim_start_matches([',', '，']);
    if b.is_empty() {
        return true;
    }
    match b.strip_suffix("ppi") {
        Some(n) => num(n),
        None => false,
    }
}

/// Build the device info view for the target card.
pub fn device_view(dev: Option<&DynamicDevice>) -> DeviceView {
    match dev {
        Some(d) => {
            let mut parts = Vec::new();
            if d.inch > 0.0 {
                parts.push(format!("{} 英寸", d.inch));
            }
            if d.ppi > 0 {
                parts.push(format!("{} ppi", d.ppi));
            }
            let meta = if parts.is_empty() {
                "分辨率".to_owned()
            } else {
                parts.join(" · ")
            };
            let n = d.note.trim();
            let note = if n.is_empty() || redundant_note(n) {
                None
            } else {
                Some(n.to_owned())
            };
            DeviceView {
                resolution: format!("{} × {}", d.w, d.h),
                meta,
                note,
                uncertain: !d.certain,
            }
        }
        None => DeviceView {
            resolution: "—".to_owned(),
            meta: "未选择型号".to_owned(),
            note: None,
            uncertain: false,
        },
    }
}

/// `size_mb` display used in log lines / table (`{:.1} MB`, `—` when 0).
pub fn size_text(size_mb: f64) -> String {
    if size_mb <= 0.0 {
        "—".to_owned()
    } else {
        format!("{size_mb:.1} MB")
    }
}

/// Novel target summary model (Studio `updateNovelTargetUI`).
#[derive(Debug, Clone, PartialEq)]
pub struct NovelView {
    /// `1300 px` chip text.
    pub col_px: String,
    /// Column band width as a fraction of the screen (0..=1).
    pub ratio: f32,
    /// `版心占屏宽 90.3%，左右各留 70 px`.
    pub ratio_text: String,
    /// True when `col > wv` (Studio shows `版心宽不能大于屏幕宽。`).
    pub warn: bool,
    /// `屏幕 1440×1920 · 版心 1300 · 跨页逆时针 90°`.
    pub summary: String,
    /// `_1920屏`.
    pub suffix: String,
}

/// Pure computation behind the novel target card.
pub fn novel_view(wv: i64, hv: i64, col: i64, rot_on: bool, rot_dir: i64) -> NovelView {
    let safe_w = wv.max(1) as f64;
    let ratio = (col as f64 / safe_w).clamp(0.0, 1.0) as f32;
    let pct = col as f64 / safe_w * 100.0;
    let margin = (((wv - col) as f64) / 2.0).round().max(0.0) as i64;
    let warn = col > wv;
    let rot = if rot_on {
        format!(
            "跨页{} 90°",
            if rot_dir == 1 {
                "顺时针"
            } else {
                "逆时针"
            }
        )
    } else {
        "跨页不旋转".to_owned()
    };
    NovelView {
        col_px: format!("{col} px"),
        ratio,
        ratio_text: format!("版心占屏宽 {pct:.1}%，左右各留 {margin} px"),
        warn,
        summary: format!("屏幕 {wv}×{hv} · 版心 {col} · {rot}"),
        suffix: format!("_{hv}屏"),
    }
}

/// Studio `updateOutPreview()`: sample output name for the current module,
/// target suffix and output mode.
pub fn out_preview_text(cfg: &Config, comic_target: &Target) -> String {
    let novel = cfg.module == "novel";
    let sample = if novel {
        "某轻小说 卷01.epub"
    } else {
        "某漫画 卷01.epub"
    };
    let suffix = if novel {
        format!("_{}屏", cfg.nv_h)
    } else {
        format!("_{}高", comic_target.h)
    };
    let stem = sample.strip_suffix(".epub").unwrap_or(sample);
    let out_name = format!("{stem}{suffix}.epub");
    match cfg.out_mode.as_str() {
        "inplace" => format!("{sample} → 同名覆盖原文件（处理前会再次确认）"),
        "custom" => {
            let d = cfg.out_dir.trim().trim_end_matches(['/', '\\']);
            let shown = if d.is_empty() {
                "（未选择输出文件夹）"
            } else {
                d
            };
            format!("{sample} → {shown}\\{out_name}")
        }
        _ => format!("{sample} → {out_name}"),
    }
}

/// Processing summary carried by the engine's `done` event (for the footer).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DoneSummary {
    pub done: usize,
    pub skipped: usize,
    pub failed: usize,
    pub stopped: bool,
}

/// Footer status after a processing run (Studio `done` handler).
pub fn done_status_text(d: &DoneSummary) -> (String, Tone) {
    let prefix = if d.stopped { "已停止" } else { "完成" };
    let text = format!(
        "{prefix}：成功 {} · 跳过 {} · 失败 {}",
        d.done, d.skipped, d.failed
    );
    let tone = if d.stopped {
        Tone::Warning
    } else if d.failed > 0 {
        Tone::Danger
    } else {
        Tone::Success
    };
    (text, tone)
}

/// Combined two-level progress fraction (Studio `updateBusyStatus` run branch):
/// finished books + current book's image fraction over the total.
pub fn run_progress_frac(i: usize, n: usize, sub: Option<(usize, usize)>) -> f32 {
    if n == 0 || i == 0 {
        return 0.0;
    }
    let subf = match sub {
        Some((a, b)) if b > 0 => (a.min(b) as f32 / b as f32) * 0.999,
        _ => 0.0,
    };
    (((i - 1) as f32 + subf) / n as f32).clamp(0.0, 1.0)
}

/// Footer state model (busy scan / busy run / last done / idle summary).
#[derive(Debug, Clone, PartialEq)]
pub struct FooterModel {
    pub text: String,
    pub tone: Tone,
    /// Progress bar fill 0..=1 while busy.
    pub frac: Option<f32>,
    /// Second-level (`图片 a/b`) text while processing.
    pub sub_text: String,
    pub busy: bool,
    /// True while a processing run (not scan) is active.
    pub running: bool,
}

/// Studio `updateBusyStatus` / `idleStatus` combined.
#[allow(clippy::too_many_arguments)]
pub fn footer_model(
    stats: &ScanStats,
    has_files: bool,
    module: &str,
    busy: bool,
    phase: &str,
    stopping: bool,
    last_apply: bool,
    progress: Option<(usize, usize)>,
    sub: Option<(usize, usize)>,
    last_done: Option<&DoneSummary>,
) -> FooterModel {
    if busy {
        if stopping {
            let frac = if phase == "run" {
                progress.map(|(i, n)| run_progress_frac(i, n, sub))
            } else {
                progress.map(|(i, n)| if n > 0 { i as f32 / n as f32 } else { 0.0 })
            };
            return FooterModel {
                text: "正在停止…".to_owned(),
                tone: Tone::Warning,
                frac,
                sub_text: String::new(),
                busy: true,
                running: phase == "run",
            };
        }
        return match phase {
            "scan" => {
                let (text, tone) = footer_status(stats, has_files, module, true, progress);
                let frac = progress.map(|(i, n)| if n > 0 { i as f32 / n as f32 } else { 0.0 });
                FooterModel {
                    text,
                    tone,
                    frac,
                    sub_text: String::new(),
                    busy: true,
                    running: false,
                }
            }
            "run" => {
                let (i, n) = progress.unwrap_or((0, 0));
                let verb = if last_apply {
                    "正在处理"
                } else {
                    "预演扫描"
                };
                let text = if i > 0 {
                    format!("{verb} {} / {n}", i.min(n))
                } else {
                    "准备处理…".to_owned()
                };
                let frac = if i > 0 {
                    Some(run_progress_frac(i, n, sub))
                } else {
                    Some(0.0)
                };
                let sub_text = sub
                    .map(|(a, b)| format!("图片 {a}/{b}"))
                    .unwrap_or_default();
                FooterModel {
                    text,
                    tone: Tone::Accent,
                    frac,
                    sub_text,
                    busy: true,
                    running: true,
                }
            }
            _ => FooterModel {
                text: "正在准备…".to_owned(),
                tone: Tone::Accent,
                frac: None,
                sub_text: String::new(),
                busy: true,
                running: false,
            },
        };
    }
    if let Some(d) = last_done {
        let (text, tone) = done_status_text(d);
        return FooterModel {
            text,
            tone,
            frac: None,
            sub_text: String::new(),
            busy: false,
            running: false,
        };
    }
    let (text, tone) = footer_status(stats, has_files, module, false, None);
    FooterModel {
        text,
        tone,
        frac: None,
        sub_text: String::new(),
        busy: false,
        running: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn comic_infos() -> (Vec<String>, HashMap<String, Value>) {
        let files: Vec<String> = [
            "D:/漫画/进击的巨人_卷01.epub",
            "D:/漫画/进击的巨人_卷02.epub",
            "D:/漫画/深海迷航_01.zip",
            "D:/漫画/深海迷航_02.cbz",
            "D:/漫画/设定资料集_文字版.epub",
            "D:/漫画/旧收藏合集.mobi",
            "D:/漫画/破损文件.epub",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let mut infos = HashMap::new();
        let mut put = |path: &str, v: Value| {
            infos.insert(path.to_string(), v);
        };
        put(
            &files[0],
            json!({"path": files[0], "size_mb": 128.4, "n_img": 186, "h_med": 2048, "h_min": 2030, "h_max": 2060, "kind": "comic", "verdict": "需缩小", "err": ""}),
        );
        put(
            &files[1],
            json!({"path": files[1], "size_mb": 131.7, "n_img": 190, "h_med": 1920, "h_min": 1918, "h_max": 1922, "kind": "comic", "verdict": "点对点", "err": ""}),
        );
        put(
            &files[2],
            json!({"path": files[2], "size_mb": 96.2, "n_img": 214, "h_med": 1600, "h_min": 1580, "h_max": 1640, "kind": "comic", "verdict": "需放大", "err": ""}),
        );
        put(
            &files[3],
            json!({"path": files[3], "size_mb": 88.3, "n_img": 198, "h_med": 1920, "h_min": 1916, "h_max": 1924, "kind": "comic", "verdict": "点对点", "err": ""}),
        );
        put(
            &files[4],
            json!({"path": files[4], "size_mb": 1.9, "n_img": 0, "h_med": 0, "h_min": 0, "h_max": 0, "kind": "text", "verdict": "文字版", "err": ""}),
        );
        put(
            &files[5],
            json!({"path": files[5], "size_mb": 12.6, "n_img": 120, "h_med": 1920, "h_min": 1910, "h_max": 1930, "kind": "comic", "verdict": "点对点", "err": ""}),
        );
        put(
            &files[6],
            json!({"path": files[6], "size_mb": 0.3, "n_img": 0, "h_med": 0, "h_min": 0, "h_max": 0, "kind": "", "verdict": "读取失败", "err": "File is not a zip file"}),
        );
        (files, infos)
    }

    #[test]
    fn stats_and_toolbar_match_studio_for_comic_and_novel() {
        let (files, infos) = comic_infos();
        let no_cal = true;
        let st = compute_stats(&files, &infos, "comic", no_cal);
        assert_eq!(st.total, 7);
        assert_eq!(st.need, 2);
        assert_eq!(st.ok, 2);
        assert_eq!(st.text, 1);
        assert_eq!(st.kf8, 1);
        assert_eq!(st.bad, 1);
        let sub = toolbar_subtitle(&st, true, "comic");
        assert_eq!(
            sub,
            "7 本书 · 2 本待处理 · 文字版 1 本 · 需 Calibre 1 本 · 失败 1 本"
        );
        let (sum, tone) = scan_summary_text(&st, true, "comic");
        assert_eq!(
            sum,
            "扫描完成：需处理 2 本 · 点对点 2 本 · 文字版 1 本 · 需 Calibre 1 本 · 失败 1 本"
        );
        assert_eq!(tone, Tone::Danger);

        // With Calibre present the KF8 book is treated as a normal comic row.
        let st2 = compute_stats(&files, &infos, "comic", false);
        assert_eq!(st2.kf8, 0);
        let (sum2, _) = scan_summary_text(&st2, true, "comic");
        assert!(!sum2.contains("需 Calibre"), "{sum2}");

        // Novel stats use `need` + unrecognized counts.
        let nfiles: Vec<String> = (0..3).map(|i| format!("D:/小说/book{i}.epub")).collect();
        let mut ninfos = HashMap::new();
        ninfos.insert(
            nfiles[0].clone(),
            json!({"path": nfiles[0], "size_mb": 2.0, "page": 2, "mixed": 1, "text": 3, "need": 3, "unrecognized": 1, "err": ""}),
        );
        ninfos.insert(
            nfiles[1].clone(),
            json!({"path": nfiles[1], "size_mb": 1.0, "page": 0, "mixed": 0, "text": 4, "need": 0, "unrecognized": 0, "err": ""}),
        );
        ninfos.insert(
            nfiles[2].clone(),
            json!({"path": nfiles[2], "size_mb": 1.0, "page": 0, "mixed": 0, "text": 0, "need": null, "unrecognized": 0, "err": ""}),
        );
        let ns = compute_stats(&nfiles, &ninfos, "novel", true);
        assert_eq!(
            (ns.total, ns.need, ns.need_imgs, ns.ok, ns.kf8, ns.bad),
            (3, 1, 3, 1, 0, 0)
        );
        assert_eq!(ns.unrec, 1);
        assert_eq!(
            toolbar_subtitle(&ns, true, "novel"),
            "3 本书 · 1 本待处理 · 未识别图 1 张"
        );
        let (nsum, ntone) = scan_summary_text(&ns, true, "novel");
        assert_eq!(nsum, "扫描完成：需处理 1 本（共 3 张） · 已适配 1 本");
        assert_eq!(ntone, Tone::Warning);
    }

    #[test]
    fn row_cells_and_status_pills_mirror_studio() {
        let (files, infos) = comic_infos();
        let r0 = row_model(&files[0], infos.get(&files[0]), "comic", true, false);
        assert_eq!(r0.name, "进击的巨人_卷01.epub");
        assert_eq!(r0.dir, "D:/漫画");
        assert_eq!(r0.fmt.badge, "EPUB");
        assert_eq!(r0.cells, vec!["EPUB", "128.4 MB", "186", "2048"]);
        assert_eq!(r0.height_range.as_deref(), Some("2030–2060"));
        assert_eq!(r0.status.text, "需缩小");
        assert_eq!(r0.status.tone, Tone::Warning);

        // KF8 without Calibre -> 需 Calibre
        let r5 = row_model(&files[5], infos.get(&files[5]), "comic", true, false);
        assert_eq!(r5.status.text, "需 Calibre");
        assert_eq!(r5.fmt.badge, "MOBI");
        let r5b = row_model(&files[5], infos.get(&files[5]), "comic", false, false);
        assert_eq!(r5b.status.text, "点对点");
        assert_eq!(r5b.cells, vec!["MOBI", "12.6 MB", "120", "1920"]);

        // Text book -> 图片/高度 are em dashes
        let r4 = row_model(&files[4], infos.get(&files[4]), "comic", true, false);
        assert_eq!(r4.cells, vec!["EPUB", "1.9 MB", "—", "—"]);
        assert_eq!(r4.status.text, "文字版");
        assert_eq!(r4.status.tone, Tone::Muted);

        // Broken book -> 读取失败 (danger), size still shown
        let r6 = row_model(&files[6], infos.get(&files[6]), "comic", true, false);
        assert_eq!(r6.status.text, "读取失败");
        assert_eq!(r6.status.tone, Tone::Danger);
        assert_eq!(r6.cells, vec!["EPUB", "0.3 MB", "0", "—"]);

        // Missing / wrong-module info -> 扫描中 / 未扫描
        let pending = row_model(&files[0], None, "comic", true, true);
        assert_eq!(pending.status.text, "扫描中");
        assert!(pending.status.spinner);
        assert_eq!(pending.cells[1], "—");
        let wrong_module = row_model(
            &files[0],
            Some(&json!({"need": 1, "path": "x"})),
            "comic",
            true,
            false,
        );
        assert_eq!(wrong_module.status.text, "未扫描");
        assert_eq!(wrong_module.cells[2], "—");

        // Novel row: 插图页 / 混排页 / 未识别 + 需处理 N 张
        let info = json!({"path": "D:/小说/a.epub", "size_mb": 2.5, "page": 4, "mixed": 2, "text": 9, "need": 5, "unrecognized": 3, "err": ""});
        let rn = row_model("D:/小说/a.epub", Some(&info), "novel", true, false);
        assert_eq!(rn.cells, vec!["EPUB", "2.5 MB", "4", "2", "3"]);
        assert_eq!(rn.status.text, "需处理 5 张");
        assert_eq!(rn.status.tone, Tone::Warning);
        let info0 = json!({"path": "x", "size_mb": 0.0, "page": 0, "mixed": 0, "text": 5, "need": 0, "unrecognized": 0, "err": ""});
        let r0n = row_model("D:/小说/b.epub", Some(&info0), "novel", true, false);
        assert_eq!(r0n.cells, vec!["EPUB", "—", "0", "0", "0"]);
        assert_eq!(r0n.status.text, "已适配");
        assert_eq!(r0n.status.tone, Tone::Success);
    }

    #[test]
    fn headers_filters_presets_and_footer_texts() {
        assert_eq!(
            column_headers("comic"),
            vec!["文件", "格式", "体积", "图片", "高度", "状态", ""]
        );
        assert_eq!(
            column_headers("novel"),
            vec![
                "文件",
                "格式",
                "体积",
                "插图页",
                "混排页",
                "未识别",
                "状态",
                ""
            ]
        );
        assert_eq!(FILTERS.len(), 4);
        assert_eq!(filter_label("spline"), "Spline（推荐 · 锐利自然）");
        assert_eq!(filter_label("lanczos"), "Lanczos（经典锐利）");
        assert_eq!(filter_label("bogus"), FILTERS[0].1);

        assert_eq!(PRESETS.len(), 12);
        let (w, h) = (preset_width(1920), 1920);
        assert_eq!((w, h), (1440, 1920));
        assert_eq!((preset_width(1448), 1448), (1086, 1448));
        assert_eq!(preset_width(800), 600);
        assert_eq!(preset_width(3200), 2400);

        let empty = ScanStats::default();
        assert_eq!(
            toolbar_subtitle(&empty, false, "comic"),
            "还没有文件 · 添加或拖入 EPUB / ZIP / PDF / MOBI"
        );
        let (sum, tone) = footer_status(&empty, false, "comic", false, None);
        assert_eq!(sum, "就绪 · 添加或拖入 EPUB / ZIP / PDF / MOBI 开始");
        assert_eq!(tone, Tone::Muted);
        let (scanning, st_tone) = footer_status(&empty, true, "comic", true, Some((3, 7)));
        assert_eq!(scanning, "正在扫描 3/7");
        assert_eq!(st_tone, Tone::Accent);
        let (prep, _) = footer_status(&empty, true, "comic", true, None);
        assert_eq!(prep, "准备扫描…");
        assert_eq!(size_text(0.0), "—");
        assert_eq!(size_text(0.34), "0.3 MB");
    }

    #[test]
    fn device_view_matches_studio_meta_note_and_uncertain_rules() {
        let dev = |model: &str, w, h, inch, ppi, certain, note: &str| DynamicDevice {
            model: model.to_owned(),
            w,
            h,
            inch,
            ppi,
            certain,
            note: note.to_owned(),
        };
        // Redundant pure-size note is hidden.
        let d = dev("Ocean 3 Plus", 1440, 1920, 8.0, 300, true, "8 英寸 300 ppi");
        let v = device_view(Some(&d));
        assert_eq!(v.resolution, "1440 × 1920");
        assert_eq!(v.meta, "8 英寸 · 300 ppi");
        assert_eq!(v.note, None);
        assert!(!v.uncertain);
        // Different note text is shown; uncertain device is flagged.
        let d = dev("X", 1072, 1448, 7.0, 300, false, "参数来自官方说明");
        let v = device_view(Some(&d));
        assert_eq!(v.meta, "7 英寸 · 300 ppi");
        assert_eq!(v.note.as_deref(), Some("参数来自官方说明"));
        assert!(v.uncertain);
        // Note with comma variant is also redundant; decimal inch kept.
        let d = dev("Y", 1440, 1920, 10.3, 227, true, "10.3 英寸，227 ppi");
        let v = device_view(Some(&d));
        assert_eq!(v.note, None);
        assert_eq!(v.meta, "10.3 英寸 · 227 ppi");
        // Missing ppi / inch placeholders.
        let d = dev("Z", 600, 800, 0.0, 0, true, "");
        let v = device_view(Some(&d));
        assert_eq!(v.meta, "分辨率");
        assert_eq!(v.note, None);
        // No device.
        let v = device_view(None);
        assert_eq!(v.resolution, "—");
        assert_eq!(v.meta, "未选择型号");
        assert!(!v.uncertain);
    }

    #[test]
    fn novel_view_matches_studio_ratio_summary_and_warning() {
        let v = novel_view(1440, 1920, 1300, true, 2);
        assert_eq!(v.col_px, "1300 px");
        assert!((v.ratio - 1300.0 / 1440.0).abs() < 1e-6);
        assert_eq!(v.ratio_text, "版心占屏宽 90.3%，左右各留 70 px");
        assert!(!v.warn);
        assert_eq!(v.summary, "屏幕 1440×1920 · 版心 1300 · 跨页逆时针 90°");
        assert_eq!(v.suffix, "_1920屏");
        // Clockwise and rotation disabled.
        let v = novel_view(1072, 1448, 960, true, 1);
        assert_eq!(v.summary, "屏幕 1072×1448 · 版心 960 · 跨页顺时针 90°");
        assert_eq!(v.ratio_text, "版心占屏宽 89.6%，左右各留 56 px");
        let v = novel_view(1440, 1920, 1300, false, 2);
        assert_eq!(v.summary, "屏幕 1440×1920 · 版心 1300 · 跨页不旋转");
        // Column wider than screen -> warning, ratio clamped, margin 0.
        let v = novel_view(1000, 1400, 1200, true, 2);
        assert!(v.warn);
        assert_eq!(v.ratio, 1.0);
        assert_eq!(v.ratio_text, "版心占屏宽 120.0%，左右各留 0 px");
    }

    #[test]
    fn out_preview_text_matches_studio_mode_variants() {
        let mut cfg = Config::default();
        let comic = Target::new(1440, 1920);
        assert_eq!(
            out_preview_text(&cfg, &comic),
            "某漫画 卷01.epub → 某漫画 卷01_1920高.epub"
        );
        // Manual comic target changes the suffix.
        cfg.mode = "manual".to_owned();
        cfg.width = 1200;
        cfg.height = 1600;
        assert!(out_preview_text(&cfg, &Target::new(1200, 1600)).contains("_1600高.epub"));
        // Custom dir (trailing slashes trimmed; empty placeholder).
        cfg.out_mode = "custom".to_owned();
        cfg.out_dir = "D:/out/".to_owned();
        assert_eq!(
            out_preview_text(&cfg, &Target::new(1440, 1920)),
            "某漫画 卷01.epub → D:/out\\某漫画 卷01_1920高.epub"
        );
        cfg.out_dir = "   ".to_owned();
        assert_eq!(
            out_preview_text(&cfg, &Target::new(1440, 1920)),
            "某漫画 卷01.epub → （未选择输出文件夹）\\某漫画 卷01_1920高.epub"
        );
        // Inplace.
        cfg.out_mode = "inplace".to_owned();
        assert_eq!(
            out_preview_text(&cfg, &Target::new(1440, 1920)),
            "某漫画 卷01.epub → 同名覆盖原文件（处理前会再次确认）"
        );
        // Novel sample and suffix.
        cfg.module = "novel".to_owned();
        cfg.nv_h = 1680;
        cfg.out_mode = "same".to_owned();
        assert_eq!(
            out_preview_text(&cfg, &comic),
            "某轻小说 卷01.epub → 某轻小说 卷01_1680屏.epub"
        );
    }

    #[test]
    fn footer_model_scan_run_done_and_idle() {
        let stats = ScanStats::default();
        let done = DoneSummary {
            done: 3,
            skipped: 1,
            failed: 0,
            stopped: false,
        };
        // Idle with files -> scan summary from stats.
        let m = footer_model(
            &stats, false, "comic", false, "", false, true, None, None, None,
        );
        assert_eq!(m.text, "就绪 · 添加或拖入 EPUB / ZIP / PDF / MOBI 开始");
        assert!(m.frac.is_none() && !m.busy);
        // Last done wins while idle.
        let m = footer_model(
            &stats,
            true,
            "comic",
            false,
            "",
            false,
            true,
            None,
            None,
            Some(&done),
        );
        assert_eq!(m.text, "完成：成功 3 · 跳过 1 · 失败 0");
        assert_eq!(m.tone, Tone::Success);
        // Stopped done.
        let d2 = DoneSummary {
            stopped: true,
            failed: 2,
            ..done
        };
        let m = footer_model(
            &stats,
            true,
            "comic",
            false,
            "",
            false,
            true,
            None,
            None,
            Some(&d2),
        );
        assert_eq!(m.text, "已停止：成功 3 · 跳过 1 · 失败 2");
        assert_eq!(m.tone, Tone::Warning);
        // Scanning busy.
        let m = footer_model(
            &stats,
            true,
            "comic",
            true,
            "scan",
            false,
            true,
            Some((2, 4)),
            None,
            None,
        );
        assert_eq!(m.text, "正在扫描 2/4");
        assert_eq!(m.frac, Some(0.5));
        assert!(!m.running);
        // Running busy: combined fraction uses sub progress and sub text.
        let m = footer_model(
            &stats,
            true,
            "comic",
            true,
            "run",
            false,
            true,
            Some((2, 4)),
            Some((1, 2)),
            None,
        );
        assert_eq!(m.text, "正在处理 2 / 4");
        assert_eq!(m.sub_text, "图片 1/2");
        assert!(m.running);
        let want = (1.0 + 0.5 * 0.999) / 4.0;
        assert!((m.frac.unwrap() - want).abs() < 1e-4);
        // Preview run verb.
        let m = footer_model(
            &stats,
            true,
            "comic",
            true,
            "run",
            false,
            false,
            Some((0, 4)),
            Some((3, 4)),
            None,
        );
        assert_eq!(m.text, "准备处理…");
        assert_eq!(m.frac, Some(0.0));
        assert_eq!(m.sub_text, "图片 3/4");
        // Stopping.
        let m = footer_model(
            &stats,
            true,
            "comic",
            true,
            "run",
            true,
            true,
            Some((2, 4)),
            None,
            None,
        );
        assert_eq!(m.text, "正在停止…");
        assert_eq!(m.tone, Tone::Warning);
        // run_progress_frac edge cases.
        assert_eq!(run_progress_frac(0, 4, Some((1, 2))), 0.0);
        assert_eq!(run_progress_frac(4, 4, None), 0.75);
        assert_eq!(run_progress_frac(2, 0, None), 0.0);
    }
}
