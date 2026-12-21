//! Node 26: robustness tests at the core boundary.
//!
//! Covers corrupted archives / images, path-traversal entries, output commit
//! failures (read-only or directory destinations), and collection warnings
//! surfaced through `TaskEngine::add_paths`. All temp dirs live under `%TEMP%`
//! (`mrz_n26core_*`) and are removed on drop.

// Tests restore temporary read-only fixtures with `Permissions::set_readonly(false)`;
// that is the portable Windows API we want here.
#![allow(clippy::permissions_set_readonly_false)]

use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use mrz_core::comic::{Options, Target};
use mrz_core::comic_scan;
use mrz_core::epub_process::process_epub;
use mrz_core::error::{ErrorKind, MrzError};
use mrz_core::novel::NovelTarget;
use mrz_core::novel_process::process_epub_novel;
use mrz_core::novel_scan;
use mrz_core::task_engine::{EngineConfig, Event, TaskEngine};
use mrz_core::zip_epub::{self, ArchiveError};
use mrz_core::zip_process::process_zip;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

static COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let p =
            std::env::temp_dir().join(format!("mrz_n26core_{}_{}_{}", std::process::id(), tag, n));
        fs::create_dir_all(&p).expect("create temp dir");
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

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
}

fn write_zip(path: &Path, entries: &[(&str, &[u8])]) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create zip parent");
    }
    let f = fs::File::create(path).expect("create zip");
    let mut w = ZipWriter::new(f);
    let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    for (name, data) in entries {
        w.start_file(*name, stored).expect("start entry");
        w.write_all(data).expect("write entry");
    }
    w.finish().expect("finish zip");
}

