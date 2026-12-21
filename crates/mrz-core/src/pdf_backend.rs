//! PDF backend for the comic pipeline (node 11).
//!
//! - **Reading / rendering**: dynamic PDFium via `pdfium-render 0.9.7`
//!   (API feature `pdfium_7881`, vendored PDFium 156.0.8076.0; see
//!   `vendor/pdfium/README.md`). The library is resolved through
//!   `env_tools::find_pdfium` and initialized once per process.
//! - **Scanning** (`scan_pdf_stats`): mirrors Python `resize_core.scan_pdf`
//!   (pypdfium2): first `min(pages, 60)` pages; image objects are collected
//!   recursively through Form XObjects (depth 15, like pypdfium2
//!   `get_objects(max_depth=15)`); when a page has exactly one image object
//!   its intrinsic pixel size is used, otherwise the page is estimated at
//!   150 DPI (`int(wpt / 72 * 150)`, `int(hpt / 72 * 150)`).
//! - **Processing rendering** (`render_pages_for_process`): mirrors the
//!   *actual* Python `process_pdf` behaviour with pypdfium2 5.14: its image
//!   extraction branch calls `PdfImage.extract()` with no destination argument
//!   (the modern API requires `dest`), which raises `TypeError` inside the
//!   `try/except` and is silently discarded, so every page goes through the
//!   render fallback: `scale = min(target.w / wpt, target.h / hpt)`, bitmap
//!   size `ceil(wpt * scale) x ceil(hpt * scale)` (pypdfium2 uses `math.ceil`),
//!   white background, annotations rendered, default anti-aliasing.
//! - **Writing** (`write_image_pdf`): one RGB image per page as JPEG
//!   (`DCTDecode`, quality `max(60, 96 - opts.quality * 4)`), MediaBox
//!   `[0 0 w h]` points (1 px = 1 pt at resolution=72, like Pillow PDF),
//!   content stream `q w 0 0 h 0 0 cm /Im0 Do Q`. Uses `lopdf 0.48`
//!   (MIT) + the `image` JPEG encoder.

use std::path::Path;
use std::sync::OnceLock;

use image::codecs::jpeg::JpegEncoder;
use image::{ExtendedColorType, RgbImage};
use lopdf::{dictionary, Document, Object, Stream};
use pdfium_render::prelude::*;

use crate::env_tools;

/// Message used by `process_pdf` when no PDFium library is available
/// (Python `process_pdf`: `Result(False, "缺少 PDF 组件")`).
pub const MISSING_PDF_PROCESS_MSG: &str = "缺少 PDF 组件";
/// Message used by `scan_pdf` when no PDFium library is available
/// (Python says `缺少 PDF 组件（pypdfium2 / pymupdf）`; Rust names PDFium).
pub const MISSING_PDF_SCAN_MSG: &str = "缺少 PDF 组件（PDFium）";

/// Error type for PDF backend operations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PdfError {
    /// No PDFium library found by `env_tools::find_pdfium`.
    MissingLibrary,
    /// Any load/parse/render failure: a single-line readable text. PDFium
    /// load errors use pypdfium2's exact wording (see [`load_error_text`]).
    Other(String),
}

impl std::fmt::Display for PdfError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::MissingLibrary => write!(f, "{MISSING_PDF_PROCESS_MSG}"),
            Self::Other(msg) => write!(f, "{msg}"),
        }
    }
}

impl std::error::Error for PdfError {}

/// PDFium `FPDF_ERR_*` text, matching pypdfium2's `ErrorToStr` table.
fn pdfium_internal_text(err: &PdfiumInternalError) -> &'static str {
    match err {
        PdfiumInternalError::FileError => "File access error",
        PdfiumInternalError::FormatError => "Data format error",
        PdfiumInternalError::PasswordError => "Incorrect password error",
        PdfiumInternalError::SecurityError => "Unsupported security scheme error",
        PdfiumInternalError::PageError => "Page not found or content error",
        PdfiumInternalError::Unknown => "Unknown error",
    }
}

/// Flatten a Rust debug dump into one readable line (no multi-line structs).
fn one_line(text: String) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Readable single-line text for a failed `load_pdf_from_file`.
///
/// Internal PDFium load errors use pypdfium2's exact wording
/// (`Failed to load document (PDFium: Data format error).`), so scan and
/// process messages match the Python baseline; other binding errors are
/// flattened instead of a multi-line Debug dump.
pub fn load_error_text(err: &PdfiumError) -> String {
    match err {
        PdfiumError::PdfiumLibraryInternalError(inner) => format!(
            "Failed to load document (PDFium: {}).",
            pdfium_internal_text(inner)
        ),
        other => one_line(format!("{other:?}")),
    }
}

