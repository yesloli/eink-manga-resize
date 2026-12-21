//! Comic ZIP / CBZ processing pipeline (node 11).
//!
//! Mirrors `resize_core.process_zip`: extract every entry (macOS junk kept),
//! no text guard and no XHTML/CSS rewriting, plan images with `plan_image`,
//! resize in place (`.mrz_tmp` + rename), then repack as a ZIP with every
//! entry STORED (`pack_zip_keep_junk`). Logs and result fields match Python.

use std::path::PathBuf;

use crate::comic::{Options, Target};
use crate::epub_process::{
    collect_files_sorted, is_image_file, plan_images, process_images, rotated_note, size_mb_of,
    ProcessResult, WorkDir,
};
use crate::zip_epub::{extract_all_keep_junk, pack_zip_keep_junk};

/// Python `resize_core.process_zip`.
pub fn process_zip<F: FnMut(&str)>(
    src: &std::path::Path,
    dst: &std::path::Path,
    target: &Target,
    opts: &Options,
    mut log: F,
) -> ProcessResult {
    let work = match WorkDir::create("mrz_zip") {
        Ok(w) => w,
        Err(e) => return ProcessResult::fail(format!("创建临时目录失败：{e}")),
    };
    if let Err(e) = extract_all_keep_junk(src, work.path()) {
        return ProcessResult::fail(e.to_string());
    }
    let imgs: Vec<PathBuf> = collect_files_sorted(work.path())
        .into_iter()
        .filter(|p| is_image_file(p))
        .collect();
    if imgs.is_empty() {
        return ProcessResult::fail("包内没有图片");
    }

    let plan = plan_images(work.path(), &imgs, target, opts);
    log(&format!(
        "      图片 {} 张，需处理 {} 张{}",
        imgs.len(),
        plan.jobs.len(),
        rotated_note(plan.rotated)
    ));
    if !plan.jobs.is_empty() {
        process_images(&plan.jobs, opts, &mut log);
    }

    if let Err(e) = pack_zip_keep_junk(work.path(), dst) {
        return ProcessResult::fail(e.to_string());
    }
    ProcessResult {
        ok: true,
        msg: "完成".to_owned(),
        done: plan.jobs.len(),
        skipped: plan.skipped,
        size_mb: size_mb_of(dst),
    }
}
