//! File collection, output naming and overwrite/confirmation rules (node 24).
//!
//! Mirrors the Python helpers shared by the classic UI and Studio:
//! - `resize_core.SUPPORTED_EXT` extension groups and `collect(paths,
//!   recursive)` (absolute paths, case-insensitive extension filter,
//!   case-insensitive de-duplication, final code-point sort);
//! - output naming `base + suffix + ext` where suffix is `Target::suffix()`
//!   (`_1920高`) or `NovelTarget::suffix()` (`_1920屏`), using
//!   `ntpath.splitext` rules for multi-dot / hidden / trailing-dot names;
//! - `plan_output` three modes (`same` / `custom` / `inplace`), the
//!   "output exists & overwrite off" skip, the "output occupied" preflight and
//!   the readable error strings of both Python UIs;
//! - the in-place overwrite confirmation state needed by both GUIs (classic
//!   `messagebox.askyesno` text per module and Studio `confirmAction` title /
//!   body / confirm label), returned by the core so the GUI only renders it.

use std::collections::HashSet;
use std::fs::{self, OpenOptions};
use std::io;
use std::path::{Component, Path, PathBuf};

use crate::comic::Target;
use crate::epub_process::OutputPlan;
use crate::error::MrzError;
use crate::html_util::{basename, split_ext};
use crate::novel::NovelTarget;

/// Python `resize_core.EXT_EPUB`.
pub const EXT_EPUB: &[&str] = &[".epub"];
/// Python `resize_core.EXT_ZIP`.
pub const EXT_ZIP: &[&str] = &[".zip", ".cbz"];
/// Python `resize_core.EXT_PDF`.
pub const EXT_PDF: &[&str] = &[".pdf"];
/// Python `resize_core.EXT_KF8`.
pub const EXT_KF8: &[&str] = &[".mobi", ".azw3", ".azw", ".prc"];
/// Python `resize_core.SUPPORTED_EXT` (concatenation order preserved).
pub const SUPPORTED_EXT: &[&str] = &[
    ".epub", ".zip", ".cbz", ".pdf", ".mobi", ".azw3", ".azw", ".prc",
];

/// Python `os.path.abspath` equivalent (lexical, no symlink resolution):
/// make absolute against the current directory, drop `.`, resolve `..`.
pub fn lexical_absolute(path: &Path) -> PathBuf {
    let full = if path.is_absolute() {
        path.to_path_buf()
    } else {
        match std::env::current_dir() {
            Ok(cwd) => cwd.join(path),
            Err(_) => path.to_path_buf(),
        }
    };
    let mut out = PathBuf::new();
    for comp in full.components() {
        match comp {
            Component::Prefix(_) | Component::RootDir => out.push(comp.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                // Pop only normal components; a parent at the root is a no-op.
                if matches!(out.components().next_back(), Some(Component::Normal(_))) {
                    out.pop();
                }
            }
            Component::Normal(s) => out.push(s),
        }
    }
    out
}

fn has_supported_ext(path: &Path) -> bool {
    let low = path.to_string_lossy().to_lowercase();
    SUPPORTED_EXT.iter().any(|ext| low.ends_with(ext))
}

/// Python `studio/backend.py::_has_subdir` / classic hint check: true when
/// `path` is a directory containing at least one immediate subdirectory
/// (symlinked directories are not followed, like `os.scandir(...).is_dir(follow_symlinks=False)`).
pub fn dir_has_subdir(path: &Path) -> bool {
    if !path.is_dir() {
        return false;
    }
    match fs::read_dir(path) {
        Ok(rd) => rd
            .flatten()
            .any(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false)),
        Err(_) => false,
    }
}

fn walk_recursive(dir: &Path, out: &mut Vec<PathBuf>, warnings: &mut Vec<String>) {
    let rd = match fs::read_dir(dir) {
        Ok(rd) => rd,
        Err(e) => {
            warnings.push(format!("无法读取目录（{}）：{e}", dir.display()));
            return;
        }
    };
    let mut entries = Vec::new();
    for item in rd {
        match item {
            Ok(entry) => entries.push(entry),
            Err(e) => warnings.push(format!("无法读取目录（{}）：{e}", dir.display())),
        }
    }
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let p = entry.path();
        let is_dir = match entry.file_type() {
            Ok(t) => t.is_dir(),
            Err(e) => {
                warnings.push(format!("无法读取目录项（{}）：{e}", p.display()));
                false
            }
        };
        if is_dir {
            walk_recursive(&p, out, warnings);
        } else if p.is_file() && has_supported_ext(&p) {
            out.push(lexical_absolute(&p));
        }
    }
}

