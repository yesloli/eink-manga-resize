//! Comic PDF processing pipeline (node 11).
//!
//! Mirrors `resize_core.process_pdf` with the current Python behaviour:
//! - open with PDFium, log `      PDF 共 N 页`;
//! - for each page render at `scale = min(target.w / wpt, target.h / hpt)`
//!   (pypdfium2 5.14 `PdfImage.extract()` requires `dest`, so Python's
//!   extract branch always raises and falls back to rendering — see
//!   `pdf_backend.rs`);
//! - save each rendered RGB page to `<work>/p%05d.png` (temporary, RAII cleanup);
//! - plan each page image with `plan_image`; rotated pages log
//!   `      其中横跨页旋转 K 页`; resize jobs via `process_images`;
//! - load all pages as RGB, write a multi-page JPEG PDF (`quality =
//!   max(60, 96 - opts.quality * 4)`, MediaBox pixels at 72 dpi) to
//!   `<dst>.mrz_tmp.pdf`, atomically commit to `dst`;
//! - result: `ok=true, msg="完成（N 页）", done=N, skipped=0, size_mb`.
//!
//! Error messages mirror Python: missing component -> `缺少 PDF 组件`;
//! parse/render failure -> `PDF 解析失败：<e>`; writing/commit failure ->
//! `PDF 写出失败：<e>`; zero pages -> `PDF 没有可渲染页面`.

use std::fs;
use std::path::{Path, PathBuf};

use image::RgbImage;

use crate::comic::{Options, Target};
use crate::epub_process::{plan_images, process_images, size_mb_of, ProcessResult, WorkDir};
use crate::pdf_backend::{self, PdfError, MISSING_PDF_PROCESS_MSG};
use crate::zip_epub::commit_temp;

/// Python `resize_core.process_pdf`.
pub fn process_pdf<F: FnMut(&str)>(
    src: &Path,
    dst: &Path,
    target: &Target,
    opts: &Options,
    mut log: F,
) -> ProcessResult {
    process_pdf_inner(
        src,
        dst,
        target,
        opts,
        &mut log,
        pdf_backend::library_available(),
    )
}

fn process_pdf_inner<F: FnMut(&str)>(
    src: &Path,
    dst: &Path,
    target: &Target,
    opts: &Options,
    log: &mut F,
    library_available: bool,
) -> ProcessResult {
    if !library_available {
        return ProcessResult::fail(MISSING_PDF_PROCESS_MSG);
    }
    let work = match WorkDir::create("mrz_pdf") {
        Ok(w) => w,
        Err(e) => return ProcessResult::fail(format!("创建临时目录失败：{e}")),
    };

    let mut pages: Vec<RgbImage> = Vec::new();
    let mut render_err: Option<PdfError> = None;
    match pdf_backend::render_pages_for_process(src, target.w, target.h, &mut |n| {
        log(&format!("      PDF 共 {} 页", n));
    }) {
        Ok(p) => pages = p,
        Err(e) => render_err = Some(e),
    }
    if let Some(err) = render_err {
        return match err {
            PdfError::MissingLibrary => ProcessResult::fail(MISSING_PDF_PROCESS_MSG),
            PdfError::Other(msg) => ProcessResult::fail(format!("PDF 解析失败：{msg}")),
        };
    }
    if pages.is_empty() {
        return ProcessResult::fail("PDF 没有可渲染页面");
    }

    // Write each rendered page as PNG inside the temp work dir (Python does the
    // same so process_images can operate on files).
    let mut out_pages: Vec<PathBuf> = Vec::with_capacity(pages.len());
    for (idx, img) in pages.iter().enumerate() {
        let fp = work.path().join(format!("p{:05}.png", idx));
        if let Err(e) = img.save(&fp) {
            return ProcessResult::fail(format!("PDF 解析失败：{e}"));
        }
        out_pages.push(fp);
    }

    let plan = plan_images(work.path(), &out_pages, target, opts);
    if plan.rotated > 0 {
        log(&format!("      其中横跨页旋转 {} 页", plan.rotated));
    }
    if !plan.jobs.is_empty() {
        process_images(&plan.jobs, opts, log);
    }

    // Load the final page images and write the PDF.
    let mut final_pages: Vec<RgbImage> = Vec::with_capacity(out_pages.len());
    for fp in &out_pages {
        match image::open(fp) {
            Ok(img) => final_pages.push(img.to_rgb8()),
            Err(e) => return ProcessResult::fail(format!("PDF 写出失败：{e}")),
        }
    }

    let mut tmp_pdf_os = dst.as_os_str().to_os_string();
    tmp_pdf_os.push(".mrz_tmp.pdf");
    let tmp_pdf = PathBuf::from(tmp_pdf_os);
    if tmp_pdf.exists() {
        if let Err(e) = fs::remove_file(&tmp_pdf) {
            return ProcessResult::fail(format!("PDF 写出失败：{e}"));
        }
    }
    let quality = (96 - i64::from(opts.quality) * 4).max(60).clamp(1, 100) as u8;
    if let Err(e) = pdf_backend::write_image_pdf(&final_pages, &tmp_pdf, quality) {
        let _ = fs::remove_file(&tmp_pdf);
        return ProcessResult::fail(format!("PDF 写出失败：{e}"));
    }
    if let Err(e) = commit_temp(&tmp_pdf, dst) {
        return ProcessResult::fail(format!("PDF 写出失败：{e}"));
    }

    ProcessResult {
        ok: true,
        msg: format!("完成（{} 页）", final_pages.len()),
        done: final_pages.len(),
        skipped: 0,
        size_mb: size_mb_of(dst),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_pdfium_message_matches_python_process_pdf() {
        let target = Target::new(1440, 1920);
        let opts = Options::new("spline", 2);
        let mut logs: Vec<String> = Vec::new();
        let res = process_pdf_inner(
            Path::new("whatever.pdf"),
            Path::new("out.pdf"),
            &target,
            &opts,
            &mut |m| logs.push(m.to_owned()),
            false,
        );
        assert!(!res.ok);
        assert_eq!(res.msg, "缺少 PDF 组件");
        assert_eq!((res.done, res.skipped), (0, 0));
        assert!(logs.is_empty());
    }
}
