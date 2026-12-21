//! Node 26: end-to-end CLI robustness matrix (`mrz-cli scan / preview / apply`).
//!
//! Covers corrupted archives / PDFs, empty and missing paths, illegal or
//! unwritable output locations, read-only / occupied destinations, Chinese and
//! long paths, same-name outputs, and no leftover `*.mrz_tmp*` files.
//! Everything runs under `%TEMP%\mrz_n26cli_*` and is removed on drop.

// Tests restore temporary read-only fixtures with `Permissions::set_readonly(false)`;
// that is the portable Windows API we want here.
#![allow(clippy::permissions_set_readonly_false)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use mrz_core::zip_epub::EpubBook;
use serde_json::Value;

static COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("mrz_n26cli_{}_{}_{}", std::process::id(), tag, n));
        fs::create_dir_all(&path).expect("create temp dir");
        Self(path)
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

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
}

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_mrz-cli")
}

struct Run {
    code: Option<i32>,
    stdout: String,
    stderr: String,
}

fn run(cwd: &Path, args: &[&str]) -> Run {
    let out = Command::new(bin())
        .args(args)
        .current_dir(cwd)
        .output()
        .expect("run mrz-cli");
    Run {
        code: out.status.code(),
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
    }
}

fn copy_fixture(rel: &str, dst: &Path) {
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent).expect("create fixture parent");
    }
    fs::copy(repo_root().join(rel), dst).expect("copy fixture");
}

fn ndjson(stdout: &str) -> Vec<Value> {
    stdout
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("bad JSON line {l}: {e}")))
        .collect()
}

fn done_of(events: &[Value]) -> &Value {
    events
        .iter()
        .rev()
        .find(|e| e["type"] == "done")
        .unwrap_or_else(|| panic!("no done event in {events:?}"))
}

fn err_logs(events: &[Value]) -> Vec<String> {
    events
        .iter()
        .filter(|e| e["type"] == "log" && e["level"] == "err")
        .filter_map(|e| e["msg"].as_str().map(str::to_owned))
        .collect()
}

/// All files under `root` (relative, `/`-separated), temp files included.
fn walk_files(root: &Path) -> Vec<String> {
    fn rec(dir: &Path, base: &Path, out: &mut Vec<String>) {
        let mut entries: Vec<_> = fs::read_dir(dir)
            .unwrap_or_else(|e| panic!("read_dir {}: {e}", dir.display()))
            .map(|e| e.expect("entry"))
            .collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let p = e.path();
            if e.file_type().expect("file type").is_dir() {
                rec(&p, base, out);
            } else {
                out.push(
                    p.strip_prefix(base)
                        .expect("strip")
                        .to_string_lossy()
                        .replace('\\', "/"),
                );
            }
        }
    }
    let mut out = Vec::new();
    if root.is_dir() {
        rec(root, root, &mut out);
    }
    out
}

fn leftover_temps(root: &Path) -> Vec<String> {
    walk_files(root)
        .into_iter()
        .filter(|n| n.contains("mrz_tmp") || n.ends_with(".tmp"))
        .collect()
}

fn scan_info<'a>(doc: &'a Value, file_name: &str) -> &'a Value {
    doc["files"]
        .as_array()
        .expect("files array")
        .iter()
        .find(|f| {
            f["path"]
                .as_str()
                .and_then(|p| Path::new(p).file_name())
                .and_then(|n| n.to_str())
                == Some(file_name)
        })
        .unwrap_or_else(|| panic!("no scan entry for {file_name}: {doc}"))
        .get("info")
        .expect("info")
}