/// Python `resize_core.collect(paths, recursive)` plus readable warnings.
///
/// File order / de-duplication / sorting are identical to [`collect`]. The
/// warning list explains why an input produced nothing (missing path,
/// unreadable directory); Python's `os.walk` silently skips these, the Rust
/// engine surfaces them as `warn` logs / `scan` JSON `warnings`.
pub fn collect_with_warnings(paths: &[PathBuf], recursive: bool) -> (Vec<PathBuf>, Vec<String>) {
    let mut out: Vec<PathBuf> = Vec::new();
    let mut warnings: Vec<String> = Vec::new();
    for raw in paths {
        let p = lexical_absolute(raw);
        if p.is_file() {
            if has_supported_ext(&p) {
                out.push(p);
            }
        } else if p.is_dir() {
            if recursive {
                walk_recursive(&p, &mut out, &mut warnings);
            } else {
                match fs::read_dir(&p) {
                    Ok(rd) => {
                        for item in rd {
                            match item {
                                Ok(entry) => {
                                    let fp = entry.path();
                                    if fp.is_file() && has_supported_ext(&fp) {
                                        out.push(lexical_absolute(&fp));
                                    }
                                }
                                Err(e) => {
                                    warnings.push(format!("无法读取目录（{}）：{e}", p.display()))
                                }
                            }
                        }
                    }
                    Err(e) => warnings.push(format!("无法读取目录（{}）：{e}", p.display())),
                }
            }
        } else {
            match fs::metadata(raw) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    warnings.push(format!("路径不存在：{}", raw.display()));
                }
                Err(e) => warnings.push(format!("无法访问路径（{}）：{e}", raw.display())),
                // An existing file with an unsupported extension is silently
                // ignored, exactly like Python `collect`.
                Ok(meta) if meta.is_file() => {}
                Ok(_) => warnings.push(format!("不是文件或目录：{}", raw.display())),
            }
        }
    }
    let mut seen: HashSet<String> = HashSet::new();
    let mut uniq: Vec<PathBuf> = Vec::new();
    for f in out {
        let key = f.to_string_lossy().to_lowercase();
        if seen.insert(key) {
            uniq.push(f);
        }
    }
    uniq.sort_by(|a, b| {
        a.to_string_lossy()
            .as_ref()
            .cmp(b.to_string_lossy().as_ref())
    });
    (uniq, warnings)
}

/// Python `resize_core.collect(paths, recursive)`:
/// - file paths with a supported extension are kept as absolute paths;
/// - directories contribute their files (recursively when `recursive`);
/// - de-duplicated case-insensitively (first occurrence kept), then sorted
///   lexicographically by the absolute path string.
pub fn collect(paths: &[PathBuf], recursive: bool) -> Vec<PathBuf> {
    collect_with_warnings(paths, recursive).0
}

/// Generic Python output name: `base + suffix + ext` using `ntpath` rules on
/// the input file name.
pub fn out_name_with_suffix(src: &Path, suffix: &str) -> String {
    let s = src.to_string_lossy();
    let name = basename(&s);
    let (base, ext) = split_ext(name);
    format!("{base}{suffix}{ext}")
}

/// Python `resize_core.out_name(src, target)` for comic targets.
pub fn out_name(src: &Path, target: &Target) -> String {
    out_name_with_suffix(src, &target.suffix())
}

/// Studio/classic novel output name (`stem + target.suffix() + ext`).
pub fn out_name_novel(src: &Path, target: &NovelTarget) -> String {
    out_name_with_suffix(src, &target.suffix())
}

