//! Comic EPUB processing pipeline and output rules (node 10).
//!
//! Mirrors `resize_core.process_epub` + `process_images` and the per-file
//! output/skip rules of the two Python UIs (`studio/backend.py::_run_comic`):
//! 1. extract all entries to a temp work dir (macOS junk kept, like Python's
//!    `zipfile.extractall`);
//! 2. text guard: count visible characters of `.html/.xhtml/.htm` files
//!    (`read_utf8_ignore_newlines`); `> TEXT_LIMIT` -> skip with
//!    `文字版（正文约 N 字），已跳过`;
//! 3. collect images (lowercase extensions), probe sizes, plan each with
//!    `plan_image`; unreadable images increment `skipped`; images whose
//!    planned size equals current size with no rotation are skipped; others
//!    are resized in place (temp sibling `.mrz_tmp` + rename, `resize_image`
//!    ffmpeg/native dispatch);
//! 4. rewrite every XHTML/HTML and CSS file via `rewrite_html_file` /
//!    `rewrite_css_file` (size map keys are work-relative lowercase `/` paths);
//! 5. pack as EPUB keeping every file (mimetype stored first, the rest
//!    deflated, deterministic sorted order, atomic replace).
//!
//! Output naming / skip matrix (`out_name` + `plan_output`) mirrors Python
//! `core.out_name` and the backend's out_mode (`same` / `custom` / `inplace`)
//! handling, including the "output exists & overwrite off" skip and the
//! occupied-file preflight.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use rayon::prelude::*;

use crate::archive_prep::rel_key;
use crate::comic::{plan_image, Options, Target, TEXT_LIMIT};
use crate::html_util::{read_utf8_ignore_newlines, text_chars};
use crate::image_backend::resize_image;
use crate::image_probe::img_size_file;
use crate::rewrite::{rewrite_css_file, rewrite_html_file, SizeMap};
use crate::zip_epub::{extract_all_keep_junk, pack_epub_keep_junk};

/// Result of one file processing pass (Python `resize_core.Result`).
#[derive(Debug, Clone, PartialEq)]
pub struct ProcessResult {
    pub ok: bool,
    pub msg: String,
    pub done: usize,
    pub skipped: usize,
    pub size_mb: f64,
}

impl ProcessResult {
    pub(crate) fn fail(msg: impl Into<String>) -> Self {
        Self {
            ok: false,
            msg: msg.into(),
            done: 0,
            skipped: 0,
            size_mb: 0.0,
        }
    }
}

/// Output destination decision from `plan_output`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OutputPlan {
    /// Write to `dst`; `overwriting` is true when an existing output is replaced
    /// (or for in-place runs where the source file is the destination).
    Write { dst: PathBuf, overwriting: bool },
    /// Output exists and `overwrite` is false: caller skips this file.
    SkipExists { dst: PathBuf },
    /// Output exists and is locked/inaccessible: caller fails this file.
    Occupied { dst: PathBuf, message: String },
}

/// Python `resize_core.out_name(src, target)`: `base + "_<h>高" + ext`.
pub fn out_name(src: &Path, target: &Target) -> String {
    crate::file_ops::out_name(src, target)
}

/// Resolve the destination for one input file (comic target).
///
/// Delegates to [`crate::file_ops::plan_output`]; see that function for the
/// `same` / `custom` / `inplace` semantics and readable errors.
pub fn plan_output(
    src: &Path,
    target: &Target,
    out_mode: &str,
    out_dir: &str,
    overwrite: bool,
) -> Result<OutputPlan, crate::error::MrzError> {
    crate::file_ops::plan_output(src, target, out_mode, out_dir, overwrite)
}

/// Verdict-based skip rule shared by both Python UIs' comic run loops.
pub fn skip_reason_for(verdict: &str) -> Option<&'static str> {
    crate::file_ops::skip_reason_for(verdict)
}

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Temp work dir removed on drop (success, error or panic).
pub(crate) struct WorkDir(PathBuf);

impl WorkDir {
    pub(crate) fn create(prefix: &str) -> io::Result<Self> {
        let n = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!("{}_{}_{}", prefix, std::process::id(), n));
        fs::create_dir_all(&path)?;
        Ok(Self(path))
    }

    pub(crate) fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for WorkDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub(crate) fn round1(v: f64) -> f64 {
    format!("{:.1}", v).parse::<f64>().unwrap_or(v)
}

