//! Comic-mode pure planning rules, ported from `MangaResize/resize_core.py` (node 5).
//!
//! Scope: `Target`, `Options`, `rot_of` (SPREAD_RATIO = 1.15), `plan_image`,
//! `verdict_of`, constants (`FILTERS`, `POINT_TOLERANCE`, `SPREAD_RATIO`,
//! `TEXT_LIMIT`). File scanning, rewriting and image resizing arrive later.

/// Allowed resampling filter names (Python `resize_core.FILTERS`).
pub const FILTERS: &[&str] = &["spline", "lanczos", "bicubic", "bilinear"];
/// Pixel difference within which a dimension counts as "already point-perfect".
pub const POINT_TOLERANCE: i64 = 2;
/// Width/height ratio above which a page counts as a spread (1.15: catches 1.5:1 and 2:1,
/// not near-square pages such as 1200x1100).
pub const SPREAD_RATIO: f64 = 1.15;
/// Text characters above this make an EPUB a text book (Python `TEXT_LIMIT`).
pub const TEXT_LIMIT: usize = 20000;

/// Target screen box `(w, h)` in portrait orientation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Target {
    pub w: u32,
    pub h: u32,
}

impl Target {
    /// Python `Target.__init__`: `w = max(1, int(w)); h = max(1, int(h))`.
    pub fn new(w: i64, h: i64) -> Self {
        Self {
            w: w.max(1) as u32,
            h: h.max(1) as u32,
        }
    }

    /// Python `Target.plan`: scale to fit inside the box (no crop), round with
    /// Python's banker's rounding (`round` = ties-to-even), then make each side even
    /// with minimum 2.
    pub fn plan(&self, w: u32, h: u32) -> (u32, u32) {
        debug_assert!(w > 0 && h > 0, "Target::plan requires positive image size");
        let s = (self.w as f64 / w as f64).min(self.h as f64 / h as f64);
        let mut tw = (w as f64 * s).round_ties_even() as i64;
        let mut th = (h as f64 * s).round_ties_even() as i64;
        tw = (tw + (tw % 2)).max(2);
        th = (th + (th % 2)).max(2);
        (tw as u32, th as u32)
    }

    /// Python `Target.is_point`: within `POINT_TOLERANCE` on either side.
    pub fn is_point(&self, tw: u32, th: u32) -> bool {
        (th as i64 - self.h as i64).abs() <= POINT_TOLERANCE
            || (tw as i64 - self.w as i64).abs() <= POINT_TOLERANCE
    }

    /// Python `Target.suffix`.
    pub fn suffix(&self) -> String {
        format!("_{}高", self.h)
    }

    /// Python `Target.label`.
    pub fn label(&self) -> String {
        format!("等比撑满 {}×{}", self.w, self.h)
    }
}

/// Python `os.cpu_count() or 4` capped at 8, used as default worker count.
fn default_workers() -> usize {
    let cpu = std::thread::available_parallelism()
        .map(|n| n.get() as i64)
        .unwrap_or(4);
    cpu.clamp(1, 8) as usize
}

/// Resize options, mirroring the subset of Python `Options` used by planning.
#[derive(Debug, Clone, PartialEq)]
pub struct Options {
    pub filter: String,
    pub quality: u8,
    pub overwrite: bool,
    pub keep_mtime: bool,
    pub ffmpeg: Option<String>,
    pub calibre: Option<String>,
    pub workers: usize,
    pub rotate_spread: bool,
    pub rotate_dir: u8,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            filter: "spline".to_owned(),
            quality: 2,
            overwrite: false,
            keep_mtime: false,
            ffmpeg: None,
            calibre: None,
            workers: default_workers(),
            rotate_spread: false,
            rotate_dir: 1,
        }
    }
}

impl Options {
    /// Python `Options(filter_name="spline", quality=2, ...)`: invalid filter falls
    /// back to `"spline"`, quality is clamped to `1..=8`, rotate_dir is `2` only when
    /// exactly 2 else `1`.
    pub fn new(filter_name: &str, quality: i64) -> Self {
        let filter = if FILTERS.contains(&filter_name) {
            filter_name
        } else {
            "spline"
        };
        Self {
            filter: filter.to_owned(),
            quality: quality.clamp(1, 8) as u8,
            ..Self::default()
        }
    }

    /// Set spread-rotation fields with Python's `rotate_dir` semantics.
    pub fn with_rotate(mut self, rotate_spread: bool, rotate_dir: i64) -> Self {
        self.rotate_spread = rotate_spread;
        self.rotate_dir = if rotate_dir == 2 { 2 } else { 1 };
        self
    }

    /// Python `Options.rot_of`: only vertical targets + clearly wide images rotate.
    pub fn rot_of(&self, w: u32, h: u32, target_w: u32, target_h: u32) -> u8 {
        if !self.rotate_spread {
            return 0;
        }
        if target_w >= target_h {
            return 0;
        }
        if (w as f64) < (h as f64) * SPREAD_RATIO {
            return 0;
        }
        self.rotate_dir
    }
}

/// Python `resize_core.plan_image`: maybe rotate 90° (swap w/h), then fit into target.
pub fn plan_image(w: u32, h: u32, target: &Target, opts: &Options) -> (u32, u32, u8) {
    let rot = opts.rot_of(w, h, target.w, target.h);
    let (w, h) = if rot != 0 { (h, w) } else { (w, h) };
    let (tw, th) = target.plan(w, h);
    (tw, th, rot)
}