#[test]
fn corrupt_and_zero_byte_inputs_exit_1_with_readable_errors_and_no_outputs() {
    let td = TempDir::new("corrupt");
    let root = td.path();
    let input = root.join("in");
    fs::create_dir_all(&input).unwrap();
    fs::write(input.join("zero.epub"), b"").unwrap();
    fs::write(input.join("junk.epub"), b"not a zip").unwrap();
    let good = fs::read(repo_root().join("fixtures/epubs/ep01_basic_novel.epub")).unwrap();
    fs::write(input.join("trunc.epub"), &good[..good.len() / 2]).unwrap();
    fs::write(input.join("junk.cbz"), b"junk").unwrap();
    fs::write(input.join("bad.pdf"), b"garbage pdf").unwrap();
    fs::write(input.join("zero.pdf"), b"").unwrap();
    fs::write(input.join("junk.mobi"), b"junk").unwrap();
    copy_fixture("fixtures/pdfs/not_pdf.pdf", &input.join("not_pdf.pdf"));

    // ---- scan comic: valid JSON with one readable error per file, exit 1.
    let out = run(root, &["scan", "--module", "comic", "in"]);
    assert_eq!(
        out.code,
        Some(1),
        "stdout={} stderr={}",
        out.stdout,
        out.stderr
    );
    let doc: Value = serde_json::from_str(&out.stdout).expect("scan JSON");
    assert_eq!(doc["count"], 8);
    assert_eq!(doc["failed"], 8);
    assert_eq!(doc["ok"], false);
    assert_eq!(doc["warnings"], serde_json::json!([]));
    for name in ["zero.epub", "junk.epub", "trunc.epub", "junk.cbz"] {
        let info = scan_info(&doc, name);
        assert_eq!(info["err"], "File is not a zip file", "{name}");
        assert_eq!(info["verdict"], "读取失败", "{name}");
    }
    assert_eq!(
        scan_info(&doc, "junk.mobi")["err"],
        "文件太小，不是有效的 MOBI/AZW3"
    );
    for name in ["bad.pdf", "zero.pdf", "not_pdf.pdf"] {
        let err = scan_info(&doc, name)["err"].as_str().unwrap();
        assert_eq!(
            err, "PDF 读取失败：Failed to load document (PDFium: Data format error).",
            "{name}"
        );
        assert!(!err.contains('\n'), "{name}: {err}");
        assert!(!err.contains("PdfiumLibraryInternalError"), "{name}: {err}");
    }
    let all_errors: Vec<String> = doc["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["info"]["err"].as_str().unwrap().to_owned())
        .collect();
    assert!(
        all_errors
            .iter()
            .all(|e| !e.is_empty() && !e.contains('\n')),
        "{all_errors:?}"
    );

    // ---- apply comic (KF8 skipped): 7 failures, 1 skipped, empty out dir, no temps.
    let out = run(
        root,
        &[
            "apply",
            "--module",
            "comic",
            "--out-mode",
            "custom",
            "--out-dir",
            "out",
            "--skip-kf8",
            "--no-ffmpeg",
            "--no-calibre",
            "--json",
            "in",
        ],
    );
    assert_eq!(
        out.code,
        Some(1),
        "stdout={} stderr={}",
        out.stdout,
        out.stderr
    );
    let events = ndjson(&out.stdout);
    let done = done_of(&events);
    assert_eq!(done["done"], 0);
    assert_eq!(done["skipped"], 1);
    assert_eq!(done["failed"], 7);
    assert_eq!(done["stopped"], false);
    let errs = err_logs(&events);
    assert_eq!(errs.len(), 7, "{errs:?}");
    assert!(
        errs.iter()
            .all(|m| !m.contains('\n') && !m.contains("PdfiumLibraryInternalError")),
        "{errs:?}"
    );
    assert!(
        errs.iter().any(|m| m.ends_with(
            "not_pdf.pdf  →  PDF 读取失败：Failed to load document (PDFium: Data format error)."
        )),
        "{errs:?}"
    );
    assert!(
        errs.iter().any(|m| m.contains("File is not a zip file")),
        "{errs:?}"
    );
    assert!(!errs.iter().any(|m| m.contains("需要 Calibre")), "{errs:?}");
    assert!(
        walk_files(&root.join("out")).is_empty(),
        "{:?}",
        walk_files(&root.join("out"))
    );
    assert!(
        leftover_temps(root).is_empty(),
        "{:?}",
        leftover_temps(root)
    );

    // ---- apply novel on the corrupt EPUBs: failed (never mislabeled as adapted skip).
    let novel_in = root.join("novel_in");
    fs::create_dir_all(&novel_in).unwrap();
    fs::write(novel_in.join("zero.epub"), b"").unwrap();
    fs::write(novel_in.join("junk.epub"), b"not a zip").unwrap();
    fs::copy(input.join("trunc.epub"), novel_in.join("trunc.epub")).unwrap();
    let out = run(
        root,
        &[
            "apply",
            "--module",
            "novel",
            "--out-mode",
            "custom",
            "--out-dir",
            "novel_out",
            "--no-ffmpeg",
            "--no-calibre",
            "--json",
            "novel_in",
        ],
    );
    assert_eq!(
        out.code,
        Some(1),
        "stdout={} stderr={}",
        out.stdout,
        out.stderr
    );
    let events = ndjson(&out.stdout);
    let done = done_of(&events);
    assert_eq!(
        (
            done["done"].as_u64(),
            done["skipped"].as_u64(),
            done["failed"].as_u64()
        ),
        (Some(0), Some(0), Some(3)),
        "corrupt novels must be failures, not skipped: {events:?}"
    );
    let errs = err_logs(&events);
    assert_eq!(errs.len(), 3, "{errs:?}");
    assert!(
        errs.iter()
            .all(|m| m.contains("读取失败：File is not a zip file")),
        "{errs:?}"
    );
    assert!(walk_files(&root.join("novel_out")).is_empty());
    assert!(
        leftover_temps(root).is_empty(),
        "{:?}",
        leftover_temps(root)
    );
}

#[test]
fn empty_and_missing_paths_report_warnings_and_hints() {
    let td = TempDir::new("empty");
    let root = td.path();
    fs::create_dir_all(root.join("empty")).unwrap();

    // Missing path: JSON warnings explain why nothing was collected.
    let out = run(root, &["scan", "does_not_exist"]);
    assert_eq!(
        out.code,
        Some(1),
        "stdout={} stderr={}",
        out.stdout,
        out.stderr
    );
    let doc: Value = serde_json::from_str(&out.stdout).expect("scan JSON");
    assert_eq!(doc["count"], 0);
    assert_eq!(doc["ok"], false);
    assert_eq!(doc["error"], "empty");
    assert_eq!(
        doc["warnings"],
        serde_json::json!(["路径不存在：does_not_exist"])
    );

    // Existing empty directory: no warning, readable message, exit 1.
    let out = run(root, &["scan", "empty"]);
    assert_eq!(out.code, Some(1));
    let doc: Value = serde_json::from_str(&out.stdout).expect("scan JSON");
    assert_eq!(doc["error"], "empty");
    assert_eq!(doc["warnings"], serde_json::json!([]));
    assert!(doc["message"]
        .as_str()
        .unwrap()
        .contains("没有找到支持的文件"));

    // preview on empty dir: readable summary and engine validation message.
    let out = run(root, &["preview", "--no-ffmpeg", "--no-calibre", "empty"]);
    assert_eq!(
        out.code,
        Some(1),
        "stdout={} stderr={}",
        out.stdout,
        out.stderr
    );
    assert!(out.stdout.contains("没有找到支持的文件"), "{}", out.stdout);
    assert!(
        out.stderr.contains("start failed (empty): 先添加文件。"),
        "{}",
        out.stderr
    );

    // Unsupported files only -> nothing collected, no warning.
    fs::write(root.join("empty/note.txt"), b"x").unwrap();
    let out = run(root, &["scan", "empty"]);
    assert_eq!(out.code, Some(1));
    let doc: Value = serde_json::from_str(&out.stdout).expect("scan JSON");
    assert_eq!(doc["count"], 0);
    assert_eq!(doc["warnings"], serde_json::json!([]));

    // --no-subdirs with only a nested book: hint becomes a warning.
    copy_fixture(
        "fixtures/epubs/ep10_comic_point.epub",
        &root.join("nested/inner/book.epub"),
    );
    let out = run(root, &["scan", "--no-subdirs", "nested"]);
    assert_eq!(
        out.code,
        Some(1),
        "stdout={} stderr={}",
        out.stdout,
        out.stderr
    );
    let doc: Value = serde_json::from_str(&out.stdout).expect("scan JSON");
    assert_eq!(doc["count"], 0);
    let warnings = doc["warnings"].as_array().unwrap();
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(
        warnings[0].as_str().unwrap().contains("子目录"),
        "{warnings:?}"
    );

    // preview shows the same hint and writes nothing.
    let before = walk_files(&root.join("nested"));
    let out = run(
        root,
        &[
            "preview",
            "--no-subdirs",
            "--no-ffmpeg",
            "--no-calibre",
            "nested",
        ],
    );
    assert_eq!(
        out.code,
        Some(1),
        "stdout={} stderr={}",
        out.stdout,
        out.stderr
    );
    assert!(out.stdout.contains("子目录"), "{}", out.stdout);
    assert_eq!(walk_files(&root.join("nested")), before);
    assert!(leftover_temps(root).is_empty());
}

#[test]
fn unusable_output_paths_fail_with_config_error_and_no_outputs() {
    let td = TempDir::new("outcfg");
    let root = td.path();
    let input = root.join("in");
    copy_fixture(
        "fixtures/epubs/ep04_mixed_rules.epub",
        &input.join("book.epub"),
    );
    let before = walk_files(&input);

    // (a) out-dir points at an existing file.
    fs::write(root.join("afile.txt"), b"x").unwrap();
    let out = run(
        root,
        &[
            "apply",
            "--out-mode",
            "custom",
            "--out-dir",
            "afile.txt",
            "--no-ffmpeg",
            "--no-calibre",
            "in",
        ],
    );
    assert_eq!(
        out.code,
        Some(1),
        "stdout={} stderr={}",
        out.stdout,
        out.stderr
    );
    assert!(
        out.stderr
            .contains("start failed (config): 输出目录不可用："),
        "{}",
        out.stderr
    );
    assert_eq!(fs::read(root.join("afile.txt")).unwrap(), b"x");

    // (b) out-dir nested under a file; (c) illegal characters -> JSON start_error.
    for (tag, out_dir) in [("a", "afile.txt/sub"), ("b", "bad:out?name")] {
        let out = run(
            root,
            &[
                "apply",
                "--out-mode",
                "custom",
                "--out-dir",
                out_dir,
                "--no-ffmpeg",
                "--no-calibre",
                "--json",
                "in",
            ],
        );
        assert_eq!(
            out.code,
            Some(1),
            "{tag}: stdout={} stderr={}",
            out.stdout,
            out.stderr
        );
        let events = ndjson(&out.stdout);
        let start_err = events
            .iter()
            .find(|e| e["type"] == "start_error")
            .unwrap_or_else(|| panic!("{tag}: {events:?}"));
        assert_eq!(start_err["error"], "config", "{tag}: {start_err}");
        let msg = start_err["message"].as_str().unwrap();
        assert!(msg.contains("输出目录不可用："), "{tag}: {msg}");
        assert!(!msg.contains('\n'), "{tag}: {msg}");
    }
    assert!(!root.join("bad:out?name").exists());
    assert_eq!(walk_files(&input), before, "inputs must be untouched");
    assert!(leftover_temps(root).is_empty());
}

#[test]
fn occupied_or_readonly_destination_fails_without_corrupting_existing_output() {
    let td = TempDir::new("occupied");
    let root = td.path();
    let input = root.join("in");
    copy_fixture(
        "fixtures/epubs/ep04_mixed_rules.epub",
        &input.join("book.epub"),
    );

    // (a) destination exists as a directory + --overwrite -> Occupied preflight.
    let out_dir = root.join("out");
    fs::create_dir_all(out_dir.join("book_1920高.epub")).unwrap();
    let out = run(
        root,
        &[
            "apply",
            "--out-mode",
            "custom",
            "--out-dir",
            "out",
            "--overwrite",
            "--no-ffmpeg",
            "--no-calibre",
            "--json",
            "in",
        ],
    );
    assert_eq!(
        out.code,
        Some(1),
        "stdout={} stderr={}",
        out.stdout,
        out.stderr
    );
    let events = ndjson(&out.stdout);
    let done = done_of(&events);
    assert_eq!(
        (done["done"].as_u64(), done["failed"].as_u64()),
        (Some(0), Some(1))
    );
    let errs = err_logs(&events);
    assert!(
        errs.iter()
            .any(|m| m.contains("输出文件被占用，无法覆盖（关掉正在看它的程序再试）")),
        "{errs:?}"
    );
    assert!(out_dir.join("book_1920高.epub").is_dir());
    assert!(walk_files(&out_dir.join("book_1920高.epub")).is_empty());

    // (b) destination exists read-only + --overwrite -> probe fails, old bytes intact.
    let out2 = root.join("out2");
    fs::create_dir_all(&out2).unwrap();
    let existing = out2.join("book_1920高.epub");
    fs::write(&existing, b"old-output").unwrap();
    let mut perms = fs::metadata(&existing).unwrap().permissions();
    perms.set_readonly(true);
    fs::set_permissions(&existing, perms).unwrap();
    let out = run(
        root,
        &[
            "apply",
            "--out-mode",
            "custom",
            "--out-dir",
            "out2",
            "--overwrite",
            "--no-ffmpeg",
            "--no-calibre",
            "--json",
            "in",
        ],
    );
    let mut perms = fs::metadata(&existing).unwrap().permissions();
    perms.set_readonly(false);
    fs::set_permissions(&existing, perms).unwrap();
    assert_eq!(
        out.code,
        Some(1),
        "stdout={} stderr={}",
        out.stdout,
        out.stderr
    );
    let events = ndjson(&out.stdout);
    let done = done_of(&events);
    assert_eq!(
        (done["done"].as_u64(), done["failed"].as_u64()),
        (Some(0), Some(1))
    );
    assert_eq!(fs::read(&existing).unwrap(), b"old-output");
    assert!(
        leftover_temps(root).is_empty(),
        "{:?}",
        leftover_temps(root)
    );
}

#[test]
fn readonly_inplace_source_is_preserved_and_reported_readably() {
    let td = TempDir::new("ro_inplace");
    let root = td.path();
    let src = root.join("in");
    copy_fixture(
        "fixtures/epubs/ep04_mixed_rules.epub",
        &src.join("book.epub"),
    );
    let book = src.join("book.epub");
    let before = fs::read(&book).unwrap();
    let mut perms = fs::metadata(&book).unwrap().permissions();
    perms.set_readonly(true);
    fs::set_permissions(&book, perms).unwrap();
    let out = run(
        root,
        &[
            "apply",
            "--out-mode",
            "inplace",
            "--yes",
            "--no-ffmpeg",
            "--no-calibre",
            "--json",
            "in",
        ],
    );
    let mut perms = fs::metadata(&book).unwrap().permissions();
    perms.set_readonly(false);
    fs::set_permissions(&book, perms).unwrap();
    assert_eq!(
        out.code,
        Some(1),
        "stdout={} stderr={}",
        out.stdout,
        out.stderr
    );
    let events = ndjson(&out.stdout);
    let done = done_of(&events);
    assert_eq!(
        (done["done"].as_u64(), done["failed"].as_u64()),
        (Some(0), Some(1))
    );
    let errs = err_logs(&events);
    assert!(
        errs.iter()
            .any(|m| m.contains("无法覆盖「book.epub」") && m.contains("只读")),
        "{errs:?}"
    );
    assert!(errs.iter().all(|m| !m.contains('\n')), "{errs:?}");
    assert_eq!(
        fs::read(&book).unwrap(),
        before,
        "read-only source must not change"
    );
    assert_eq!(walk_files(&src), vec!["book.epub".to_owned()]);
    assert!(
        leftover_temps(root).is_empty(),
        "{:?}",
        leftover_temps(root)
    );
}

#[test]
fn chinese_and_deep_paths_work_too_long_output_names_fail_readably() {
    let td = TempDir::new("paths");
    let root = td.path();

    // (a) Chinese + spaces input and output directories.
    copy_fixture(
        "fixtures/epubs/ep04_mixed_rules.epub",
        &root.join("中文 目录（测试）").join("我的 书 卷一.epub"),
    );
    let out = run(
        root,
        &[
            "apply",
            "--out-mode",
            "custom",
            "--out-dir",
            "中文 输出",
            "--no-ffmpeg",
            "--no-calibre",
            "中文 目录（测试）",
        ],
    );
    assert_eq!(
        out.code,
        Some(0),
        "stdout={} stderr={}",
        out.stdout,
        out.stderr
    );
    let produced = root.join("中文 输出").join("我的 书 卷一_1920高.epub");
    assert!(produced.is_file());
    assert!(EpubBook::open(&produced).is_ok());

    // (b) Deep nested path > 260 chars works end to end.
    let mut deep = root.to_path_buf();
    for i in 0..7 {
        deep = deep.join(format!("目录层{i}_{}", "x".repeat(30)));
    }
    assert!(
        deep.to_string_lossy().chars().count() > 260,
        "deep path too short: {}",
        deep.display()
    );
    copy_fixture(
        "fixtures/epubs/ep04_mixed_rules.epub",
        &deep.join("book.epub"),
    );
    let deep_arg = deep.to_str().expect("utf-8 deep path");
    let out = run(root, &["scan", deep_arg]);
    assert_eq!(
        out.code,
        Some(0),
        "stdout={} stderr={}",
        out.stdout,
        out.stderr
    );
    let doc: Value = serde_json::from_str(&out.stdout).expect("scan JSON");
    assert_eq!(
        (doc["count"].as_u64(), doc["failed"].as_u64()),
        (Some(1), Some(0))
    );
    let out = run(
        root,
        &[
            "apply",
            "--out-mode",
            "custom",
            "--out-dir",
            "deep_out",
            "--no-ffmpeg",
            "--no-calibre",
            "--json",
            deep_arg,
        ],
    );
    assert_eq!(
        out.code,
        Some(0),
        "stdout={} stderr={}",
        out.stdout,
        out.stderr
    );
    assert!(root.join("deep_out/book_1920高.epub").is_file());

    // (c) 250-char basename + suffix + ext exceeds the 255-char Windows
    // component limit: a readable *write* failure, no output, no temp file.
    let long_dir = root.join("long_in");
    fs::create_dir_all(&long_dir).unwrap();
    let long_name = format!("{}.epub", "长".repeat(250));
    fs::copy(
        repo_root().join("fixtures/epubs/ep04_mixed_rules.epub"),
        long_dir.join(&long_name),
    )
    .unwrap();
    let out = run(
        root,
        &[
            "apply",
            "--out-mode",
            "custom",
            "--out-dir",
            "long_out",
            "--no-ffmpeg",
            "--no-calibre",
            "--json",
            "long_in",
        ],
    );
    assert_eq!(
        out.code,
        Some(1),
        "stdout={} stderr={}",
        out.stdout,
        out.stderr
    );
    let events = ndjson(&out.stdout);
    let done = done_of(&events);
    assert_eq!(
        (done["done"].as_u64(), done["failed"].as_u64()),
        (Some(0), Some(1))
    );
    let errs = err_logs(&events);
    assert_eq!(errs.len(), 1, "{errs:?}");
    assert!(errs[0].contains("写入失败（"), "{}", errs[0]);
    assert!(!errs[0].contains("读取失败"), "{}", errs[0]);
    assert!(errs[0].contains("mrz_tmp"), "{}", errs[0]);
    assert!(walk_files(&root.join("long_out")).is_empty());
    assert_eq!(
        walk_files(&long_dir).len(),
        1,
        "only the original input may remain"
    );
    assert!(
        leftover_temps(root).is_empty(),
        "{:?}",
        leftover_temps(root)
    );
}

#[test]
fn same_name_outputs_never_corrupt_or_leak_temp_files() {
    let td = TempDir::new("samename");
    let root = td.path();
    copy_fixture(
        "fixtures/epubs/ep04_mixed_rules.epub",
        &root.join("s1/same.epub"),
    );
    copy_fixture(
        "fixtures/epubs/ep04_mixed_rules.epub",
        &root.join("s2/same.epub"),
    );

    // No overwrite: first writes, second sees the existing output -> skipped.
    let out = run(
        root,
        &[
            "apply",
            "--out-mode",
            "custom",
            "--out-dir",
            "shared",
            "--no-ffmpeg",
            "--no-calibre",
            "--json",
            "s1",
            "s2",
        ],
    );
    assert_eq!(
        out.code,
        Some(0),
        "stdout={} stderr={}",
        out.stdout,
        out.stderr
    );
    let events = ndjson(&out.stdout);
    let done = done_of(&events);
    assert_eq!(
        (
            done["done"].as_u64(),
            done["skipped"].as_u64(),
            done["failed"].as_u64()
        ),
        (Some(1), Some(1), Some(0))
    );
    let logs: Vec<String> = events
        .iter()
        .filter(|e| e["type"] == "log")
        .filter_map(|e| e["msg"].as_str().map(str::to_owned))
        .collect();
    assert!(
        logs.iter()
            .any(|m| m.contains("输出已存在，跳过（未勾选覆盖）")),
        "{logs:?}"
    );
    assert_eq!(
        walk_files(&root.join("shared")),
        vec!["same_1920高.epub".to_owned()]
    );
    assert!(EpubBook::open(&root.join("shared/same_1920高.epub")).is_ok());

    // Overwrite: both runs replace the same destination atomically; final file is valid.
    let out = run(
        root,
        &[
            "apply",
            "--out-mode",
            "custom",
            "--out-dir",
            "shared",
            "--overwrite",
            "--no-ffmpeg",
            "--no-calibre",
            "--json",
            "s1",
            "s2",
        ],
    );
    assert_eq!(
        out.code,
        Some(0),
        "stdout={} stderr={}",
        out.stdout,
        out.stderr
    );
    let events = ndjson(&out.stdout);
    let done = done_of(&events);
    assert_eq!(
        (
            done["done"].as_u64(),
            done["skipped"].as_u64(),
            done["failed"].as_u64()
        ),
        (Some(2), Some(0), Some(0))
    );
    let logs: Vec<String> = events
        .iter()
        .filter(|e| e["type"] == "log")
        .filter_map(|e| e["msg"].as_str().map(str::to_owned))
        .collect();
    assert_eq!(
        logs.iter().filter(|m| m.contains("覆盖已有输出")).count(),
        2,
        "{logs:?}"
    );
    assert_eq!(
        walk_files(&root.join("shared")),
        vec!["same_1920高.epub".to_owned()]
    );
    assert!(EpubBook::open(&root.join("shared/same_1920高.epub")).is_ok());
    assert!(
        leftover_temps(root).is_empty(),
        "{:?}",
        leftover_temps(root)
    );
}

#[test]
fn exclusively_locked_input_is_reported_readably() {
    use std::os::windows::fs::OpenOptionsExt;
    let td = TempDir::new("locked_in");
    let root = td.path();
    let input = root.join("in");
    copy_fixture(
        "fixtures/epubs/ep04_mixed_rules.epub",
        &input.join("locked.epub"),
    );
    let locked = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(input.join("locked.epub"))
        .expect("open exclusive lock");

    // scan: readable read failure, exit 1, JSON still complete.
    let out = run(root, &["scan", "--module", "comic", "in"]);
    assert_eq!(
        out.code,
        Some(1),
        "stdout={} stderr={}",
        out.stdout,
        out.stderr
    );
    let doc: Value = serde_json::from_str(&out.stdout).expect("scan JSON");
    assert_eq!(
        (doc["count"].as_u64(), doc["failed"].as_u64()),
        (Some(1), Some(1))
    );
    let err = scan_info(&doc, "locked.epub")["err"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(err.starts_with("读取失败："), "{err}");
    assert!(!err.contains('\n'), "{err}");

    // apply: failed with the same readable message, no output, no temp.
    let out = run(
        root,
        &[
            "apply",
            "--out-mode",
            "custom",
            "--out-dir",
            "out",
            "--no-ffmpeg",
            "--no-calibre",
            "--json",
            "in",
        ],
    );
    assert_eq!(
        out.code,
        Some(1),
        "stdout={} stderr={}",
        out.stdout,
        out.stderr
    );
    let events = ndjson(&out.stdout);
    let done = done_of(&events);
    assert_eq!(
        (done["done"].as_u64(), done["failed"].as_u64()),
        (Some(0), Some(1))
    );
    let errs = err_logs(&events);
    assert!(
        errs.iter()
            .any(|m| m.contains("locked.epub  →  读取失败：")),
        "{errs:?}"
    );
    drop(locked);
    assert!(walk_files(&root.join("out")).is_empty());
    assert!(leftover_temps(root).is_empty());
}

fn icacls(args: &[&str]) -> bool {
    Command::new("icacls")
        .args(args)
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

/// `icacls <dir> /deny ...` guard restoring the ACL on drop.
struct AclGuard {
    path: PathBuf,
    user: String,
}

impl AclGuard {
    fn deny(path: &Path, user: &str, perm: &str) -> Option<Self> {
        let arg = format!("{user}:{perm}");
        if icacls(&[path.to_str()?, "/deny", &arg]) {
            Some(Self {
                path: path.to_path_buf(),
                user: user.to_owned(),
            })
        } else {
            None
        }
    }
    fn restore(&self) {
        if let Some(p) = self.path.to_str() {
            let _ = icacls(&[p, "/remove:d", &self.user]);
        }
    }
}

impl Drop for AclGuard {
    fn drop(&mut self) {
        self.restore();
    }
}

#[test]
fn acl_denied_output_directories_are_reported_readably() {
    let user = match std::env::var("USERNAME") {
        Ok(u) if !u.is_empty() => u,
        _ => {
            eprintln!("SKIP: USERNAME not set");
            return;
        }
    };
    let td = TempDir::new("acl");
    let root = td.path();
    copy_fixture(
        "fixtures/epubs/ep04_mixed_rules.epub",
        &root.join("in/book.epub"),
    );

    // (a) output directory cannot be created inside a write-denied directory.
    let denied = root.join("denied");
    fs::create_dir_all(&denied).unwrap();
    let Some(_deny_guard) = AclGuard::deny(&denied, &user, "(OI)(CI)(W,AD,WD)") else {
        eprintln!("SKIP: icacls deny write failed");
        return;
    };
    let out = run(
        root,
        &[
            "apply",
            "--out-mode",
            "custom",
            "--out-dir",
            "denied/out",
            "--no-ffmpeg",
            "--no-calibre",
            "--json",
            "in",
        ],
    );
    assert_eq!(
        out.code,
        Some(1),
        "stdout={} stderr={}",
        out.stdout,
        out.stderr
    );
    let events = ndjson(&out.stdout);
    let start_err = events
        .iter()
        .find(|e| e["type"] == "start_error")
        .unwrap_or_else(|| panic!("{events:?}"));
    assert_eq!(start_err["error"], "config");
    let msg = start_err["message"].as_str().unwrap();
    assert!(msg.contains("输出目录不可用："), "{msg}");
    assert!(!denied.join("out").exists());

    // (b) existing output directory itself is not writable: start succeeds,
    // each file fails with a readable *write* error, no temp leftover.
    let out = run(
        root,
        &[
            "apply",
            "--out-mode",
            "custom",
            "--out-dir",
            "denied",
            "--no-ffmpeg",
            "--no-calibre",
            "--json",
            "in",
        ],
    );
    assert_eq!(
        out.code,
        Some(1),
        "stdout={} stderr={}",
        out.stdout,
        out.stderr
    );
    let events = ndjson(&out.stdout);
    let done = done_of(&events);
    assert_eq!(
        (done["done"].as_u64(), done["failed"].as_u64()),
        (Some(0), Some(1))
    );
    let errs = err_logs(&events);
    assert!(
        errs.iter()
            .any(|m| m.contains("写入失败（") && m.contains("denied")),
        "{errs:?}"
    );
    assert!(errs.iter().all(|m| !m.contains("读取失败")), "{errs:?}");
    // Restore the ACL before inspecting contents: on CI (elevated runner) reading
    // the write-denied directory can fail with Access Denied, while the deny ACE
    // is active. The no-leftover check still validates the real output directory.
    drop(_deny_guard);
    assert!(walk_files(&denied).is_empty(), "{:?}", walk_files(&denied));

    // Note: a read-denied *input* directory could not be simulated reliably
    // here — the test process environment appears to bypass read ACLs
    // (SeBackupPrivilege-style), so Rust metadata/read_dir still succeed.
    // The collection-warning channel is covered by the missing-path tests and
    // the `file_ops` unit tests; recorded as a known untested scenario in
    // reports/robustness-node26.md.
    assert!(
        leftover_temps(root).is_empty(),
        "{:?}",
        leftover_temps(root)
    );
}
