//! Node 20: calibration screenshot analysis, ported from
//! `MangaResize/novel_core.py::analyze_shot` (`DARK_THRESHOLD = 100`,
//! `MIN_RUN_RATIO = 0.30`, block 2:1 = 4000×2000).
//!
//! Algorithm (identical stages/messages to Python):
//! 1. decode the image; `screen = (w, h)`. Landscape images are rejected
//!    (with a dedicated message when they look like the 2:1 black block
//!    itself, `w >= 1000`), then tiny images (`min(w,h) < 320`).
//! 2. convert to grayscale with Pillow's fixed-point ITU-R 601 luma
//!    (`(r*19595 + g*38470 + b*7471 + 0x8000) >> 16`, alpha ignored), then
//!    threshold: `luma < 100 -> 255`, else `0`.
//! 3. per row find the first maximal dark run of at least
//!    `max(32, int(w * 0.30))` pixels (`_longest_run_since`).
//! 4. group consecutive hit rows (gap <= 2) into bands; keep bands at least
//!    `max(12, int(h * 0.02))` rows tall; median left/right edges; score
//!    `width * height`; pick the highest score (first wins ties).
//! 5. rectangle check: at most 5% of band rows may deviate from the chosen
//!    left/right by > 3 px.
//! 6. sanity: block width <= screen width; expected 2:1 block height
//!    `col_w / 4000 * 2000`; deviation > `max(6, expected * 0.08)` sets `warn`;
//!    column ratio < 0.45 rejects; otherwise `ok = true` and `reason`
//!    describes full-width (`>= 0.985`) or margins.
//!
//! Unreadable/missing images return `ok=false` with
//! `reason = "图片打不开：<error>"` (exact error text differs from Pillow's
//! Python exception; prefix and structure match). All other messages are
//! byte-identical to Python.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::calib_page::{BLOCK_H, BLOCK_W};

/// Pixels darker than this count as black (`novel_core.DARK_THRESHOLD`).
pub const DARK_THRESHOLD: u8 = 100;
/// A row needs a dark run of at least `w * 0.30` px (`novel_core.MIN_RUN_RATIO`).
pub const MIN_RUN_RATIO: f64 = 0.30;

/// Mirrors the Python `analyze_shot` result dict (keys absent there are
/// `None` here; `path` is always the input path string).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShotResult {
    pub ok: bool,
    pub reason: String,
    pub warn: String,
    pub path: String,
    pub screen: Option<(u32, u32)>,
    pub column: Option<u32>,
    pub ratio: Option<f64>,
    pub margin_l: Option<u32>,
    pub margin_r: Option<u32>,
    pub block: Option<(u32, u32)>,
    pub rows: Option<usize>,
}

impl ShotResult {
    fn new(path: &Path) -> Self {
        Self {
            ok: false,
            reason: String::new(),
            warn: String::new(),
            path: path.to_string_lossy().into_owned(),
            screen: None,
            column: None,
            ratio: None,
            margin_l: None,
            margin_r: None,
            block: None,
            rows: None,
        }
    }
}

/// Pillow `convert("L")` fixed-point luma: `(r*19595 + g*38470 + b*7471 + 0x8000) >> 16`.
#[inline]
pub fn luma_pillow(r: u8, g: u8, b: u8) -> u8 {
    let v = (r as u32) * 19595 + (g as u32) * 38470 + (b as u32) * 7471 + 0x8000;
    (v >> 16) as u8
}

/// Python `_longest_run_since(line, b"\xff" * needle_len)`: first maximal run
/// of nonzero bytes whose length is at least `needle_len`, as inclusive
/// `(start, end)`.
fn longest_run_since(line: &[u8], needle_len: usize) -> Option<(usize, usize)> {
    let mut i = 0usize;
    while i < line.len() {
        if line[i] != 0 {
            let start = i;
            while i < line.len() && line[i] != 0 {
                i += 1;
            }
            let end = i - 1;
            if end - start + 1 >= needle_len {
                return Some((start, end));
            }
        } else {
            i += 1;
        }
    }
    None
}

