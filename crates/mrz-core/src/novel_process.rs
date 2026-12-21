//! Novel EPUB processing pipeline, ported from
//! `MangaResize/novel_core.py::process_epub_novel` (nodes 15–16).
//!
//! Mirrors the Python pipeline stage by stage:
//! 1. extract every entry tolerantly (`extract_all_tolerant`, CRC errors
//!    ignored + bad entries listed -> warning log `源包有 N 个条目 CRC 损坏…`);
//! 2. collect all `.xhtml/.html/.htm` files sorted by path; read each as strict
//!    UTF-8 with universal-newline translation (unreadable/non-UTF-8 pages are
//!    skipped entirely, like Python's `except: continue`);
//! 3. per page: count `<img>` + `<image>` (body only) -> text page (`n_img==0`,
//!    `st.text += 1`), `page` (`n_img==1 and text_len < 10`), `gallery`
//!    (`text_len < 10`) or `mixed`; record every `<img src>` / `<image href>`
//!    reference that resolves to an existing file into `seen_refs`;
//! 4. first pass: `page` pages via `do_page`, `gallery` pages via
//!    `do_mixed(gallery = true)` (claims `page_used`), each written only when
//!    changed and when `xml_ok(raw) && !xml_ok(new)` does not hold (else
//!    `broke += 1` + warning log); writes use Python text-mode newline
//!    translation (`\n` -> `\r\n` on Windows) so output bytes match Python;
//! 5. second pass: `mixed` pages via `do_mixed(gallery = false)` skipping
//!    images in `page_used`;
//! 6. OPF-only cover (`cover_path`): when not in `seen_refs`, image >= MIN_SIDE
//!    and not already screen-fitted, queue a job (`st.cover += 1`);
//! 7. summary log (`插图页 … · 图集页 … · 混排页 …（内嵌图 …）· 封面 … · 文字页 … ·
//!    跳过小图 …`), dedupe jobs by source path keeping the largest target area
//!    (first key order preserved), run `process_images`, pack EPUB keeping
//!    junk (`pack_epub_keep_junk`);
//! 8. result: `ok=true`, `msg` is `完成` / `完成（N 页因结构风险未改）` /
//!    `已适配，无需处理`; errors return `处理失败：<reason>`.
//!
//! Node 21 adds `process_kf8_novel` (Calibre round trip) and `process_novel`
//! dispatch, mirroring `novel_core.process_kf8_novel` / `process_novel`.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::comic::Options;
use crate::epub_process::{
    collect_files_sorted, process_images, relative_posix, Job, ProcessResult, WorkDir,
};
use crate::html_util::{basename, normalize_newlines};
use crate::image_probe::img_size_file;
use crate::novel::{plan_page, NovelTarget, MIN_SIDE, TOLERANCE};
use crate::novel_rewrite::{
    do_mixed, do_page, normalize_fs_path, rel_to_work, resolve_href, xml_ok, RewriteStats,
};
use crate::novel_scan::{
    body_of, cover_path, novel_text_len, HREF_RE, IMG_TAG_RE, PAGE_EXT, SRC_RE, SVG_IMAGE_TAG_RE,
};
use crate::zip_epub::{extract_all_tolerant, pack_epub_keep_junk, ArchiveError};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ItemKind {
    Page,
    Gallery,
    Mixed,
}

struct PageItem {
    path: PathBuf,
    raw: String,
    kind: ItemKind,
}

fn ext_is_page(path: &Path) -> bool {
    let low = path
        .file_name()
        .and_then(|n| n.to_str())
        .map(|s| s.to_lowercase())
        .unwrap_or_default();
    PAGE_EXT.iter().any(|e| low.ends_with(e))
}

fn read_strict_utf8_newlines(path: &Path) -> Option<String> {
    let bytes = fs::read(path).ok()?;
    let text = std::str::from_utf8(&bytes).ok()?;
    Some(normalize_newlines(text))
}

/// Python `open(path, "w", encoding="utf-8")`: on Windows text mode translates
/// every `\n` to `\r\n`.
fn write_python_text(path: &Path, text: &str) -> io::Result<()> {
    #[cfg(windows)]
    let out = text.replace('\n', "\r\n");
    #[cfg(not(windows))]
    let out = text.to_owned();
    fs::write(path, out)
}

fn within_tolerance(value: u32, base: u32) -> bool {
    (value as f64 - base as f64).abs() <= (base as f64 * TOLERANCE).max(2.0)
}