/// Minimal scan info needed by `verdict_of` (Python `info` dict subset).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VerdictInfo<'a> {
    /// `"text"` / `"comic"` / `""` ... (Python `info.get("kind")`).
    pub kind: &'a str,
    pub n_img: u32,
    pub w_med: i64,
    pub h_med: i64,
}

impl<'a> VerdictInfo<'a> {
    pub fn new(kind: &'a str, n_img: u32, w_med: i64, h_med: i64) -> Self {
        Self {
            kind,
            n_img,
            w_med,
            h_med,
        }
    }
}

/// Python `resize_core.verdict_of` (no file I/O).
pub fn verdict_of(info: &VerdictInfo<'_>, target: &Target) -> &'static str {
    if info.kind == "text" {
        return "文字版";
    }
    if info.n_img == 0 {
        return "无图片";
    }
    if info.w_med <= 0 || info.h_med <= 0 {
        return "";
    }
    let (tw, th) = target.plan(info.w_med as u32, info.h_med as u32);
    if (tw as i64 - info.w_med).abs() <= POINT_TOLERANCE
        && (th as i64 - info.h_med).abs() <= POINT_TOLERANCE
    {
        return "点对点";
    }
    if (tw as i64) > info.w_med {
        "需放大"
    } else {
        "需缩小"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn target_plan_matches_python_examples() {
        let t = Target::new(1440, 1920);
        assert_eq!(t.plan(600, 800), (1440, 1920));
        assert_eq!(t.plan(1200, 600), (1440, 720));
        assert_eq!(t.plan(1440, 1920), (1440, 1920));
        assert_eq!(t.plan(4000, 4000), (1440, 1440));
        // 1x1 into a 1440x1920 target fills the width; odd results round up to even
        assert_eq!(t.plan(1, 1), (1440, 1440));
        assert_eq!(Target::new(2, 2).plan(1, 1), (2, 2));
        assert_eq!(Target::new(3, 3).plan(1, 1), (4, 4));
    }

    #[test]
    fn python_round_is_ties_to_even() {
        // The key difference from Rust's f64::round (half away from zero).
        assert_eq!((2.5_f64).round_ties_even(), 2.0);
        assert_eq!((3.5_f64).round_ties_even(), 4.0);
        assert_eq!((0.5_f64).round_ties_even(), 0.0);
        assert_eq!((2.5_f64).round(), 3.0);
    }

    #[test]
    fn options_normalization() {
        let o = Options::new("bogus", 99);
        assert_eq!(o.filter, "spline");
        assert_eq!(o.quality, 8);
        let o = Options::new("lanczos", -5);
        assert_eq!(o.filter, "lanczos");
        assert_eq!(o.quality, 1);
        assert_eq!(o.rotate_dir, 1);
        assert_eq!(o.clone().with_rotate(true, 2).rotate_dir, 2);
        assert_eq!(o.with_rotate(true, 7).rotate_dir, 1);
    }

    #[test]
    fn rot_of_spread_threshold_and_orientation() {
        let opts = Options::new("spline", 2).with_rotate(true, 1);
        // 2:1 wide on a portrait target -> rotate
        assert_eq!(opts.rot_of(1200, 600, 1440, 1920), 1);
        // exactly at 1.15 ratio -> rotates (not <)
        assert_eq!(opts.rot_of(1150, 1000, 1440, 1920), 1);
        assert_eq!(opts.rot_of(1149, 1000, 1440, 1920), 0);
        // portrait image -> no rotate
        assert_eq!(opts.rot_of(600, 1200, 1440, 1920), 0);
        // landscape target -> never rotate
        assert_eq!(opts.rot_of(1200, 600, 1920, 1440), 0);
        // switch off
        let off = Options::new("spline", 2).with_rotate(false, 1);
        assert_eq!(off.rot_of(1200, 600, 1440, 1920), 0);
    }

    #[test]
    fn plan_image_swaps_when_rotating() {
        let target = Target::new(1440, 1920);
        let on = Options::new("spline", 2).with_rotate(true, 2);
        assert_eq!(plan_image(1200, 600, &target, &on), (960, 1920, 2));
        let off = Options::new("spline", 2);
        assert_eq!(plan_image(1200, 600, &target, &off), (1440, 720, 0));
    }

    #[test]
    fn verdict_basics() {
        let t = Target::new(1440, 1920);
        assert_eq!(verdict_of(&VerdictInfo::new("text", 0, 0, 0), &t), "文字版");
        assert_eq!(
            verdict_of(&VerdictInfo::new("comic", 0, 800, 1000), &t),
            "无图片"
        );
        assert_eq!(verdict_of(&VerdictInfo::new("comic", 2, 0, 1000), &t), "");
        assert_eq!(verdict_of(&VerdictInfo::new("comic", 2, 800, 0), &t), "");
        assert_eq!(
            verdict_of(&VerdictInfo::new("comic", 1, 1440, 1920), &t),
            "点对点"
        );
        assert_eq!(
            verdict_of(&VerdictInfo::new("comic", 1, 1, 1), &t),
            "需放大"
        );
        assert_eq!(
            verdict_of(&VerdictInfo::new("comic", 1, 4000, 4000), &t),
            "需缩小"
        );
    }
}
