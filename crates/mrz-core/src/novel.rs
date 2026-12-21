//! Novel-mode pure planning rules, ported from `MangaResize/novel_core.py` (node 5).
//!
//! Scope: `NovelTarget`, `plan` / `rot_of` (ROT_RATIO = 1.35), `plan_page`
//! (Python `_plan_page`), constants `MIN_SIDE`, `ROT_RATIO`, `TOLERANCE`.
//! Page classification / scanning / rewriting arrive in nodes 14-17.
//!
//! Difference from comic mode: the rotation direction lives on the target
//! (`NovelTarget`) so scan and process share the same policy object.

/// Short side below this is treated as an icon / divider and left alone.
pub const MIN_SIDE: u32 = 400;
/// Full-page illustration aspect ratio above which a 90° rotation applies
/// (4:3 landscape illustrations should not rotate).
pub const ROT_RATIO: f64 = 1.35;
/// Within 1% of the target counts as already good enough (no re-encode).
pub const TOLERANCE: f64 = 0.01;

/// Target screen plus mixed-page column width and spread-rotation policy.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NovelTarget {
    pub w: u32,
    pub h: u32,
    pub column: u32,
    pub rot_on: bool,
    pub rot_dir: u8,
}

impl NovelTarget {
    /// Python `NovelTarget(screen_w=1440, screen_h=1920, column_w=1300, rot_on=True, rot_dir=1)`.
    pub fn new(screen_w: i64, screen_h: i64, column_w: i64, rot_on: bool, rot_dir: i64) -> Self {
        let w = screen_w.max(200) as u32;
        let h = screen_h.max(200) as u32;
        let column = column_w.min(w as i64).max(100) as u32;
        let rot_dir = if rot_dir == 2 { 2 } else { 1 };
        Self {
            w,
            h,
            column,
            rot_on,
            rot_dir,
        }
    }

    /// Python `NovelTarget.plan`: fit into the screen without crop, banker's rounding,
    /// min 2, then round up to even.
    pub fn plan(&self, w: u32, h: u32) -> (u32, u32) {
        debug_assert!(
            w > 0 && h > 0,
            "NovelTarget::plan requires positive image size"
        );
        let s = (self.w as f64 / w as f64).min(self.h as f64 / h as f64);
        let mut tw = ((w as f64 * s).round_ties_even() as i64).max(2);
        let mut th = ((h as f64 * s).round_ties_even() as i64).max(2);
        tw += tw % 2;
        th += th % 2;
        (tw as u32, th as u32)
    }

    /// Python `NovelTarget.rot_of`: switch on, vertical target, w >= 1.35*h.
    pub fn rot_of(&self, w: u32, h: u32) -> u8 {
        if !self.rot_on {
            return 0;
        }
        if self.w >= self.h {
            return 0;
        }
        if (w as f64) < (h as f64) * ROT_RATIO {
            return 0;
        }
        self.rot_dir
    }

    /// Python `NovelTarget.suffix`.
    pub fn suffix(&self) -> String {
        format!("_{}屏", self.h)
    }

    /// Python `NovelTarget.label`.
    pub fn label(&self) -> String {
        let mut txt = format!("屏幕 {}×{}，版心 {}", self.w, self.h, self.column);
        if self.rot_on {
            txt.push_str(&format!(
                "，跨页{} 90°",
                if self.rot_dir == 1 {
                    "顺时针"
                } else {
                    "逆时针"
                }
            ));
        } else {
            txt.push_str("，跨页不旋转");
        }
        txt
    }
}

/// Python `novel_core._plan_page`: maybe rotate, swap w/h, then fit to screen.
pub fn plan_page(w: u32, h: u32, target: &NovelTarget) -> (u32, u32, u8) {
    let rot = target.rot_of(w, h);
    let (w, h) = if rot != 0 { (h, w) } else { (w, h) };
    let (tw, th) = target.plan(w, h);
    (tw, th, rot)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_clamps_like_python() {
        let t = NovelTarget::new(100, 100, 50, true, 7);
        assert_eq!((t.w, t.h, t.column, t.rot_dir), (200, 200, 100, 1));
        let t = NovelTarget::new(1440, 1920, 5000, true, 2);
        assert_eq!((t.w, t.h, t.column, t.rot_dir), (1440, 1920, 1440, 2));
    }

    #[test]
    fn plan_and_rot_of_examples() {
        let t = NovelTarget::new(1440, 1920, 1300, true, 1);
        assert_eq!(t.plan(600, 800), (1440, 1920));
        assert_eq!(t.plan(1200, 600), (1440, 720));
        // 10 -> 1440x1440 (width-constrained by the taller screen)
        assert_eq!(t.plan(10, 10), (1440, 1440));
        // rotation: 2:1 wide rotates; 4:3 landscape (ratio 1.333 < 1.35) does not
        assert_eq!(t.rot_of(1200, 600), 1);
        assert_eq!(t.rot_of(800, 600), 0);
        // exactly 1.35 rotates (not <)
        assert_eq!(t.rot_of(1350, 1000), 1);
        assert_eq!(t.rot_of(1349, 1000), 0);
        // landscape target never rotates; switch off never rotates
        assert_eq!(
            NovelTarget::new(1920, 1440, 1300, true, 1).rot_of(1200, 600),
            0
        );
        assert_eq!(
            NovelTarget::new(1440, 1920, 1300, false, 1).rot_of(1200, 600),
            0
        );
    }

    #[test]
    fn plan_page_rotates_and_swaps() {
        let t = NovelTarget::new(1440, 1920, 1300, true, 2);
        assert_eq!(plan_page(1200, 600, &t), (960, 1920, 2));
        assert_eq!(plan_page(800, 600, &t), (1440, 1080, 0));
    }
}
