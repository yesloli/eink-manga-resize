//! Node 19: calibration test-page EPUB generation, ported from
//! `MangaResize/novel_core.py::build_test_epub` (constants `TEST_EPUB_NAME`,
//! `BLOCK_W`/`BLOCK_H`, `GUIDE` and the five text templates).
//!
//! The generated EPUB is a minimal fixed-layout-free book: one text page
//! (instructions) plus a 4000×2000 pure-black `block.png`. In a reader the
//! image is scaled to the column width, so a screenshot's black band measures
//! the real column width (see `calib_shot`).
//!
//! `preview()` exposes the geometry a reader would show for a custom
//! screen/column pair (used by the GUI and unit tests): the 2:1 block always
//! fills the configured column width while preserving its 2:1 ratio.
//!
//! Intentional implementation notes:
//! - text templates and `GUIDE` are byte-identical to Python;
//! - `block.png` is a valid 4000×2000 8-bit grayscale all-zero PNG (encoded by
//!   the `image` crate; bytes differ from Pillow's optimized PNG, pixels match);
//! - packaging uses `zip_epub::pack_epub` (mimetype STORED first, fixed
//!   timestamp, `.mrz_tmp` atomic replace) instead of Python's `dst + ".tmp"`
//!   `zipfile` write; entry order/text contents match.

use std::fs::{self, File};
use std::io;
use std::path::Path;

use image::codecs::png::{CompressionType, FilterType, PngEncoder};
use image::{ExtendedColorType, ImageEncoder};

use crate::epub_process::{round1, WorkDir};
use crate::novel::NovelTarget;
use crate::zip_epub::pack_epub;

/// Filename used by the save dialog (`novel_core.TEST_EPUB_NAME`).
pub const TEST_EPUB_NAME: &str = "屏幕标定测试.epub";
/// The black calibration block is 2:1 so width is always the limiting factor.
pub const BLOCK_W: u32 = 4000;
pub const BLOCK_H: u32 = 2000;

const CONTAINER_XML: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container">
  <rootfiles>
    <rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/>
  </rootfiles>
</container>
"#;

const CONTENT_OPF: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="uid">
  <metadata xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:identifier id="uid">urn:uuid:mrz-screen-calib-0001</dc:identifier>
    <dc:title>屏幕标定测试</dc:title>
    <dc:language>zh-CN</dc:language>
  </metadata>
  <manifest>
    <item id="nav"  href="nav.xhtml"  media-type="application/xhtml+xml" properties="nav"/>
    <item id="page" href="page.xhtml" media-type="application/xhtml+xml"/>
    <item id="css"  href="style.css"  media-type="text/css"/>
    <item id="img"  href="block.png"  media-type="image/png"/>
  </manifest>
  <spine>
    <itemref idref="page"/>
  </spine>
</package>
"#;

const NAV_XHTML: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<!DOCTYPE html>
<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops">
<head><title>目录</title></head>
<body>
  <nav epub:type="toc"><ol><li><a href="page.xhtml">屏幕标定测试页</a></li></ol></nav>
</body>
</html>
"#;

const PAGE_XHTML: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<!DOCTYPE html>
<html xmlns="http://www.w3.org/1999/xhtml" xml:lang="zh-CN">
<head>
  <title>屏幕标定测试</title>
  <link rel="stylesheet" type="text/css" href="style.css"/>
</head>
<body>
  <h1>屏幕标定测试页</h1>
  <p>这一页用来测量阅读器的屏幕分辨率与版心宽度。请对当前页面截图，
  然后在「墨水屏阅读器点对点适配」的轻小说模块里点「从截图识别」。</p>
  <p>下面这块黑色横条应当刚好铺满版心宽度。如果它不是左右贯通的一条，
  或者被裁掉了边缘，请把阅读器的页边距设为平时使用的值后重新截图。</p>
  <div class="blk"><img src="block.png" alt=""/></div>
  <p>提示：截图请使用设备自带的截图功能，不要用手机拍屏幕。</p>
</body>
</html>
"#;

const STYLE_CSS: &str = r#"html, body { margin: 0; padding: 0; }
h1 { font-size: 1.2em; margin: 0.4em 0; }
p { margin: 0.6em 0; line-height: 1.7; }
.blk { margin: 0.8em 0; padding: 0; text-align: center; }
.blk img { width: 100%; max-width: 100%; height: auto;
           margin: 0; padding: 0; border: 0; display: block; }
"#;

/// Python `novel_core.GUIDE` (formatted with `TEST_EPUB_NAME`).
pub fn guide() -> String {
    format!(
        "把生成的「{}」拷进阅读器 → 打开这本书 → 翻到第一页 → 对当前页面截图\n\
         → 回到本程序点「从截图识别」。\n\n\
         注意：必须截「书里的这一页」，不能把这张图当图片打开看——图片查看器是满屏\n\
         显示，量不到版心。",
        TEST_EPUB_NAME
    )
}