/// Map `ArchiveError` to Python-like short exception text for `处理失败：…`.
fn novel_err_text(err: &ArchiveError) -> String {
    match err {
        ArchiveError::Zip { source, .. } => crate::comic_scan::zip_error_message(source),
        ArchiveError::Io { source, .. } => source.to_string(),
        other => other.to_string(),
    }
}

/// Python `novel_core.process_epub_novel(src, dst, target, opts, log)`.
pub fn process_epub_novel<F: FnMut(&str)>(
    src: &Path,
    dst: &Path,
    target: &NovelTarget,
    opts: &Options,
    mut log: F,
) -> ProcessResult {
    let work = match WorkDir::create("ln_") {
        Ok(w) => w,
        Err(e) => return ProcessResult::fail(format!("处理失败：{e}")),
    };

    let bad = match extract_all_tolerant(src, work.path()) {
        Ok(bad) => bad,
        Err(e) => return ProcessResult::fail(format!("处理失败：{}", novel_err_text(&e))),
    };
    if !bad.is_empty() {
        log(&format!(
            "      源包有 {} 个条目 CRC 损坏，已跳过校验读取",
            bad.len()
        ));
    }

    let work_norm = normalize_fs_path(work.path());
    let files = collect_files_sorted(work.path());
    let mut rel_names: Vec<String> = Vec::with_capacity(files.len());
    let mut pages: Vec<PathBuf> = Vec::new();
    for f in &files {
        rel_names.push(relative_posix(work.path(), f));
        if ext_is_page(f) {
            pages.push(normalize_fs_path(f));
        }
    }
    pages.sort();

    let mut st = RewriteStats::default();
    let mut jobs: Vec<Job> = Vec::new();
    let mut items: Vec<PageItem> = Vec::new();
    let mut seen_refs: HashSet<String> = HashSet::new();

    for page in &pages {
        let Some(raw) = read_strict_utf8_newlines(page) else {
            continue;
        };
        let body = body_of(&raw);
        let n_img = IMG_TAG_RE.find_iter(&body).count() + SVG_IMAGE_TAG_RE.find_iter(&body).count();
        if n_img == 0 {
            st.text += 1;
            continue;
        }
        let base = page.parent().unwrap_or_else(|| Path::new(""));
        let mut note_ref = |href: &str| {
            if let Some(p) = resolve_href(base, href) {
                if p.is_file() {
                    seen_refs.insert(rel_to_work(&work_norm, &p));
                }
            }
        };
        for tag in IMG_TAG_RE.find_iter(&body) {
            if let Some(m) = SRC_RE.captures(tag.as_str()) {
                note_ref(&m[1]);
            }
        }
        for tag in SVG_IMAGE_TAG_RE.find_iter(&body) {
            if let Some(m) = HREF_RE.captures(tag.as_str()) {
                note_ref(&m[1]);
            }
        }
        let txt = novel_text_len(&body);
        let kind = if n_img == 1 && txt < 10 {
            ItemKind::Page
        } else if txt < 10 {
            ItemKind::Gallery
        } else {
            ItemKind::Mixed
        };
        items.push(PageItem {
            path: page.clone(),
            raw,
            kind,
        });
    }

    let mut page_used: HashSet<PathBuf> = HashSet::new();

    // Apply one rewritten page: skip when unchanged; reject structural breaks.
    macro_rules! apply_page {
        ($page:expr, $raw:expr, $new:expr) => {{
            let new_text: String = $new;
            if new_text != *$raw {
                if xml_ok($raw) && !xml_ok(&new_text) {
                    st.broke += 1;
                    let pstr = $page.to_string_lossy().into_owned();
                    let name = basename(&pstr).to_owned();
                    log(&format!(
                        "      ⚠ {} 改写后结构不合法，已放弃该页改动",
                        name
                    ));
                } else if let Err(e) = write_python_text($page, &new_text) {
                    return ProcessResult::fail(format!("处理失败：{e}"));
                }
            }
        }};
    }

    // First pass: full-page illustrations and gallery pages.
    for item in &items {
        match item.kind {
            ItemKind::Page => {
                let new_text = do_page(
                    &item.path,
                    &item.raw,
                    target,
                    &mut jobs,
                    &mut st,
                    &mut page_used,
                );
                apply_page!(&item.path, &item.raw, new_text);
                st.page += 1;
            }
            ItemKind::Gallery => {
                let new_text = do_mixed(
                    &item.path,
                    &item.raw,
                    target,
                    &mut jobs,
                    &mut st,
                    &mut page_used,
                    true,
                );
                apply_page!(&item.path, &item.raw, new_text);
                st.gal += 1;
            }
            ItemKind::Mixed => {}
        }
    }

    // Second pass: mixed pages (images claimed by page/gallery are shared).
    for item in &items {
        if item.kind != ItemKind::Mixed {
            continue;
        }
        let new_text = do_mixed(
            &item.path,
            &item.raw,
            target,
            &mut jobs,
            &mut st,
            &mut page_used,
            false,
        );
        apply_page!(&item.path, &item.raw, new_text);
        st.mixed += 1;
    }

    // OPF-only cover (not referenced by any page).
    let work_root = work.path().to_path_buf();
    let sep = std::path::MAIN_SEPARATOR_STR;
    let cover = cover_path(
        |name| {
            let p = work_root.join(name.replace('/', sep));
            fs::read(p).ok()
        },
        &rel_names,
    );
    if let Some(cover) = cover {
        if !seen_refs.contains(&cover) {
            let fp = work.path().join(cover.replace('/', sep));
            if let Some((w0, h0)) = img_size_file(&fp) {
                if w0.min(h0) >= MIN_SIDE {
                    let (tw, th, rot) = plan_page(w0, h0, target);
                    let needs = rot != 0 || !within_tolerance(tw, w0) || !within_tolerance(th, h0);
                    if needs {
                        jobs.push(Job {
                            src: fp,
                            tw,
                            th,
                            rot,
                        });
                        st.cover += 1;
                    }
                }
            }
        }
    }

    log(&format!(
        "      插图页 {}（旋转 {}）· 图集页 {} · 混排页 {}（内嵌图 {}）· 封面 {} · 文字页 {} · 跳过小图 {}",
        st.page, st.rot, st.gal, st.mixed, st.inline, st.cover, st.text, st.skip
    ));

    // Deduplicate jobs by source path, keeping the largest target area; the
    // first-seen key order is preserved (Python dict assignment semantics).
    let mut order: Vec<PathBuf> = Vec::new();
    let mut uniq: HashMap<PathBuf, Job> = HashMap::new();
    for job in jobs {
        match uniq.get_mut(&job.src) {
            Some(prev) => {
                let area_new = job.tw as u64 * job.th as u64;
                let area_prev = prev.tw as u64 * prev.th as u64;
                if area_new > area_prev {
                    *prev = job;
                }
            }
            None => {
                order.push(job.src.clone());
                uniq.insert(job.src.clone(), job);
            }
        }
    }
    let jobs: Vec<Job> = order.iter().filter_map(|k| uniq.get(k).cloned()).collect();
    st.done = jobs.len();

    if !jobs.is_empty() {
        process_images(&jobs, opts, &mut log);
    }

    if let Err(e) = pack_epub_keep_junk(work.path(), dst) {
        return ProcessResult::fail(format!("处理失败：{}", novel_err_text(&e)));
    }
    let size_mb = fs::metadata(dst)
        .map(|m| m.len() as f64 / 1_048_576.0)
        .unwrap_or(0.0);
    let msg = if st.broke > 0 {
        format!("完成（{} 页因结构风险未改）", st.broke)
    } else if st.done == 0 {
        "已适配，无需处理".to_owned()
    } else {
        "完成".to_owned()
    };
    ProcessResult {
        ok: true,
        msg,
        done: st.done,
        skipped: st.skip,
        size_mb,
    }
}