/// Readable single-line text for page lookup / render / bitmap errors.
pub fn render_error_text(err: &PdfiumError) -> String {
    match err {
        PdfiumError::PdfiumLibraryInternalError(inner) => {
            format!("PDFium: {}", pdfium_internal_text(inner))
        }
        other => one_line(format!("{other:?}")),
    }
}

/// Result of the scan-side PDF inspection (Python `scan_pdf` loop).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PdfScanData {
    /// Total page count (`n_img` in Python scan).
    pub page_count: u32,
    /// Per-inspected-page pixel heights (in page order, like Python `hs`).
    pub hs: Vec<u32>,
    /// Per-inspected-page pixel widths (in page order, like Python `ws`).
    pub ws: Vec<u32>,
}

static PDFIUM: OnceLock<Result<Pdfium, String>> = OnceLock::new();

/// Initialize (once) and return the process-wide PDFium instance.
fn pdfium() -> Result<&'static Pdfium, PdfError> {
    let cell = PDFIUM.get_or_init(|| {
        let path = env_tools::find_pdfium(None).ok_or_else(|| "missing".to_owned())?;
        let bindings = Pdfium::bind_to_library(&path)
            .map_err(|e| format!("无法加载 PDFium（{path}）：{e}"))?;
        Ok(Pdfium::new(bindings))
    });
    match cell {
        Ok(p) => Ok(p),
        Err(msg) if msg == "missing" => Err(PdfError::MissingLibrary),
        Err(msg) => Err(PdfError::Other(msg.clone())),
    }
}

/// True when a PDFium library path is resolvable (does not load the DLL).
pub fn library_available() -> bool {
    env_tools::find_pdfium(None).is_some()
}

/// Recursively count image page objects (Form XObjects up to depth 15, like
/// pypdfium2 `get_objects(max_depth=15)`) and capture the first image's
/// intrinsic pixel size (or its failure, mirroring `get_px_size()` raising).
fn collect_images<'a, I>(
    iter: I,
    level: u32,
    count: &mut usize,
    first_px: &mut Option<Option<(u32, u32)>>,
) where
    I: Iterator<Item = PdfPageObject<'a>>,
{
    const MAX_DEPTH: u32 = 15;
    for obj in iter {
        match obj.object_type() {
            PdfPageObjectType::Image => {
                *count += 1;
                if *count == 1 {
                    let px =
                        obj.as_image_object()
                            .and_then(|img| match (img.width(), img.height()) {
                                (Ok(w), Ok(h)) => Some((w as u32, h as u32)),
                                _ => None,
                            });
                    *first_px = Some(px);
                }
            }
            PdfPageObjectType::XObjectForm if level + 1 < MAX_DEPTH => {
                if let Some(form) = obj.as_x_object_form_object() {
                    collect_images(form.iter(), level + 1, count, first_px);
                }
            }
            _ => {}
        }
    }
}

/// Python `resize_core.scan_pdf` data collection with PDFium.
pub fn scan_pdf_stats(path: &Path) -> Result<PdfScanData, PdfError> {
    let pdfium = pdfium()?;
    let doc = pdfium
        .load_pdf_from_file(path, None)
        .map_err(|e| PdfError::Other(load_error_text(&e)))?;
    let pages = doc.pages();
    let page_count = pages.len() as u32;
    let inspected = (page_count as usize).min(60);
    let mut hs: Vec<u32> = Vec::with_capacity(inspected);
    let mut ws: Vec<u32> = Vec::with_capacity(inspected);
    for i in 0..inspected {
        let page = pages
            .get(i as PdfPageIndex)
            .map_err(|e| PdfError::Other(render_error_text(&e)))?;
        let wpt = page.width().value as f64;
        let hpt = page.height().value as f64;
        let mut count = 0usize;
        let mut first_px: Option<Option<(u32, u32)>> = None;
        collect_images(page.objects().iter(), 0, &mut count, &mut first_px);
        let single_px = if count == 1 { first_px.flatten() } else { None };
        if let Some((w, h)) = single_px {
            ws.push(w);
            hs.push(h);
        } else {
            ws.push(((wpt / 72.0) * 150.0) as u32);
            hs.push(((hpt / 72.0) * 150.0) as u32);
        }
    }
    Ok(PdfScanData { page_count, hs, ws })
}