pub(crate) fn is_image_file(p: &Path) -> bool {
    let low = p
        .file_name()
        .and_then(|n| n.to_str())
        .map(|s| s.to_lowercase())
        .unwrap_or_default();
    crate::comic_scan::IMG_EXT
        .iter()
        .any(|ext| low.ends_with(ext))
}

fn is_page_file(low_name: &str) -> bool {
    low_name.ends_with(".html") || low_name.ends_with(".xhtml") || low_name.ends_with(".htm")
}

/// All regular files under `root`, sorted by their full path string (same
/// ordering as Python's `out.sort()` on absolute paths in `_collect_images`).
pub(crate) fn collect_files_sorted(root: &Path) -> Vec<PathBuf> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(rd) = fs::read_dir(dir) else {
            return;
        };
        let mut entries: Vec<PathBuf> = rd.filter_map(|e| e.ok().map(|e| e.path())).collect();
        entries.sort();
        for p in entries {
            if p.is_dir() {
                walk(&p, out);
            } else if p.is_file() {
                out.push(p);
            }
        }
    }
    let mut out = Vec::new();
    walk(root, &mut out);
    out.sort_by(|a, b| {
        a.to_string_lossy()
            .as_ref()
            .cmp(b.to_string_lossy().as_ref())
    });
    out
}

pub(crate) fn relative_posix(root: &Path, p: &Path) -> String {
    match p.strip_prefix(root) {
        Ok(rel) => rel
            .components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join("/"),
        Err(_) => p.to_string_lossy().replace('\\', "/"),
    }
}

/// Python text guard: sum `text_chars` across `.html/.xhtml/.htm` files
/// (UTF-8 `errors="ignore"` + universal newlines), stop as soon as the limit
/// is exceeded.
fn text_guard_chars(work: &Path) -> u64 {
    let mut chars: u64 = 0;
    for p in collect_files_sorted(work) {
        let low = p
            .file_name()
            .and_then(|n| n.to_str())
            .map(|s| s.to_lowercase())
            .unwrap_or_default();
        if !is_page_file(&low) {
            continue;
        }
        if let Some(text) = read_utf8_ignore_newlines(&p) {
            chars += text_chars(&text) as u64;
        }
        if chars > TEXT_LIMIT as u64 {
            break;
        }
    }
    chars
}

#[derive(Clone)]
pub(crate) struct Job {
    pub(crate) src: PathBuf,
    pub(crate) tw: u32,
    pub(crate) th: u32,
    pub(crate) rot: u8,
}

fn run_image_job(job: &Job, opts: &Options) -> Result<(), String> {
    let mut tmp_os = job.src.as_os_str().to_os_string();
    tmp_os.push(".mrz_tmp");
    let tmp = PathBuf::from(tmp_os);
    match resize_image(
        opts.ffmpeg.as_deref(),
        &job.src,
        &tmp,
        job.tw,
        job.th,
        opts,
        job.rot,
    ) {
        Ok(_) => match fs::rename(&tmp, &job.src) {
            Ok(()) => Ok(()),
            Err(e) => {
                let _ = fs::remove_file(&tmp);
                Err(format!("替换原图失败：{e}"))
            }
        },
        Err(e) => {
            let _ = fs::remove_file(&tmp);
            Err(e.to_string())
        }
    }
}

/// Python `process_images` for in-place jobs: resize each image to a `.mrz_tmp`
/// sibling then rename over the original; failures log `! 跳过 <name>：<error>`
/// and do not abort the rest. Worker threads clamped to 2 (resource limit).
pub(crate) fn process_images<F: FnMut(&str)>(
    jobs: &[Job],
    opts: &Options,
    log: &mut F,
) -> (usize, usize) {
    if jobs.is_empty() {
        return (0, 0);
    }
    let threads = opts.workers.clamp(1, 2);
    let total = jobs.len();
    // Node 32: image-level progress (`sub` events) for the GUI footer. The
    // sink handle is shared so rayon workers report each completion as it
    // happens (Python `on_done(done, total)`), not as a burst at the end.
    let sink = crate::progress::current_sink();
    let completed = std::sync::atomic::AtomicUsize::new(0);
    let report = |n: usize| match &sink {
        Some(s) => {
            if let Ok(mut f) = s.lock() {
                f(n, total);
            }
        }
        None => crate::progress::tick(n, total),
    };
    let run_one = |job: &Job| {
        let r = run_image_job(job, opts);
        let n = completed.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
        report(n);
        r
    };
    let results: Vec<Result<(), String>> = if threads <= 1 || jobs.len() <= 1 {
        jobs.iter().map(run_one).collect()
    } else {
        match rayon::ThreadPoolBuilder::new().num_threads(threads).build() {
            Ok(pool) => pool.install(|| jobs.par_iter().map(run_one).collect()),
            Err(_) => jobs.iter().map(run_one).collect(),
        }
    };
    let mut done = 0usize;
    let mut failed = 0usize;
    for (job, res) in jobs.iter().zip(results) {
        match res {
            Ok(()) => done += 1,
            Err(msg) => {
                failed += 1;
                let name = job
                    .src
                    .file_name()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_default();
                log(&format!("      ! 跳过 {}：{}", name, msg));
            }
        }
    }
    (done, failed)
}