/// Returned by [`build_test_epub`] (mirrors Python's dict keys).
#[derive(Debug, Clone, PartialEq)]
pub struct TestEpubResult {
    pub ok: bool,
    pub path: String,
    pub size_kb: f64,
    pub msg: String,
}

/// Geometry preview for a custom screen / column pair: the calibration block
/// (4000×2000, 2:1) is displayed at `column_w × column_w/2`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CalibPreview {
    pub screen_w: u32,
    pub screen_h: u32,
    pub column_w: u32,
    pub column_ratio: f64,
    pub block_w: u32,
    pub block_h: f64,
}

/// Clamp screen/column exactly like `NovelTarget::new` and project the block.
pub fn preview(screen_w: i64, screen_h: i64, column_w: i64) -> CalibPreview {
    let w = screen_w.max(200) as u32;
    let h = screen_h.max(200) as u32;
    let col = column_w.min(w as i64).max(100) as u32;
    CalibPreview {
        screen_w: w,
        screen_h: h,
        column_w: col,
        column_ratio: col as f64 / w as f64,
        block_w: col,
        block_h: col as f64 * BLOCK_H as f64 / BLOCK_W as f64,
    }
}

/// Preview for an existing [`NovelTarget`].
pub fn preview_for_target(target: &NovelTarget) -> CalibPreview {
    preview(target.w as i64, target.h as i64, target.column as i64)
}

fn write_block_png(path: &Path) -> io::Result<()> {
    let zeros = vec![0u8; (BLOCK_W as usize) * (BLOCK_H as usize)];
    let file = File::create(path)?;
    let encoder = PngEncoder::new_with_quality(file, CompressionType::Best, FilterType::NoFilter);
    encoder
        .write_image(&zeros, BLOCK_W, BLOCK_H, ExtendedColorType::L8)
        .map_err(|e| io::Error::other(e.to_string()))
}

fn build_inner(dst: &Path) -> io::Result<()> {
    let work = WorkDir::create("calib_")?;
    let oebps = work.path().join("OEBPS");
    let meta = work.path().join("META-INF");
    fs::create_dir_all(&oebps)?;
    fs::create_dir_all(&meta)?;

    write_block_png(&oebps.join("block.png"))?;
    let files: [(&str, &str); 5] = [
        ("META-INF/container.xml", CONTAINER_XML),
        ("OEBPS/content.opf", CONTENT_OPF),
        ("OEBPS/nav.xhtml", NAV_XHTML),
        ("OEBPS/page.xhtml", PAGE_XHTML),
        ("OEBPS/style.css", STYLE_CSS),
    ];
    for (rel, text) in files {
        let p = work
            .path()
            .join(rel.replace('/', std::path::MAIN_SEPARATOR_STR));
        fs::write(&p, text.as_bytes())?;
    }
    pack_epub(work.path(), dst).map_err(|e| io::Error::other(e.to_string()))
}

/// Python `novel_core.build_test_epub(dst)`: generate the calibration EPUB at
/// `dst` (atomically via a sibling temp file); returns `{ok, path, size_kb, msg}`.
pub fn build_test_epub(dst: &Path) -> TestEpubResult {
    let path = dst.to_string_lossy().into_owned();
    match build_inner(dst) {
        Ok(()) => {
            let size = fs::metadata(dst).map(|m| m.len()).unwrap_or(0);
            TestEpubResult {
                ok: true,
                path,
                size_kb: round1(size as f64 / 1024.0),
                msg: "已生成标定测试页".to_owned(),
            }
        }
        Err(e) => TestEpubResult {
            ok: false,
            path,
            size_kb: 0.0,
            msg: format!("生成失败：{e}"),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constants_and_guide_match_python() {
        assert_eq!(TEST_EPUB_NAME, "屏幕标定测试.epub");
        assert_eq!((BLOCK_W, BLOCK_H), (4000, 2000));
        let g = guide();
        assert!(g.starts_with("把生成的「屏幕标定测试.epub」拷进阅读器"));
        assert!(g.ends_with("量不到版心。"));
    }

    #[test]
    fn preview_scales_with_target_and_clamps() {
        let a = preview(1440, 1920, 1300);
        assert_eq!((a.screen_w, a.screen_h, a.column_w), (1440, 1920, 1300));
        assert_eq!(a.block_w, 1300);
        assert!((a.block_h - 650.0).abs() < 1e-9);
        assert!((a.column_ratio - 1300.0 / 1440.0).abs() < 1e-12);

        let b = preview(1072, 1448, 952);
        assert_eq!((b.block_w, b.block_h), (952, 476.0));
        assert!((b.column_ratio - 0.8880597014925373).abs() < 1e-12);

        let clamped = preview(150, 120, 50);
        assert_eq!(
            (clamped.screen_w, clamped.screen_h, clamped.column_w),
            (200, 200, 100)
        );
        assert_eq!(clamped.block_h, 50.0);
        assert_eq!(clamped.column_ratio, 0.5);

        let t = NovelTarget::new(1440, 1920, 1300, true, 1);
        assert_eq!(preview_for_target(&t), a);
    }
}