/// Render one page at `scale` pixels per PDF point, mirroring pypdfium2
/// `PdfPage.render(scale=...)`/`to_pil().convert("RGB")`.
fn render_page_rgb(page: &PdfPage<'_>, scale: f64) -> Result<RgbImage, String> {
    let wpt = page.width().value as f64;
    let hpt = page.height().value as f64;
    // pypdfium2: src_width = math.ceil(self.get_width() * scale)
    let bw = ((wpt * scale).ceil() as i64).max(1) as Pixels;
    let bh = ((hpt * scale).ceil() as i64).max(1) as Pixels;
    let bitmap = page
        .render(bw, bh, None)
        .map_err(|e| format!("渲染页面失败：{}", render_error_text(&e)))?;
    let image = bitmap
        .as_image()
        .map_err(|e| format!("页面位图转换失败：{}", render_error_text(&e)))?;
    Ok(image.to_rgb8())
}

/// Render every page of `src` at the Python `process_pdf` fallback scale:
/// `scale = min(target.w / wpt, target.h / hpt)`.
///
/// `on_page_count(page_count)` is invoked once after the document opens
/// (Python logs `PDF 共 N 页` before the page loop). Returns one RGB image per
/// page, in order.
pub fn render_pages_for_process(
    src: &Path,
    target_w: u32,
    target_h: u32,
    on_page_count: &mut dyn FnMut(u32),
) -> Result<Vec<RgbImage>, PdfError> {
    let pdfium = pdfium()?;
    let doc = pdfium
        .load_pdf_from_file(src, None)
        .map_err(|e| PdfError::Other(load_error_text(&e)))?;
    let pages = doc.pages();
    let page_count = pages.len() as u32;
    on_page_count(page_count);
    let mut out: Vec<RgbImage> = Vec::with_capacity(page_count as usize);
    for i in 0..page_count {
        let page = pages
            .get(i as PdfPageIndex)
            .map_err(|e| PdfError::Other(render_error_text(&e)))?;
        let wpt = page.width().value as f64;
        let hpt = page.height().value as f64;
        let scale = (target_w as f64 / wpt).min(target_h as f64 / hpt);
        let img = render_page_rgb(&page, scale).map_err(PdfError::Other)?;
        out.push(img);
        // Node 32: page-loading progress (`sub` events), like Python's
        // `load_pdf_pages` calling `progress(i + 1, n)` per page.
        crate::progress::tick(i as usize + 1, page_count as usize);
    }
    Ok(out)
}

/// Write RGB page images to a single multi-page PDF (JPEG `DCTDecode` pages,
/// 1 px = 1 pt MediaBox, like Pillow `save(..., "PDF", resolution=72.0)`).
pub fn write_image_pdf(pages: &[RgbImage], dst: &Path, jpeg_quality: u8) -> Result<(), String> {
    if pages.is_empty() {
        return Err("PDF 没有可写入页面".to_owned());
    }
    let mut doc = Document::with_version("1.4");
    let pages_id = doc.new_object_id();
    let mut page_ids: Vec<lopdf::ObjectId> = Vec::with_capacity(pages.len());
    for img in pages {
        let (w, h) = (img.width(), img.height());
        let mut jpeg: Vec<u8> = Vec::new();
        let mut encoder = JpegEncoder::new_with_quality(&mut jpeg, jpeg_quality.clamp(1, 100));
        encoder
            .encode(img.as_raw(), w, h, ExtendedColorType::Rgb8)
            .map_err(|e| format!("图片编码失败：{e}"))?;
        let img_id = doc.add_object(
            Stream::new(
                dictionary! {
                    "Type" => "XObject",
                    "Subtype" => "Image",
                    "Width" => w as i64,
                    "Height" => h as i64,
                    "ColorSpace" => "DeviceRGB",
                    "BitsPerComponent" => 8,
                    "Filter" => "DCTDecode",
                },
                jpeg,
            )
            .with_compression(false),
        );
        let content = format!("q {} 0 0 {} 0 0 cm /Im0 Do Q", w, h);
        let content_id = doc
            .add_object(Stream::new(dictionary! {}, content.into_bytes()).with_compression(false));
        let page_id = doc.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), (w as i64).into(), (h as i64).into()],
            "Resources" => dictionary! {
                "XObject" => dictionary! { "Im0" => img_id },
            },
            "Contents" => content_id,
        });
        page_ids.push(page_id);
    }
    let kids: Vec<Object> = page_ids.iter().map(|id| Object::Reference(*id)).collect();
    doc.objects.insert(
        pages_id,
        Object::Dictionary(dictionary! {
            "Type" => "Pages",
            "Kids" => kids,
            "Count" => pages.len() as i64,
        }),
    );
    let catalog_id = doc.add_object(dictionary! {
        "Type" => "Catalog",
        "Pages" => pages_id,
    });
    doc.trailer.set("Root", catalog_id);
    doc.save(dst).map_err(|e| e.to_string())?;
    Ok(())
}