/// Planning result shared by the EPUB and ZIP pipelines.
pub(crate) struct ImagePlan {
    pub(crate) size_map: SizeMap,
    pub(crate) jobs: Vec<Job>,
    pub(crate) skipped: usize,
    pub(crate) rotated: usize,
}

/// Python planning loop used by `process_epub` / `process_zip`:
/// probe each image, plan it, fill `size_map` (rel_key -> planned size),
/// skip unreadable and already point-perfect images, collect jobs.
pub(crate) fn plan_images(
    work: &Path,
    imgs: &[PathBuf],
    target: &Target,
    opts: &Options,
) -> ImagePlan {
    let mut size_map = SizeMap::new();
    let mut jobs: Vec<Job> = Vec::new();
    let mut skipped = 0usize;
    let mut rotated = 0usize;
    for p in imgs {
        let Some((w, h)) = img_size_file(p) else {
            skipped += 1;
            continue;
        };
        let (tw, th, rot) = plan_image(w, h, target, opts);
        size_map.insert(rel_key(&relative_posix(work, p)), (tw, th));
        if rot == 0 && tw == w && th == h {
            skipped += 1;
            continue;
        }
        if rot != 0 {
            rotated += 1;
        }
        jobs.push(Job {
            src: p.clone(),
            tw,
            th,
            rot,
        });
    }
    ImagePlan {
        size_map,
        jobs,
        skipped,
        rotated,
    }
}

/// Suffix appended to the `图片 N 张，需处理 M 张` log line when pages rotate.
pub(crate) fn rotated_note(rotated: usize) -> String {
    if rotated > 0 {
        format!("，其中横跨页旋转 {} 张", rotated)
    } else {
        String::new()
    }
}

/// `round1(size_bytes / 1 MiB)` like Python `round(os.path.getsize(dst)/1048576.0, 1)`.
pub(crate) fn size_mb_of(path: &Path) -> f64 {
    fs::metadata(path)
        .map(|m| round1(m.len() as f64 / 1_048_576.0))
        .unwrap_or(0.0)
}