/// All file names under `root` (relative, `/`-separated), temp files included.
fn walk(root: &Path) -> Vec<String> {
    fn rec(dir: &Path, base: &Path, out: &mut Vec<String>) {
        let mut entries: Vec<_> = fs::read_dir(dir)
            .expect("read dir")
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

fn assert_no_temp(root: &Path) {
    let leftovers: Vec<String> = walk(root)
        .into_iter()
        .filter(|n| n.contains("mrz_tmp") || n.ends_with(".tmp"))
        .collect();
    assert!(
        leftovers.is_empty(),
        "temp leftovers under {}: {leftovers:?}",
        root.display()
    );
}

fn is_one_line(msg: &str) -> bool {
    !msg.is_empty() && !msg.contains('\n') && !msg.contains('\r')
}

#[test]
fn corrupt_epub_and_zip_inputs_fail_readably_without_outputs_or_temp_leftovers() {
    let td = TempDir::new("corrupt");
    let root = td.path();
    let target = Target::new(1440, 1920);
    let opts = Options::new("spline", 2);
    let novel_target = NovelTarget::new(1440, 1920, 1300, true, 1);

    fs::write(root.join("zero.epub"), b"").unwrap();
    fs::write(root.join("junk.epub"), b"not a zip").unwrap();
    let good = fs::read(repo_root().join("fixtures/epubs/ep04_mixed_rules.epub")).unwrap();
    fs::write(root.join("trunc.epub"), &good[..good.len() / 3]).unwrap();

    for name in ["zero.epub", "junk.epub", "trunc.epub"] {
        let path = root.join(name);

        let info = comic_scan::scan(&path, Some(&target));
        assert_eq!(info.verdict, "读取失败", "{name}");
        assert_eq!(info.err, "File is not a zip file", "{name}");

        let ninfo = novel_scan::scan_novel(&path, &novel_target);
        assert!(
            ninfo.err.starts_with("读取失败："),
            "{name}: novel err={:?}",
            ninfo.err
        );
        assert!(is_one_line(&ninfo.err), "{name}: {:?}", ninfo.err);

        let dst = root.join(format!("comic_out_{name}.epub"));
        let mut logs = Vec::new();
        let res = process_epub(&path, &dst, &target, &opts, |m| logs.push(m.to_owned()));
        assert!(!res.ok, "{name}: corrupt comic input must fail");
        assert!(is_one_line(&res.msg), "{name}: msg={:?}", res.msg);
        assert!(!dst.exists(), "{name}: failure must not write an output");

        let ndst = root.join(format!("novel_out_{name}.epub"));
        let nres = process_epub_novel(&path, &ndst, &novel_target, &opts, |_| {});
        assert!(!nres.ok, "{name}: corrupt novel input must fail");
        assert!(is_one_line(&nres.msg), "{name}: msg={:?}", nres.msg);
        assert_eq!(nres.msg, "处理失败：File is not a zip file", "{name}");
        assert!(
            !ndst.exists(),
            "{name}: failure must not write a novel output"
        );
    }
    assert_no_temp(root);
}

#[test]
fn traversal_zip_entries_are_rejected_and_never_escape() {
    let td = TempDir::new("traversal");
    let root = td.path();
    let png = fs::read(repo_root().join("fixtures/images/sample_png_640x480.png")).unwrap();
    let cbz = root.join("evil.cbz");
    write_zip(&cbz, &[("ok.png", &png), ("../escaped.png", &png)]);

    let target = Target::new(1440, 1920);
    let opts = Options::new("spline", 2);
    let dst = root.join("out").join("evil_1920高.cbz");
    let res = process_zip(&cbz, &dst, &target, &opts, |_| {});
    assert!(!res.ok);
    assert!(is_one_line(&res.msg), "{:?}", res.msg);
    assert!(res.msg.contains("压缩包条目路径不安全"), "{}", res.msg);
    assert!(res.msg.contains("escaped.png"), "{}", res.msg);
    assert!(!dst.exists());
    assert!(
        !root.join("escaped.png").exists(),
        "entry escaped to the parent directory"
    );
    assert!(walk(&root.join("out")).is_empty());

    let dest = root.join("work");
    let err = zip_epub::extract_all_keep_junk(&cbz, &dest).unwrap_err();
    assert!(matches!(err, ArchiveError::UnsafeEntry(_)), "{err}");
    assert!(err.to_string().contains("路径不安全"));
    let mrz: MrzError = err.into();
    assert_eq!(mrz.kind(), ErrorKind::Archive);
    assert_eq!(mrz.kind().code(), "archive");
    assert_no_temp(root);
    let _ = fs::remove_dir_all(&dest);
}

#[test]
fn epub_without_images_or_with_broken_image_is_handled_without_panic() {
    let td = TempDir::new("imgs");
    let root = td.path();
    let target = Target::new(1440, 1920);
    let opts = Options::new("spline", 2);
    let container = br#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#;
    let opf = br#"<?xml version="1.0" encoding="utf-8"?><package xmlns="http://www.idpf.org/2007/opf" version="2.0"><metadata/><manifest><item id="p1" href="Text/p1.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="p1"/></spine></package>"#;
    let page = b"<html xmlns=\"http://www.w3.org/1999/xhtml\"><body><p>\xe6\xb5\x8b\xe8\xaf\x95</p></body></html>";

    // (a) No image entries at all.
    let noimg = root.join("noimg.epub");
    write_zip(
        &noimg,
        &[
            ("mimetype", b"application/epub+zip"),
            ("META-INF/container.xml", container),
            ("OEBPS/content.opf", opf),
            ("OEBPS/Text/p1.xhtml", page),
        ],
    );
    let info = comic_scan::scan(&noimg, Some(&target));
    assert_eq!(info.err, "包内没有图片");
    assert_eq!(info.verdict, "读取失败");
    let dst = root.join("noimg_1920高.epub");
    let res = process_epub(&noimg, &dst, &target, &opts, |_| {});
    assert!(!res.ok);
    assert_eq!(res.msg, "包内没有图片");
    assert!(!dst.exists());
    let ninfo = novel_scan::scan_novel(&noimg, &NovelTarget::new(1440, 1920, 1300, true, 1));
    assert!(
        ninfo.err.is_empty() || is_one_line(&ninfo.err),
        "{:?}",
        ninfo.err
    );

    // (b) Image entry with garbage bytes: scan reports no usable image; the
    // processor skips it (done 0, skipped 1) and still writes a valid archive —
    // never panics and never leaves temp files.
    let broken = root.join("broken.epub");
    write_zip(
        &broken,
        &[
            ("mimetype", b"application/epub+zip"),
            ("META-INF/container.xml", container),
            ("OEBPS/content.opf", opf),
            ("OEBPS/Text/p1.xhtml", page),
            ("OEBPS/Images/broken.png", b"this is not a png"),
        ],
    );
    let info = comic_scan::scan(&broken, Some(&target));
    assert_eq!(info.err, "包内没有图片");
    let dst2 = root.join("broken_1920高.epub");
    let res = process_epub(&broken, &dst2, &target, &opts, |_| {});
    assert!(is_one_line(&res.msg), "{:?}", res.msg);
    if res.ok {
        assert_eq!((res.done, res.skipped), (0, 1));
        assert!(dst2.is_file());
        assert!(zip_epub::read_entry_names(&dst2).is_ok());
    } else {
        assert!(!dst2.exists());
    }
    assert_no_temp(root);
}

#[test]
fn locked_or_readonly_destination_keeps_original_and_removes_temp() {
    let td = TempDir::new("commit");
    let root = td.path();
    let target = Target::new(1440, 1920);
    let opts = Options::new("spline", 2);
    let src = root.join("book.epub");
    fs::copy(
        repo_root().join("fixtures/epubs/ep01_basic_novel.epub"),
        &src,
    )
    .unwrap();

    // Destination is an existing directory -> rename fails, temp removed.
    let dst_dir = root.join("dir_dst.epub");
    fs::create_dir_all(&dst_dir).unwrap();
    let res = process_epub(&src, &dst_dir, &target, &opts, |_| {});
    assert!(!res.ok);
    assert!(is_one_line(&res.msg), "{:?}", res.msg);
    assert!(res.msg.contains("无法覆盖「dir_dst.epub」"), "{}", res.msg);
    assert!(res.msg.contains("只读"), "{}", res.msg);
    assert!(dst_dir.is_dir());
    assert!(walk(&dst_dir).is_empty());
    assert_no_temp(root);

    // Destination is a read-only file -> replacement fails, old bytes stay.
    let ro = root.join("ro.epub");
    fs::write(&ro, b"old").unwrap();
    let mut perms = fs::metadata(&ro).unwrap().permissions();
    perms.set_readonly(true);
    fs::set_permissions(&ro, perms).unwrap();
    let res = process_epub(&src, &ro, &target, &opts, |_| {});
    let mut perms = fs::metadata(&ro).unwrap().permissions();
    perms.set_readonly(false);
    fs::set_permissions(&ro, perms).unwrap();
    assert!(!res.ok);
    assert!(is_one_line(&res.msg), "{:?}", res.msg);
    assert!(res.msg.contains("无法覆盖「ro.epub」"), "{}", res.msg);
    assert_eq!(
        fs::read(&ro).unwrap(),
        b"old",
        "read-only destination must not be half-written"
    );
    assert_no_temp(root);
}

#[test]
fn collection_warnings_reach_engine_results_events_and_serialization() {
    let td = TempDir::new("warnings");
    let root = td.path();
    let src = root.join("in");
    fs::create_dir_all(&src).unwrap();
    fs::copy(
        repo_root().join("fixtures/epubs/ep04_mixed_rules.epub"),
        src.join("book.epub"),
    )
    .unwrap();
    let missing = root.join("missing_dir");
    let empty = root.join("empty_dir");
    fs::create_dir_all(&empty).unwrap();

    let mut engine = TaskEngine::new(EngineConfig::comic(Target::new(1440, 1920)));
    let add = engine.add_paths(&[src.clone(), missing.clone(), empty.clone()]);
    assert!(add.ok);
    assert_eq!(add.added, 1);
    assert_eq!(
        add.warnings,
        vec![format!("路径不存在：{}", missing.display())]
    );
    engine.wait_until_idle();
    let events = engine.drain_events();
    let warn_logs: Vec<&str> = events
        .iter()
        .filter_map(|e| match e {
            Event::Log { msg, level } if level == "warn" => Some(msg.as_str()),
            _ => None,
        })
        .collect();
    assert!(
        warn_logs.contains(&format!("路径不存在：{}", missing.display()).as_str()),
        "{warn_logs:?}"
    );

    // Clean collection: warnings omitted from the Studio-shaped JSON.
    let mut clean = TaskEngine::new(EngineConfig::comic(Target::new(1440, 1920)));
    let add_clean = clean.add_paths(std::slice::from_ref(&empty));
    assert!(add_clean.warnings.is_empty());
    let value = serde_json::to_value(&add_clean).unwrap();
    assert!(value.get("warnings").is_none(), "{value}");
    let value = serde_json::to_value(&add).unwrap();
    assert_eq!(value["warnings"].as_array().unwrap().len(), 1, "{value}");

    // `--no-subdirs` hint is surfaced as a warning and as `hint`.
    let only_sub = root.join("only_sub");
    fs::create_dir_all(only_sub.join("inner")).unwrap();
    fs::copy(
        repo_root().join("fixtures/epubs/ep10_comic_point.epub"),
        only_sub.join("inner/book.epub"),
    )
    .unwrap();
    let mut cfg = EngineConfig::comic(Target::new(1440, 1920));
    cfg.scan_subdirs = false;
    let mut eng = TaskEngine::new(cfg);
    let add = eng.add_paths(std::slice::from_ref(&only_sub));
    assert!(add.ok);
    assert_eq!(add.added, 0);
    assert_eq!(add.warnings.len(), 1, "{:?}", add.warnings);
    assert!(add.warnings[0].contains("子目录"), "{:?}", add.warnings);
    assert!(add.hint.is_some());
}