/// Python `novel_core.process_kf8_novel`: Calibre EPUB round trip for MOBI/AZW3
/// novels. Same messages as Python (`需要 Calibre 才能处理该格式`,
/// `Calibre 转换失败`, `Calibre 转回失败`, `完成（经 Calibre 往返）`).
pub fn process_kf8_novel<F: FnMut(&str)>(
    src: &Path,
    dst: &Path,
    target: &NovelTarget,
    opts: &Options,
    mut log: F,
) -> ProcessResult {
    let calibre = match &opts.calibre {
        Some(s) if !s.is_empty() => Some(s.clone()),
        _ => crate::env_tools::find_calibre(None),
    };
    process_kf8_novel_with_calibre(src, dst, target, opts, calibre.as_deref(), &mut log)
}

/// Same as [`process_kf8_novel`] with an explicit resolved Calibre path
/// (`None`/empty simulates a missing Calibre; used by tests and callers that
/// already probed the tool).
pub fn process_kf8_novel_with_calibre<F: FnMut(&str)>(
    src: &Path,
    dst: &Path,
    target: &NovelTarget,
    opts: &Options,
    calibre: Option<&str>,
    log: &mut F,
) -> ProcessResult {
    use crate::kf8_process::{head_chars, run_tool, tmp_out_path, CmdFailure, CALIBRE_TIMEOUT};
    let Some(calibre) = calibre.filter(|s| !s.is_empty()) else {
        return ProcessResult::fail("需要 Calibre 才能处理该格式");
    };
    let work = match WorkDir::create("ln_kf8_") {
        Ok(w) => w,
        Err(e) => return ProcessResult::fail(format!("处理失败：{e}")),
    };

    let mid_in = work.path().join("in.epub");
    log("      Calibre 转 EPUB …");
    match run_tool(
        calibre,
        &[
            src.as_os_str().to_os_string(),
            mid_in.as_os_str().to_os_string(),
        ],
        CALIBRE_TIMEOUT,
    ) {
        Ok(()) => {}
        Err(CmdFailure::Timeout) => return ProcessResult::fail("Calibre 转换超时"),
        Err(CmdFailure::Failed(msg)) => return ProcessResult::fail(head_chars(&msg, 200)),
    }
    if !mid_in.exists() {
        return ProcessResult::fail("Calibre 转换失败");
    }

    let mid_out = work.path().join("out.epub");
    let r = process_epub_novel(&mid_in, &mid_out, target, opts, &mut *log);
    if !r.ok {
        return r;
    }

    let ext = crate::html_util::split_ext(basename(&dst.to_string_lossy()))
        .1
        .to_lowercase();
    log(&format!(
        "      Calibre 转回 {} …",
        ext.trim_start_matches('.').to_uppercase()
    ));
    let tmp_out = tmp_out_path(dst);
    if tmp_out.exists() {
        if let Err(e) = fs::remove_file(&tmp_out) {
            return ProcessResult::fail(format!("处理失败：{e}"));
        }
    }
    match run_tool(
        calibre,
        &[
            mid_out.as_os_str().to_os_string(),
            tmp_out.as_os_str().to_os_string(),
        ],
        CALIBRE_TIMEOUT,
    ) {
        Ok(()) => {}
        Err(CmdFailure::Timeout) => {
            let _ = fs::remove_file(&tmp_out);
            return ProcessResult::fail("Calibre 转换超时");
        }
        Err(CmdFailure::Failed(msg)) => {
            let _ = fs::remove_file(&tmp_out);
            return ProcessResult::fail(head_chars(&msg, 200));
        }
    }
    if !tmp_out.exists() {
        return ProcessResult::fail("Calibre 转回失败");
    }
    if let Err(e) = crate::zip_epub::commit_temp(&tmp_out, dst) {
        let _ = fs::remove_file(&tmp_out);
        return ProcessResult::fail(head_chars(&e.to_string(), 200));
    }
    let size_mb = fs::metadata(dst)
        .map(|m| m.len() as f64 / 1_048_576.0)
        .unwrap_or(0.0);
    ProcessResult {
        ok: true,
        msg: "完成（经 Calibre 往返）".to_owned(),
        done: r.done,
        skipped: r.skipped,
        size_mb,
    }
}