/// Python `resize_core.process_epub` (EPUB output chain; node 10).
///
/// Log lines are passed to `log` in the same order/text as Python (six leading
/// spaces for the two summary lines, six + `! 跳过` for per-image failures).
pub fn process_epub<F: FnMut(&str)>(
    src: &Path,
    dst: &Path,
    target: &Target,
    opts: &Options,
    mut log: F,
) -> ProcessResult {
    let work = match WorkDir::create("mrz_epub") {
        Ok(w) => w,
        Err(e) => return ProcessResult::fail(format!("创建临时目录失败：{e}")),
    };
    if let Err(e) = extract_all_keep_junk(src, work.path()) {
        return ProcessResult::fail(e.to_string());
    }

    // Text guard: must run before any image work.
    let chars = text_guard_chars(work.path());
    if chars > TEXT_LIMIT as u64 {
        return ProcessResult::fail(format!("文字版（正文约 {} 字），已跳过", chars));
    }

    let files = collect_files_sorted(work.path());
    let imgs: Vec<PathBuf> = files.iter().filter(|p| is_image_file(p)).cloned().collect();
    if imgs.is_empty() {
        return ProcessResult::fail("包内没有图片");
    }

    let plan = plan_images(work.path(), &imgs, target, opts);
    let size_map = plan.size_map;
    let jobs = plan.jobs;
    let skipped = plan.skipped;
    log(&format!(
        "      图片 {} 张，需处理 {} 张{}",
        imgs.len(),
        jobs.len(),
        rotated_note(plan.rotated)
    ));
    if !jobs.is_empty() {
        process_images(&jobs, opts, &mut log);
    }

    // Size declarations / CSS sync across every page and stylesheet.
    let mut changed = 0usize;
    for p in &files {
        let low = p
            .file_name()
            .and_then(|n| n.to_str())
            .map(|s| s.to_lowercase())
            .unwrap_or_default();
        if is_page_file(&low) {
            if rewrite_html_file(p, target, &size_map, Some(work.path())) {
                changed += 1;
            }
        } else if low.ends_with(".css") && rewrite_css_file(p, target) {
            changed += 1;
        }
    }
    log(&format!("      改写 {} 个样式/页面文件", changed));

    if let Err(e) = pack_epub_keep_junk(work.path(), dst) {
        return ProcessResult::fail(e.to_string());
    }
    ProcessResult {
        ok: true,
        msg: "完成".to_owned(),
        done: jobs.len(),
        skipped,
        size_mb: size_mb_of(dst),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicU64;

    static U: AtomicU64 = AtomicU64::new(0);

    struct TempDir(PathBuf);
    impl TempDir {
        fn new(tag: &str) -> Self {
            let n = U.fetch_add(1, Ordering::Relaxed);
            let p = std::env::temp_dir().join(format!(
                "mrz_node10unit_{}_{}_{}",
                std::process::id(),
                tag,
                n
            ));
            fs::create_dir_all(&p).unwrap();
            Self(p)
        }
        fn path(&self) -> &Path {
            &self.0
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn skip_reason_matches_backend_rules() {
        assert_eq!(skip_reason_for("文字版"), Some("文字版，跳过"));
        assert_eq!(skip_reason_for("点对点"), Some("已点对点，跳过"));
        assert_eq!(skip_reason_for("需放大"), None);
        assert_eq!(skip_reason_for("需缩小"), None);
        assert_eq!(skip_reason_for("读取失败"), None);
    }

    #[test]
    fn plan_output_modes_and_skip_rules() {
        let td = TempDir::new("plan");
        let root = td.path();
        let src = root.join("书.v2.EPUB");
        fs::write(&src, b"x").unwrap();
        let target = Target::new(1440, 1920);

        // same dir, no existing output -> write new, not overwriting
        assert_eq!(
            plan_output(&src, &target, "same", "", false).unwrap(),
            OutputPlan::Write {
                dst: root.join("书.v2_1920高.EPUB"),
                overwriting: false
            }
        );
        // inplace always writes the source, marked overwriting
        assert_eq!(
            plan_output(&src, &target, "inplace", "", false).unwrap(),
            OutputPlan::Write {
                dst: src.clone(),
                overwriting: true
            }
        );
        // custom dir
        let custom = root.join("out");
        assert_eq!(
            plan_output(&src, &target, "custom", &custom.to_string_lossy(), false).unwrap(),
            OutputPlan::Write {
                dst: custom.join("书.v2_1920高.EPUB"),
                overwriting: false
            }
        );
        assert!(custom.is_dir());
        // empty custom dir -> config error
        let err = plan_output(&src, &target, "custom", "  ", false).unwrap_err();
        assert_eq!(err.to_string(), "请选择输出目录。");
        assert_eq!(err.kind().code(), "config");

        // existing output & overwrite off -> skip
        let existing = root.join("书.v2_1920高.EPUB");
        fs::write(&existing, b"old").unwrap();
        assert_eq!(
            plan_output(&src, &target, "same", "", false).unwrap(),
            OutputPlan::SkipExists {
                dst: existing.clone()
            }
        );
        // existing output & overwrite on -> write overwriting
        assert_eq!(
            plan_output(&src, &target, "same", "", true).unwrap(),
            OutputPlan::Write {
                dst: existing.clone(),
                overwriting: true
            }
        );

        // occupied simulation: destination path is a directory -> append fails
        let td2 = TempDir::new("occupied");
        let src2 = td2.path().join("b.epub");
        fs::write(&src2, b"x").unwrap();
        fs::create_dir_all(td2.path().join("b_1920高.epub")).unwrap();
        match plan_output(&src2, &target, "same", "", true).unwrap() {
            OutputPlan::Occupied { dst, message } => {
                assert_eq!(dst, td2.path().join("b_1920高.epub"));
                assert!(message.contains("输出文件被占用"));
            }
            other => panic!("expected Occupied, got {other:?}"),
        }
    }
}
