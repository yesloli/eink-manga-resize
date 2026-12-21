//! Nodes 19–20: calibration test-page EPUB + screenshot analysis parity.
//!
//! Baseline: `tools/oracle/baselines/calibration.json`
//! (`export_calibration.py`); fixtures under `fixtures/calib/` (deterministic
//! synthetic screenshots), plus `fixtures/images/bad_text_named.jpg` for the
//! unreadable-image branch. Everything here is default-fast (no external
//! corpus, no window).

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs::{self, File};
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use image::GenericImageView as _;
use mrz_core::calib_page::{build_test_epub, guide, preview, BLOCK_H, BLOCK_W, TEST_EPUB_NAME};
use mrz_core::calib_shot::{analyze_shot, ShotResult, DARK_THRESHOLD, MIN_RUN_RATIO};
use mrz_core::novel_rewrite::xml_ok;
use mrz_core::zip_epub::EpubBook;
use sha2::{Digest, Sha256};
use zip::ZipArchive;

const BASELINE: &str = include_str!("../../../tools/oracle/baselines/calibration.json");

static COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let p =
            std::env::temp_dir().join(format!("mrz_calib_{}_{}_{}", std::process::id(), tag, n));
        let _ = fs::remove_dir_all(&p);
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

fn baseline() -> serde_json::Value {
    serde_json::from_str(BASELINE).expect("parse calibration baseline")
}

fn sha256_hex(data: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(data);
    let digest = h.finalize();
    let mut s = String::with_capacity(64);
    for b in digest.iter() {
        let _ = write!(s, "{b:02x}");
    }
    s
}

#[test]
fn constants_guide_and_previews_match_python_baseline() {
    let base = baseline();
    let c = &base["constants"];
    assert_eq!(TEST_EPUB_NAME, c["TEST_EPUB_NAME"].as_str().unwrap());
    assert_eq!(BLOCK_W as u64, c["BLOCK_W"].as_u64().unwrap());
    assert_eq!(BLOCK_H as u64, c["BLOCK_H"].as_u64().unwrap());
    assert_eq!(DARK_THRESHOLD as u64, c["DARK_THRESHOLD"].as_u64().unwrap());
    assert!((MIN_RUN_RATIO - c["MIN_RUN_RATIO"].as_f64().unwrap()).abs() < 1e-15);
    assert_eq!(guide(), c["GUIDE"].as_str().unwrap());

    let previews = base["previews"].as_array().expect("previews");
    assert_eq!(previews.len(), 5);
    for case in previews {
        let sw = case["screen_w"].as_i64().unwrap();
        let sh = case["screen_h"].as_i64().unwrap();
        let cw = case["column_w"].as_i64().unwrap();
        let got = preview(sw, sh, cw);
        assert_eq!(got.screen_w as i64, sw);
        assert_eq!(got.screen_h as i64, sh);
        assert_eq!(got.column_w as i64, cw);
        assert_eq!(got.block_w as i64, cw);
        assert!(
            (got.column_ratio - case["column_ratio"].as_f64().unwrap()).abs() < 1e-15,
            "column_ratio for {case}"
        );
        assert!(
            (got.block_h - case["block_h"].as_f64().unwrap()).abs() < 1e-12,
            "block_h for {case}"
        );
        // 2:1 block keeps its aspect ratio for every screen/column pair.
        assert!((got.block_w as f64 / got.block_h - 2.0).abs() < 1e-12);
    }
}