/// Python `novel_core.process_novel`: dispatch `.epub` to the novel pipeline,
/// MOBI/KF8 family to the Calibre round trip, everything else rejected with
/// the exact Python message.
pub fn process_novel<F: FnMut(&str)>(
    src: &Path,
    dst: &Path,
    target: &NovelTarget,
    opts: &Options,
    log: F,
) -> ProcessResult {
    let ext = crate::pipeline::file_ext_lower(src);
    if ext == ".epub" {
        return process_epub_novel(src, dst, target, opts, log);
    }
    if crate::kf8_process::KF8_EXT.contains(&ext.as_str()) {
        return process_kf8_novel(src, dst, target, opts, log);
    }
    ProcessResult::fail("轻小说模式只处理 EPUB / MOBI / AZW3")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::comic::Options;
    use crate::novel::NovelTarget;

    #[test]
    fn corrupt_archive_reports_python_failure_message() {
        let td = std::env::temp_dir().join(format!("mrz_nproc_{}", std::process::id()));
        let _ = fs::remove_dir_all(&td);
        fs::create_dir_all(&td).unwrap();
        let src = td.join("bad.epub");
        fs::write(&src, b"not a zip").unwrap();
        let dst = td.join("out.epub");
        let target = NovelTarget::new(1440, 1920, 1300, true, 1);
        let opts = Options::new("spline", 2);
        let mut logs: Vec<String> = Vec::new();
        let res = process_epub_novel(&src, &dst, &target, &opts, |m| logs.push(m.to_owned()));
        assert!(!res.ok);
        assert_eq!(res.msg, "处理失败：File is not a zip file");
        assert!(!dst.exists());
        let _ = fs::remove_dir_all(&td);
    }
}