/// Open a PDF and return `(page_count, page sizes in points)`; used by tests
/// and validation helpers (kept small, mirrors PDFium queries).
pub fn pdf_page_sizes(path: &Path) -> Result<Vec<(f32, f32)>, PdfError> {
    let pdfium = pdfium()?;
    let doc = pdfium
        .load_pdf_from_file(path, None)
        .map_err(|e| PdfError::Other(load_error_text(&e)))?;
    let pages = doc.pages();
    let mut out = Vec::with_capacity(pages.len() as usize);
    for i in 0..pages.len() {
        let page = pages
            .get(i as PdfPageIndex)
            .map_err(|e| PdfError::Other(render_error_text(&e)))?;
        out.push((page.width().value, page.height().value));
    }
    Ok(out)
}

/// Render every page of a PDF at a fixed `scale` (pixels per point) and return
/// RGB images in page order. Used by tests/verification to inspect output PDFs.
pub fn render_pdf_pages_at_scale(path: &Path, scale: f64) -> Result<Vec<RgbImage>, PdfError> {
    let pdfium = pdfium()?;
    let doc = pdfium
        .load_pdf_from_file(path, None)
        .map_err(|e| PdfError::Other(load_error_text(&e)))?;
    let pages = doc.pages();
    let mut out: Vec<RgbImage> = Vec::with_capacity(pages.len() as usize);
    for i in 0..pages.len() {
        let page = pages
            .get(i as PdfPageIndex)
            .map_err(|e| PdfError::Other(render_error_text(&e)))?;
        out.push(render_page_rgb(&page, scale).map_err(PdfError::Other)?);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// "missing" error constant is handled without loading a library.
    #[test]
    fn missing_messages_match_python_process_and_rust_scan() {
        assert_eq!(MISSING_PDF_PROCESS_MSG, "缺少 PDF 组件");
        assert_eq!(MISSING_PDF_SCAN_MSG, "缺少 PDF 组件（PDFium）");
        assert_eq!(PdfError::MissingLibrary.to_string(), "缺少 PDF 组件");
    }

    #[test]
    fn pdfium_error_text_is_single_line_and_matches_pypdfium2_wording() {
        // pypdfium2 baseline: `Failed to load document (PDFium: Data format error).`
        let format = PdfiumError::PdfiumLibraryInternalError(PdfiumInternalError::FormatError);
        assert_eq!(
            load_error_text(&format),
            "Failed to load document (PDFium: Data format error)."
        );
        assert_eq!(render_error_text(&format), "PDFium: Data format error");

        for (inner, expected) in [
            (PdfiumInternalError::FileError, "File access error"),
            (
                PdfiumInternalError::PasswordError,
                "Incorrect password error",
            ),
            (
                PdfiumInternalError::SecurityError,
                "Unsupported security scheme error",
            ),
            (
                PdfiumInternalError::PageError,
                "Page not found or content error",
            ),
            (PdfiumInternalError::Unknown, "Unknown error"),
        ] {
            let e = PdfiumError::PdfiumLibraryInternalError(inner);
            assert_eq!(
                load_error_text(&e),
                format!("Failed to load document (PDFium: {expected}).")
            );
        }

        // Non-internal binding errors are flattened to one line.
        let other = PdfiumError::PageIndexOutOfBounds;
        let text = load_error_text(&other);
        assert!(!text.contains('\n'), "{text}");
        assert!(text.contains("PageIndexOutOfBounds"), "{text}");
    }
}