/// Shared output decision for both modules (same logic as the Python
/// backends' run loops):
/// - `inplace`: destination is the source itself (`overwriting = true`, no
///   preflight; the atomic temp-write in the processor protects the source);
/// - `custom`: destination directory is `out_dir` (created if missing; empty
///   value -> `请选择输出目录。` config error, unusable -> `输出目录不可用：…`
///   config error carrying the path and the underlying `io::ErrorKind`);
/// - `same`: source directory;
/// - existing destination with `overwrite == false` -> `SkipExists`;
/// - existing destination with `overwrite == true` -> append-probe
///   (`open(dst, "ab")`) to detect locked/read-only files (`Occupied`).
pub fn plan_output_with_suffix(
    src: &Path,
    suffix: &str,
    out_mode: &str,
    out_dir: &str,
    overwrite: bool,
) -> Result<OutputPlan, MrzError> {
    if out_mode == "inplace" {
        return Ok(OutputPlan::Write {
            dst: src.to_path_buf(),
            overwriting: true,
        });
    }
    let dst_dir: PathBuf = if out_mode == "custom" {
        let d = out_dir.trim();
        if d.is_empty() {
            return Err(MrzError::config("请选择输出目录。"));
        }
        let p = PathBuf::from(d);
        fs::create_dir_all(&p).map_err(|e| {
            MrzError::config(format!("输出目录不可用：{e}"))
                .with_path(&p)
                .with_detail(e.to_string())
                .with_io_kind(e.kind())
        })?;
        p
    } else {
        src.parent().map(|p| p.to_path_buf()).unwrap_or_default()
    };
    let dst = dst_dir.join(out_name_with_suffix(src, suffix));
    if dst.exists() {
        if !overwrite {
            return Ok(OutputPlan::SkipExists { dst });
        }
        match OpenOptions::new().append(true).open(&dst) {
            Ok(_) => Ok(OutputPlan::Write {
                dst,
                overwriting: true,
            }),
            Err(_) => Ok(OutputPlan::Occupied {
                dst,
                message: "输出文件被占用，无法覆盖（关掉正在看它的程序再试）".to_owned(),
            }),
        }
    } else {
        Ok(OutputPlan::Write {
            dst,
            overwriting: false,
        })
    }
}

/// Comic output decision (compatibility wrapper).
pub fn plan_output(
    src: &Path,
    target: &Target,
    out_mode: &str,
    out_dir: &str,
    overwrite: bool,
) -> Result<OutputPlan, MrzError> {
    plan_output_with_suffix(src, &target.suffix(), out_mode, out_dir, overwrite)
}

/// Novel output decision.
pub fn plan_output_novel(
    src: &Path,
    target: &NovelTarget,
    out_mode: &str,
    out_dir: &str,
    overwrite: bool,
) -> Result<OutputPlan, MrzError> {
    plan_output_with_suffix(src, &target.suffix(), out_mode, out_dir, overwrite)
}

/// Verdict-based skip rule shared by both Python UIs' comic run loops
/// (`studio/backend.py::_run_comic` / classic GUI).
pub fn skip_reason_for(verdict: &str) -> Option<&'static str> {
    match verdict {
        "文字版" => Some("文字版，跳过"),
        "点对点" => Some("已点对点，跳过"),
        _ => None,
    }
}

/// In-place overwrite confirmation data returned by the core.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InplaceConfirm {
    /// Always true when constructed; callers decide when to ask
    /// (`apply && out_mode == "inplace"`).
    pub required: bool,
    /// `"comic"` or `"novel"`.
    pub module: String,
    pub count: usize,
    /// Studio dialog title.
    pub title: String,
    /// Studio confirm button label.
    pub confirm_label: String,
    /// Studio body as plain text (the web UI wraps the count in `<b>`).
    pub studio_body: String,
    /// Classic `messagebox.askyesno` message text.
    pub classic_message: String,
}

/// True when the GUI must ask for an in-place overwrite confirmation.
pub fn needs_inplace_confirm(apply: bool, out_mode: &str) -> bool {
    apply && out_mode == "inplace"
}

/// Python classic `messagebox.askyesno` text for in-place override.
pub fn classic_inplace_message(module: &str, count: usize) -> String {
    if module == "novel" {
        format!(
            "将直接覆盖列表里的 {count} 个源文件，原始内容不可恢复。\n\n\
             已经是目标尺寸的插图会自动跳过，不会被改写。\n\n确定继续吗？"
        )
    } else {
        format!(
            "将直接覆盖列表里的 {count} 个源文件，原始内容不可恢复。\n\n\
             已经点对点的文件会自动跳过，不会被改写。\n\n确定继续吗？"
        )
    }
}