/// Python `_median(seq)`: upper median (`sorted[len // 2]`), non-empty input.
fn upper_median(values: &[usize]) -> usize {
    let mut s = values.to_vec();
    s.sort_unstable();
    s[s.len() / 2]
}

/// Analyze a calibration screenshot file. Mirrors Python `analyze_shot(path)`.
pub fn analyze_shot(path: &Path) -> ShotResult {
    let mut res = ShotResult::new(path);
    let img = match image::open(path) {
        Ok(img) => img,
        Err(e) => {
            res.reason = format!("图片打不开：{e}");
            return res;
        }
    };
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();
    res.screen = Some((w, h));

    if w > h {
        let ratio = w as f64 / h as f64;
        if (ratio - BLOCK_W as f64 / BLOCK_H as f64).abs() < 0.06 && w >= 1000 {
            res.reason = format!(
                "这张是测试页里的那块纯色图本身（{w}×{h}），不是阅读器截图。\
                 请把测试 EPUB 放进阅读器，打开后对书里的那一页截图"
            );
        } else {
            res.reason = format!(
                "这是横向图（{w}×{h}）。标定页是竖屏阅读的，\
                 请对竖屏状态的阅读器截图"
            );
        }
        return res;
    }
    if w.min(h) < 320 {
        res.reason = format!("图太小（{w}×{h}），不像设备截图");
        return res;
    }

    // Grayscale + threshold exactly like Pillow convert("L") / point().
    let mut binary = vec![0u8; (w as usize) * (h as usize)];
    for (i, px) in rgba.pixels().enumerate() {
        let l = luma_pillow(px[0], px[1], px[2]);
        binary[i] = if l < DARK_THRESHOLD { 255 } else { 0 };
    }
    let wu = w as usize;
    let hu = h as usize;
    let needle_len = std::cmp::max(32, (w as f64 * MIN_RUN_RATIO) as usize);

    type Hit = (usize, usize, usize);
    let mut hits: Vec<Hit> = Vec::new();
    for y in 0..hu {
        let line = &binary[y * wu..(y + 1) * wu];
        if let Some((l, r)) = longest_run_since(line, needle_len) {
            hits.push((y, l, r));
        }
    }

    if hits.is_empty() {
        let ratio = w as f64 / h as f64;
        if (ratio - BLOCK_W as f64 / BLOCK_H as f64).abs() < 0.05 && w < BLOCK_W {
            res.reason = format!(
                "这张看起来就是生成的测试图本身（{w}×{h}），不是阅读器截图。\
                 请把测试 EPUB 放进阅读器，打开后对书里的那一页截图"
            );
        } else {
            res.reason = "截图里找不到黑色横条。请确认翻到了标定测试页，\
                          并且截图包含了整块黑色色块"
                .to_owned();
        }
        return res;
    }

    // Group consecutive hit rows (gap <= 2) into bands.
    let mut bands: Vec<&[Hit]> = Vec::new();
    let mut start = 0usize;
    for i in 1..hits.len() {
        if hits[i].0 - hits[i - 1].0 > 2 {
            bands.push(&hits[start..i]);
            start = i;
        }
    }
    bands.push(&hits[start..]);

    let min_h = std::cmp::max(12usize, (h as f64 * 0.02) as usize);
    type BestBand<'a> = (u64, usize, usize, usize, usize, &'a [Hit]);
    let mut best: Option<BestBand> = None;
    for band in &bands {
        let y0 = band[0].0;
        let y1 = band[band.len() - 1].0;
        let height = y1 - y0 + 1;
        if height < min_h {
            continue;
        }
        let lefts: Vec<usize> = band.iter().map(|b| b.1).collect();
        let rights: Vec<usize> = band.iter().map(|b| b.2).collect();
        let bl = upper_median(&lefts);
        let br = upper_median(&rights);
        if br < bl {
            continue;
        }
        let bw = br - bl + 1;
        if bw == 0 {
            continue;
        }
        let score = (bw as u64) * (height as u64);
        if best.as_ref().map(|b| score > b.0).unwrap_or(true) {
            best = Some((score, y0, y1, bl, br, band));
        }
    }

    let Some((_, top, bottom, left, right, band)) = best else {
        res.reason = "找到了长横条但都不够高（最高不足画面高度的 2%），\
                      像是阅读器的进度条或分隔线，不是标定色块。\
                      请确认翻到的确实是标定测试页"
            .to_owned();
        return res;
    };

    let col_w = right - left + 1;
    let col_h = bottom - top + 1;

    // Rectangle check: band edges must line up within 3 px on at least 95% of rows.
    let off = band
        .iter()
        .filter(|b| b.1.abs_diff(left) > 3 || b.2.abs_diff(right) > 3)
        .count();
    if (off as f64) > (band.len() as f64 * 0.05) {
        res.reason = format!(
            "检测到的区域左右边缘不整齐（{off}/{} 行偏离），\
             不像一块规整的纯色块。请重新截取标定测试页",
            band.len()
        );
        return res;
    }

    res.column = Some(col_w as u32);
    res.ratio = Some(col_w as f64 / w as f64);
    res.margin_l = Some(left as u32);
    res.margin_r = Some((wu - 1 - right) as u32);
    res.block = Some((col_w as u32, col_h as u32));
    res.rows = Some(band.len());

    if (col_w as f64) > (w as f64) * 1.01 {
        res.reason = format!("色块超出画面（{col_w} > {w}），截图可能被裁过");
        return res;
    }

    let expect_h = col_w as f64 / BLOCK_W as f64 * BLOCK_H as f64;
    if (col_h as f64 - expect_h).abs() > (expect_h * 0.08).max(6.0) {
        res.warn = format!(
            "色块高度 {col_h} 与预期的 {} 差距较大，阅读器可能拉伸了图片。\
             宽度仍按实测值采用，但建议换一页再截一次确认",
            expect_h as i64
        );
    }

    let ratio = col_w as f64 / w as f64;
    if ratio < 0.45 {
        res.reason = format!(
            "量到的色块只占屏宽 {:.1}%，不像正常版心。\
             可能是截图被裁剪或缩放过，请重新截整屏",
            ratio * 100.0
        );
        return res;
    }

    res.ok = true;
    if ratio >= 0.985 {
        res.reason = format!(
            "版心等于屏幕宽度（{:.1}%），说明这本测试书按满屏渲染图片。\
             轻小说模式可以直接用屏幕宽作为版心宽",
            ratio * 100.0
        );
    } else {
        res.reason = format!(
            "版心占屏宽 {:.1}%，左右留白约 {} / {} px",
            ratio * 100.0,
            res.margin_l.unwrap_or(0),
            res.margin_r.unwrap_or(0)
        );
    }
    res
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn luma_formula_matches_pillow_fixed_point() {
        assert_eq!(luma_pillow(0, 0, 0), 0);
        assert_eq!(luma_pillow(255, 255, 255), 255);
        assert_eq!(luma_pillow(100, 100, 100), 100);
        assert_eq!(luma_pillow(99, 99, 99), 99);
        assert_eq!(luma_pillow(255, 50, 0), 106);
        assert_eq!(luma_pillow(0, 100, 0), 59);
        // random sample from the Pillow probe
        assert_eq!(luma_pillow(16, 15, 47), 19);
        assert_eq!(luma_pillow(58, 134, 250), 125);
        assert_eq!(luma_pillow(8, 245, 178), 167);
    }

    #[test]
    fn longest_run_semantics_match_python() {
        let line = [0u8, 255, 255, 0, 255, 255, 255, 0, 255];
        assert_eq!(longest_run_since(&line, 2), Some((1, 2))); // first run >= needle
        assert_eq!(longest_run_since(&line, 3), Some((4, 6)));
        assert_eq!(longest_run_since(&line, 4), None);
        assert_eq!(longest_run_since(&[255; 40], 40), Some((0, 39)));
    }

    #[test]
    fn upper_median_uses_len_half() {
        assert_eq!(upper_median(&[5]), 5);
        assert_eq!(upper_median(&[4, 1, 3, 2]), 3);
        assert_eq!(upper_median(&[10, 10, 11, 11, 10]), 10);
    }
}