#[test]
fn test_page_epub_structure_and_text_match_python_baseline() {
    let base = baseline();
    let spec = &base["test_epub"];
    let td = TempDir::new("epub");
    let dst = td.path().join(TEST_EPUB_NAME);
    let res = build_test_epub(&dst);
    assert!(res.ok, "build_test_epub failed: {}", res.msg);
    assert_eq!(res.msg, "已生成标定测试页");
    assert_eq!(res.path, dst.to_string_lossy());
    let bytes = fs::read(&dst).expect("read generated epub");
    let want_kb: f64 = format!("{:.1}", bytes.len() as f64 / 1024.0)
        .parse()
        .unwrap();
    assert!((res.size_kb - want_kb).abs() < 1e-9);

    // No temp siblings left beside the output.
    let siblings: Vec<String> = fs::read_dir(td.path())
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n != TEST_EPUB_NAME)
        .collect();
    assert!(siblings.is_empty(), "unexpected leftovers: {siblings:?}");

    let mut archive = ZipArchive::new(File::open(&dst).unwrap()).unwrap();
    let mut names: Vec<String> = (0..archive.len())
        .map(|i| archive.by_index(i).unwrap().name().unwrap().into_owned())
        .collect();
    names.sort();
    let want_entries: Vec<String> = spec["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_owned())
        .collect();
    assert_eq!(names, want_entries, "entry set/order (sorted) mismatch");
    // mimetype first in archive order & STORED (EPUB spec requirement).
    {
        let first = archive.by_index(0).unwrap();
        assert_eq!(first.name().unwrap(), "mimetype");
        assert_eq!(first.compression(), zip::CompressionMethod::Stored);
    }
    let mimetype = {
        let mut e = archive.by_name("mimetype").unwrap();
        let mut s = String::new();
        e.read_to_string(&mut s).unwrap();
        s
    };
    assert_eq!(mimetype, spec["mimetype"]["content"].as_str().unwrap());

    // Exact text entry hashes (templates byte-identical to Python).
    let want_text = spec["text_sha256"].as_object().unwrap();
    let mut got_text = BTreeMap::new();
    for n in want_text.keys() {
        let mut e = archive.by_name(n).unwrap();
        let mut data = Vec::new();
        e.read_to_end(&mut data).unwrap();
        if n.ends_with(".xhtml") || n.ends_with(".html") {
            let text = std::str::from_utf8(&data).unwrap();
            assert!(xml_ok(text), "generated {n} must parse as XML");
        }
        got_text.insert(n.clone(), sha256_hex(&data));
    }
    for (n, h) in want_text {
        assert_eq!(
            got_text.get(n).map(String::as_str),
            h.as_str(),
            "text sha256 mismatch for {n}"
        );
    }

    // block.png: 4000x2000 8-bit grayscale, all black.
    let block = {
        let mut e = archive.by_name("OEBPS/block.png").unwrap();
        let mut data = Vec::new();
        e.read_to_end(&mut data).unwrap();
        data
    };
    let img = image::load_from_memory(&block).expect("decode block.png");
    assert_eq!(img.dimensions(), (BLOCK_W, BLOCK_H));
    assert_eq!(img.color(), image::ColorType::L8);
    assert!(
        img.to_luma8().iter().all(|&v| v == 0),
        "block.png must be pure black"
    );
    let spec_block = &spec["block_png"];
    assert_eq!(BLOCK_W as u64, spec_block["width"].as_u64().unwrap());
    assert_eq!(BLOCK_H as u64, spec_block["height"].as_u64().unwrap());
    assert_eq!(spec_block["all_zero"].as_bool(), Some(true));

    // Opens through the EPUB reader path and parses its OPF.
    let mut book = EpubBook::open(&dst).expect("EpubBook::open");
    assert_eq!(book.rootfile_path().expect("rootfile"), "OEBPS/content.opf");
    let opf = book.opf().expect("parse OPF");
    assert!(opf.items.iter().any(|i| i.href == "page.xhtml"));
    assert!(opf.items.iter().any(|i| i.href == "block.png"));
}

#[test]
fn test_page_epub_overwrites_and_reports_failures_like_python() {
    let td = TempDir::new("overwrite");
    let dst = td.path().join("out.epub");
    fs::write(&dst, b"stale bytes").unwrap();
    let res = build_test_epub(&dst);
    assert!(res.ok, "{}", res.msg);
    let book = EpubBook::open(&dst).expect("overwritten file is a valid EPUB");
    assert!(book
        .entry_names()
        .expect("names")
        .contains(&"mimetype".to_owned()));
    assert!(book
        .entry_names()
        .unwrap()
        .contains(&"OEBPS/page.xhtml".to_owned()));

    // Destination in a missing directory -> readable failure, no file/temp.
    let missing = td.path().join("no_such_dir").join("x.epub");
    let fail = build_test_epub(&missing);
    assert!(!fail.ok);
    assert_eq!(fail.path, missing.to_string_lossy());
    assert_eq!(fail.size_kb, 0.0);
    assert!(fail.msg.starts_with("生成失败："), "msg={:?}", fail.msg);
    assert!(!missing.exists());
    let leftovers: Vec<String> = fs::read_dir(td.path())
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.contains("tmp"))
        .collect();
    assert!(leftovers.is_empty(), "temp leftovers: {leftovers:?}");
}

fn expected_opt_u32(v: &serde_json::Value) -> Option<u32> {
    v.as_u64().map(|x| x as u32)
}