/// Confirmation state for an in-place run (`Studio` and classic texts).
pub fn confirm_inplace(module: &str, count: usize) -> InplaceConfirm {
    let module = if module == "novel" { "novel" } else { "comic" };
    InplaceConfirm {
        required: true,
        module: module.to_owned(),
        count,
        title: "原地覆盖源文件？".to_owned(),
        confirm_label: "确认覆盖".to_owned(),
        studio_body: format!(
            "将直接替换列表里的 {count} 个源文件，原始内容不可恢复。\n\n\
             已经是目标尺寸的插图会自动跳过，不会被改写。"
        ),
        classic_message: classic_inplace_message(module, count),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn out_name_handles_multi_dot_chinese_and_targets() {
        let t = Target::new(1440, 1920);
        assert_eq!(
            out_name(Path::new("D:/书/卷一.v2.CBZ"), &t),
            "卷一.v2_1920高.CBZ"
        );
        assert_eq!(out_name(Path::new("plain"), &t), "plain_1920高");
        let nt = NovelTarget::new(1072, 1448, 1000, true, 2);
        assert_eq!(
            out_name_novel(Path::new("D:/x/a..b.epub"), &nt),
            "a..b_1448屏.epub"
        );
    }

    #[test]
    fn inplace_confirmation_texts_match_python() {
        assert!(!needs_inplace_confirm(false, "inplace"));
        assert!(needs_inplace_confirm(true, "inplace"));
        let comic = confirm_inplace("comic", 3);
        assert_eq!(comic.title, "原地覆盖源文件？");
        assert_eq!(comic.confirm_label, "确认覆盖");
        assert_eq!(comic.count, 3);
        assert!(comic.classic_message.contains("已经点对点的文件会自动跳过"));
        let novel = confirm_inplace("novel", 2);
        assert!(novel
            .classic_message
            .contains("已经是目标尺寸的插图会自动跳过"));
        assert!(novel.studio_body.contains("列表里的 2 个源文件"));
    }

    #[test]
    fn lexical_absolute_resolves_dots() {
        let cwd = std::env::current_dir().unwrap();
        let abs = lexical_absolute(Path::new("a/./b/../c.epub"));
        assert_eq!(abs, cwd.join("a").join("c.epub"));
    }

    #[test]
    fn collect_with_warnings_reports_missing_and_non_paths_without_changing_files() {
        let td = std::env::temp_dir().join(format!(
            "mrz_collect_warn_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(td.join("sub")).unwrap();
        std::fs::write(td.join("a.epub"), b"x").unwrap();
        std::fs::write(td.join("note.txt"), b"x").unwrap();
        std::fs::write(td.join("sub/b.EPUB"), b"x").unwrap();

        let missing = td.join("nope.epub");
        let (files, warnings) =
            collect_with_warnings(&[td.clone(), missing.clone(), td.join("note.txt")], true);
        let rel: Vec<String> = files
            .iter()
            .map(|p| {
                p.strip_prefix(&td)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/")
            })
            .collect();
        assert_eq!(rel, vec!["a.epub", "sub/b.EPUB"]);
        assert_eq!(warnings.len(), 1, "warnings={warnings:?}");
        assert_eq!(warnings[0], format!("路径不存在：{}", missing.display()));
        // `collect` keeps the exact same file list and drops warnings.
        assert_eq!(collect(&[td.clone(), missing.clone()], true), files);

        // A directory without the recursive flag only returns the top level.
        let (files, warnings) = collect_with_warnings(std::slice::from_ref(&td), false);
        assert_eq!(files, vec![lexical_absolute(&td.join("a.epub"))]);
        assert!(warnings.is_empty());

        // An existing unsupported file is silently ignored (Python semantics).
        let (files, warnings) = collect_with_warnings(&[td.join("note.txt")], true);
        assert!(files.is_empty());
        assert!(warnings.is_empty());

        let _ = std::fs::remove_dir_all(&td);
    }
}
