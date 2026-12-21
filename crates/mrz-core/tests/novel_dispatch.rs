//! Node 21: `novel_process::process_novel` / `process_kf8_novel` dispatch.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use mrz_core::comic::Options;
use mrz_core::env_tools;
use mrz_core::novel::NovelTarget;
use mrz_core::novel_process::{process_epub_novel, process_kf8_novel_with_calibre, process_novel};
use serde_json::Value;

const KF8_BASELINE: &str = include_str!("../../../tools/oracle/baselines/novel_kf8.json");

static COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);
impl TempDir {
    fn new(tag: &str) -> Self {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let p =
            std::env::temp_dir().join(format!("mrz_node21d_{}_{}_{}", std::process::id(), tag, n));
        let _ = fs::remove_dir_all(&p);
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

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
}

fn target() -> NovelTarget {
    NovelTarget::new(1440, 1920, 1300, true, 1)
}

fn options() -> Options {
    let mut o = Options::new("spline", 2);
    o.workers = 2;
    o.ffmpeg = None;
    o.calibre = None;
    o
}

#[test]
fn unsupported_extension_message_matches_python() {
    let td = TempDir::new("unsupported");
    let dst = td.path().join("out.txt");
    let res = process_novel(
        Path::new("D:/x/book.txt"),
        &dst,
        &target(),
        &options(),
        |_| {},
    );
    assert!(!res.ok);
    assert_eq!(res.msg, "轻小说模式只处理 EPUB / MOBI / AZW3");
}

#[test]
fn process_novel_epub_dispatches_to_epub_pipeline() {
    let td = TempDir::new("epub");
    let src = repo_root().join("fixtures/epubs/ep01_basic_novel.epub");
    let dst_a = td.path().join("a.epub");
    let dst_b = td.path().join("b.epub");
    let target = target();
    let opts = options();
    let mut logs_a = Vec::new();
    let ra = process_novel(&src, &dst_a, &target, &opts, |m| logs_a.push(m.to_owned()));
    let mut logs_b = Vec::new();
    let rb = process_epub_novel(&src, &dst_b, &target, &opts, |m| logs_b.push(m.to_owned()));
    assert_eq!(
        (ra.ok, ra.done, ra.skipped, &ra.msg),
        (rb.ok, rb.done, rb.skipped, &rb.msg)
    );
    assert_eq!(logs_a, logs_b);
    assert_eq!(
        fs::read(&dst_a).ok().map(|b| b.len()),
        fs::read(&dst_b).ok().map(|b| b.len())
    );
    // Not byte-compared here (zip metadata deterministic in our packer, but the
    // canonical output parity is covered by novel_rewrite / corpus tests).
    let entries_a = mrz_core::zip_epub::read_entry_names(&dst_a).unwrap();
    let entries_b = mrz_core::zip_epub::read_entry_names(&dst_b).unwrap();
    assert_eq!(entries_a, entries_b);
}

#[test]
fn kf8_novel_missing_calibre_message() {
    let td = TempDir::new("kf8missing");
    let src = repo_root().join("fixtures/kf8/sample.mobi");
    let dst = td.path().join("out.mobi");
    let mut log_calls = 0usize;
    let res = process_kf8_novel_with_calibre(&src, &dst, &target(), &options(), None, &mut |_| {
        log_calls += 1
    });
    assert!(!res.ok);
    assert_eq!(res.msg, "需要 Calibre 才能处理该格式");
    assert_eq!(log_calls, 0);
    assert!(!dst.exists());
}

#[test]
fn kf8_novel_roundtrip_matches_python_baseline() {
    let Some(calibre) = env_tools::find_calibre(None) else {
        println!("SKIP: Calibre not found");
        return;
    };
    let baseline: Value = serde_json::from_str(KF8_BASELINE).expect("baseline JSON");
    let td = TempDir::new("kf8");
    let src = td.path().join("sample.mobi");
    fs::copy(repo_root().join("fixtures/kf8/sample.mobi"), &src).unwrap();
    let dst = td.path().join("out.mobi");
    let mut opts = options();
    opts.calibre = Some(calibre);
    let mut logs: Vec<String> = Vec::new();
    let res = process_novel(&src, &dst, &target(), &opts, |m| logs.push(m.to_owned()));
    let exp = &baseline["result"];
    assert_eq!(res.ok, exp["ok"].as_bool().unwrap());
    assert_eq!(res.msg, exp["msg"].as_str().unwrap());
    assert_eq!(res.done, exp["done"].as_u64().unwrap() as usize);
    assert_eq!(res.skipped, exp["skipped"].as_u64().unwrap() as usize);
    let exp_logs: Vec<String> = exp["logs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_owned())
        .collect();
    assert_eq!(logs, exp_logs);
    assert!(res.ok, "roundtrip failed: {}", res.msg);
    let data = fs::read(&dst).unwrap();
    assert!(!data.is_empty());
    assert!(data.starts_with(b"BOOK") || data.get(60..68) == Some(b"BOOKMOBI".as_slice()));
    let leftovers: Vec<String> = fs::read_dir(td.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| n.contains("mrz_tmp"))
        .collect();
    assert!(leftovers.is_empty(), "temp leftovers: {leftovers:?}");
}