fn expected_block(v: &serde_json::Value) -> Option<(u32, u32)> {
    v.as_array()
        .map(|a| (a[0].as_u64().unwrap() as u32, a[1].as_u64().unwrap() as u32))
}

fn compare_shot(got: &ShotResult, exp: &serde_json::Value, label: &str) -> Vec<String> {
    let mut diffs = Vec::new();
    if got.ok != exp["ok"].as_bool().unwrap_or(false) {
        diffs.push(format!("{label}: ok got {}, want {}", got.ok, exp["ok"]));
    }
    if got.reason != exp["reason"].as_str().unwrap_or("") {
        diffs.push(format!(
            "{label}: reason got {:?}, want {:?}",
            got.reason,
            exp["reason"].as_str().unwrap_or("")
        ));
    }
    if got.warn != exp["warn"].as_str().unwrap_or("") {
        diffs.push(format!(
            "{label}: warn got {:?}, want {:?}",
            got.warn,
            exp["warn"].as_str().unwrap_or("")
        ));
    }
    let want_screen = exp["screen"]
        .as_array()
        .map(|a| (a[0].as_u64().unwrap() as u32, a[1].as_u64().unwrap() as u32));
    if got.screen != want_screen {
        diffs.push(format!(
            "{label}: screen got {:?}, want {want_screen:?}",
            got.screen
        ));
    }
    if got.column != expected_opt_u32(&exp["column"]) {
        diffs.push(format!(
            "{label}: column got {:?}, want {:?}",
            got.column, exp["column"]
        ));
    }
    match (got.ratio, exp["ratio"].as_f64()) {
        (Some(a), Some(b)) if (a - b).abs() < 1e-12 => {}
        (None, None) => {}
        (a, b) => diffs.push(format!("{label}: ratio got {a:?}, want {b:?}")),
    }
    if got.margin_l != expected_opt_u32(&exp["margin_l"]) {
        diffs.push(format!(
            "{label}: margin_l got {:?}, want {:?}",
            got.margin_l, exp["margin_l"]
        ));
    }
    if got.margin_r != expected_opt_u32(&exp["margin_r"]) {
        diffs.push(format!(
            "{label}: margin_r got {:?}, want {:?}",
            got.margin_r, exp["margin_r"]
        ));
    }
    if got.block != expected_block(&exp["block"]) {
        diffs.push(format!(
            "{label}: block got {:?}, want {:?}",
            got.block, exp["block"]
        ));
    }
    let want_rows = exp["rows"].as_u64().map(|x| x as usize);
    if got.rows != want_rows {
        diffs.push(format!(
            "{label}: rows got {:?}, want {want_rows:?}",
            got.rows
        ));
    }
    diffs
}

#[test]
fn analyze_shot_fixtures_match_python_baseline() {
    let base = baseline();
    let root = repo_root();
    let shots = base["shots"].as_object().expect("shots");
    assert!(shots.len() >= 16, "expected >=16 shot fixtures");
    let mut diffs = Vec::new();
    for (name, exp) in shots {
        let path = root.join("fixtures/calib").join(name);
        assert!(path.is_file(), "missing calibration fixture {name}");
        let got = analyze_shot(&path);
        diffs.extend(compare_shot(&got, exp, name));
    }
    assert!(
        diffs.is_empty(),
        "{} calibration shot mismatches:\n{}",
        diffs.len(),
        diffs.join("\n")
    );
}

#[test]
fn analyze_shot_unreadable_images_report_readable_error() {
    let root = repo_root();
    let bad = root.join("fixtures/images/bad_text_named.jpg");
    let r = analyze_shot(&bad);
    assert!(!r.ok);
    assert!(
        r.reason.starts_with("图片打不开："),
        "reason={:?}",
        r.reason
    );
    assert!(r.screen.is_none());
    assert!(r.column.is_none());
    assert!(r.warn.is_empty());

    let td = TempDir::new("missing");
    let missing = td.path().join("nope.png");
    let r2 = analyze_shot(&missing);
    assert!(!r2.ok);
    assert!(
        r2.reason.starts_with("图片打不开："),
        "reason={:?}",
        r2.reason
    );
    assert!(r2.screen.is_none());

    let trunc = root.join("fixtures/images/bad_truncated_png.png");
    if trunc.is_file() {
        let r3 = analyze_shot(&trunc);
        assert!(!r3.ok);
        assert!(r3.reason.starts_with("图片打不开："));
        assert!(r3.screen.is_none());
    }
}
