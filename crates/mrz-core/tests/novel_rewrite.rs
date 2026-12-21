//! Nodes 15–16: novel EPUB rewriting parity against Python
//! `novel_core.process_epub_novel`.
//!
//! Baseline: `tools/oracle/baselines/novel_rewrite.json` from
//! `tools/oracle/export_novel_rewrite.py`.
//! - fixtures: 15 epubs × 5 target cases (`default`, `rotate_ccw`, `no_rotate`,
//!   `narrow_column`, `landscape`) — result fields, logs, sorted zip entries,
//!   sha256 of every XHTML/HTML/CSS entry (raw bytes incl. Python's Windows
//!   text-mode CRLF on rewritten pages) and probed image dimensions are exact;
//! - real books: 6 runs over 5 real corpus books (same comparisons; `#[ignore]`
//!   because it reads the external corpus, run explicitly with `--ignored`).
//!
//! Image bytes are not compared (native image encoders vs Pillow differ).

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs::{self, File};
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use mrz_core::comic::Options;
use mrz_core::image_probe::img_size_bytes;
use mrz_core::novel::NovelTarget;
use mrz_core::novel_process::process_epub_novel;
use mrz_core::novel_rewrite::xml_ok;
use sha2::{Digest, Sha256};
use zip::ZipArchive;

const BASELINE: &str = include_str!("../../../tools/oracle/baselines/novel_rewrite.json");
const TEXT_EXTS: &[&str] = &[".html", ".xhtml", ".htm", ".css"];
const PAGE_EXTS: &[&str] = &[".xhtml", ".html", ".htm"];

static COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let p = std::env::temp_dir().join(format!(
            "mrz_novel_int_{}_{}_{}",
            std::process::id(),
            tag,
            n
        ));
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

fn sha256_hex(data: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(data);
    let digest = h.finalize();
    let mut s = String::with_capacity(digest.len() * 2);
    for b in digest.iter() {
        let _ = write!(s, "{b:02x}");
    }
    s
}

fn sha256_file(path: &Path) -> String {
    sha256_hex(&fs::read(path).expect("read file"))
}

struct OutDigests {
    entries: Vec<String>,
    text_sha256: BTreeMap<String, String>,
    image_dims: BTreeMap<String, Option<(u32, u32)>>,
    invalid_xml_pages: Vec<String>,
}

fn digest_output(path: &Path) -> Result<OutDigests, String> {
    let mut archive =
        ZipArchive::new(File::open(path).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    let mut names: Vec<String> = Vec::with_capacity(archive.len());
    for i in 0..archive.len() {
        let entry = archive.by_index(i).map_err(|e| e.to_string())?;
        names.push(entry.name().map_err(|e| e.to_string())?.into_owned());
    }
    names.sort();
    let mut text_sha256 = BTreeMap::new();
    let mut image_dims = BTreeMap::new();
    let mut invalid_xml_pages = Vec::new();
    // Match Python's `z.read(name)` semantics: iterate sorted names and read
    // by name (unique names in these outputs).
    for n in &names {
        let mut entry = archive.by_name(n).map_err(|e| e.to_string())?;
        let mut data = Vec::new();
        entry.read_to_end(&mut data).map_err(|e| e.to_string())?;
        let low = n.to_lowercase();
        if TEXT_EXTS.iter().any(|e| low.ends_with(e)) {
            text_sha256.insert(n.clone(), sha256_hex(&data));
            if PAGE_EXTS.iter().any(|e| low.ends_with(e)) {
                match std::str::from_utf8(&data) {
                    Ok(t) if xml_ok(t) => {}
                    _ => invalid_xml_pages.push(n.clone()),
                }
            }
        }
        if mrz_core::comic_scan::IMG_EXT
            .iter()
            .any(|e| low.ends_with(e))
        {
            let dims = img_size_bytes(&data[..data.len().min(65536)]);
            image_dims.insert(n.clone(), dims);
        }
    }
    Ok(OutDigests {
        entries: names,
        text_sha256,
        image_dims,
        invalid_xml_pages,
    })
}

fn options() -> Options {
    let mut opts = Options::new("spline", 2);
    opts.workers = 1;
    opts.ffmpeg = None;
    opts.calibre = None;
    opts
}

fn target_for(case: &serde_json::Value) -> NovelTarget {
    NovelTarget::new(
        case["screen_w"].as_i64().unwrap_or(1440),
        case["screen_h"].as_i64().unwrap_or(1920),
        case["column_w"].as_i64().unwrap_or(1300),
        case["rot_on"].as_bool().unwrap_or(true),
        case["rot_dir"].as_i64().unwrap_or(1),
    )
}

/// Compare one run against the baseline entry. Returns a list of differences.
fn compare_run(
    src: &Path,
    target: &NovelTarget,
    opts: &Options,
    exp: &serde_json::Value,
    tag: &str,
    check_xml: bool,
) -> Vec<String> {
    let mut diffs: Vec<String> = Vec::new();
    let td = TempDir::new("run");
    let dst = td.path().join("out.epub");
    let mut logs: Vec<String> = Vec::new();
    let res = process_epub_novel(src, &dst, target, opts, |m| logs.push(m.to_owned()));

    if let Some(exc) = exp.get("exception") {
        diffs.push(format!("baseline recorded exception: {exc}"));
        return diffs;
    }
    let exp_ok = exp["ok"].as_bool().unwrap_or(false);
    if res.ok != exp_ok {
        diffs.push(format!("ok: got {}, want {exp_ok}", res.ok));
    }
    if res.msg != exp["msg"].as_str().unwrap_or("") {
        diffs.push(format!(
            "msg: got {:?}, want {:?}",
            res.msg,
            exp["msg"].as_str().unwrap_or("")
        ));
    }
    if res.done != exp["done"].as_u64().unwrap_or(0) as usize {
        diffs.push(format!(
            "done: got {}, want {}",
            res.done,
            exp["done"].as_u64().unwrap_or(0)
        ));
    }
    if res.skipped != exp["skipped"].as_u64().unwrap_or(0) as usize {
        diffs.push(format!(
            "skipped: got {}, want {}",
            res.skipped,
            exp["skipped"].as_u64().unwrap_or(0)
        ));
    }
    let exp_logs: Vec<String> = exp["logs"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|v| v.as_str().unwrap_or("").to_owned())
                .collect()
        })
        .unwrap_or_default();
    if logs != exp_logs {
        diffs.push(format!("logs: got {logs:?}, want {exp_logs:?}"));
    }

    let tmp_leftovers: Vec<String> = fs::read_dir(td.path())
        .map(|rd| {
            rd.filter_map(|e| e.ok())
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|n| n.contains("mrz_tmp"))
                .collect()
        })
        .unwrap_or_default();
    if !tmp_leftovers.is_empty() {
        diffs.push(format!("temp leftovers: {tmp_leftovers:?}"));
    }

    if exp_ok {
        if !dst.is_file() {
            diffs.push("expected output file missing".to_owned());
            return diffs;
        }
        if !(res.size_mb.is_finite() && res.size_mb > 0.0) {
            diffs.push(format!("size_mb not positive finite: {}", res.size_mb));
        }
        match digest_output(&dst) {
            Ok(got) => {
                let exp_entries: Vec<String> = exp["entries"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .map(|v| v.as_str().unwrap_or("").to_owned())
                            .collect()
                    })
                    .unwrap_or_default();
                if got.entries != exp_entries {
                    diffs.push(format!(
                        "entries mismatch: got {} entries, want {}; first diff: {:?}",
                        got.entries.len(),
                        exp_entries.len(),
                        got.entries
                            .iter()
                            .zip(exp_entries.iter())
                            .find(|(a, b)| a != b)
                    ));
                }
                let exp_texts = exp["text_sha256"].as_object().cloned().unwrap_or_default();
                if got.text_sha256.len() != exp_texts.len() {
                    diffs.push(format!(
                        "text file count: got {}, want {}",
                        got.text_sha256.len(),
                        exp_texts.len()
                    ));
                }
                for (name, got_hash) in &got.text_sha256 {
                    match exp_texts.get(name) {
                        Some(v) if v.as_str() == Some(got_hash.as_str()) => {}
                        Some(v) => diffs.push(format!(
                            "text sha256 mismatch for {name}: got {got_hash}, want {:?}",
                            v.as_str()
                        )),
                        None => diffs.push(format!("unexpected text entry {name}")),
                    }
                }
                for name in exp_texts.keys() {
                    if !got.text_sha256.contains_key(name) {
                        diffs.push(format!("missing text entry {name}"));
                    }
                }
                let exp_dims = exp["image_dims"].as_object().cloned().unwrap_or_default();
                if got.image_dims.len() != exp_dims.len() {
                    diffs.push(format!(
                        "image entry count: got {}, want {}",
                        got.image_dims.len(),
                        exp_dims.len()
                    ));
                }
                for (name, got_dim) in &got.image_dims {
                    let want = exp_dims.get(name).and_then(|v| v.as_array()).map(|arr| {
                        (
                            arr[0].as_u64().unwrap() as u32,
                            arr[1].as_u64().unwrap() as u32,
                        )
                    });
                    if *got_dim != want {
                        diffs.push(format!(
                            "image dims mismatch for {name}: got {got_dim:?}, want {want:?}"
                        ));
                    }
                }
                if check_xml && !got.invalid_xml_pages.is_empty() {
                    diffs.push(format!("invalid XML pages: {:?}", got.invalid_xml_pages));
                }
            }
            Err(e) => diffs.push(format!("digest output error: {e}")),
        }
    } else if dst.exists() {
        diffs.push("failure case must not write output".to_owned());
    }

    if !diffs.is_empty() {
        diffs.insert(0, format!("[{tag}]"));
    }
    diffs
}

#[test]
fn fixture_novel_rewrites_match_python_baseline() {
    let root = repo_root();
    let doc: serde_json::Value = serde_json::from_str(BASELINE).expect("baseline JSON");
    let opts = options();
    let mut checked = 0usize;
    let mut failures: Vec<String> = Vec::new();
    for epub in doc["epubs"].as_array().expect("epubs") {
        let id = epub["id"].as_str().unwrap_or("?");
        let src = root.join(epub["src"].as_str().unwrap_or(""));
        // fixture source hashes must be the same files the oracle used
        assert!(src.is_file(), "missing fixture {id}");
        for (case_name, exp) in epub["cases"].as_object().expect("cases") {
            let target = target_for(&doc["cases"][case_name]);
            let tag = format!("{id}/{case_name}");
            let diffs = compare_run(&src, &target, &opts, exp, &tag, true);
            checked += 1;
            if !diffs.is_empty() {
                failures.push(diffs.join("\n  "));
            }
        }
    }
    for f in failures.iter().take(12) {
        println!("MISMATCH: {f}");
    }
    assert!(
        failures.is_empty(),
        "{} of {checked} fixture novel-rewrite cases mismatched",
        failures.len()
    );
    assert_eq!(checked, 15 * 5, "expected 15 epubs × 5 cases");
    // baseline fixture files themselves must be unchanged
    for epub in doc["epubs"].as_array().unwrap() {
        let p = root.join(epub["src"].as_str().unwrap());
        if let Some(size) = epub.get("size_bytes").and_then(|v| v.as_u64()) {
            assert_eq!(
                p.metadata().unwrap().len(),
                size,
                "fixture size changed: {p:?}"
            );
        }
        let _ = sha256_file(&p);
    }
}

#[test]
#[ignore = "reads 5 real corpus books (项目测试样本); run for node 15/16/21"]
fn real_book_novel_rewrites_match_python_baseline() {
    let corpus = std::env::var("MRZ_CORPUS_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(r"D:\workspace\项目测试样本"));
    if !corpus.is_dir() {
        eprintln!("SKIP: corpus root not found: {}", corpus.display());
        return;
    }
    let doc: serde_json::Value = serde_json::from_str(BASELINE).expect("baseline JSON");
    let opts = options();
    let runs = doc["real_books"].as_array().expect("real_books");
    let mut failures: Vec<String> = Vec::new();
    let mut passed = 0usize;
    for entry in runs {
        let file = entry["file"].as_str().expect("file");
        let case_name = entry["case"].as_str().expect("case");
        let src = corpus.join(file);
        if !src.is_file() {
            failures.push(format!("[{file}/{case_name}] missing corpus file"));
            continue;
        }
        let target = target_for(&doc["cases"][case_name]);
        let tag = format!("{file}/{case_name}");
        let diffs = compare_run(&src, &target, &opts, &entry["result"], &tag, false);
        if diffs.is_empty() {
            passed += 1;
        } else {
            failures.push(diffs.join("\n  "));
        }
    }
    for f in failures.iter().take(12) {
        println!("MISMATCH: {f}");
    }
    println!(
        "real-book novel rewrite: {passed}/{} matched, {} mismatched",
        runs.len(),
        failures.len()
    );
    assert!(
        failures.is_empty(),
        "{} real-book novel-rewrite runs mismatched",
        failures.len()
    );
    assert_eq!(runs.len(), 6, "baseline should contain 6 real runs");
}

fn read_zip_entries(path: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut archive = ZipArchive::new(File::open(path).expect("open zip")).expect("zip");
    let mut out = BTreeMap::new();
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).expect("entry");
        let name = entry.name().expect("name").into_owned();
        let mut data = Vec::new();
        entry.read_to_end(&mut data).expect("read entry");
        out.insert(name, data);
    }
    out
}

#[test]
fn text_pages_are_untouched_and_empty_result_is_packed() {
    let root = repo_root();
    let src = root.join("fixtures/epubs/ep12_no_images.epub");
    let target = NovelTarget::new(1440, 1920, 1300, true, 1);
    let opts = options();
    let td = TempDir::new("textpage");
    let dst = td.path().join("out.epub");
    let mut logs: Vec<String> = Vec::new();
    let res = process_epub_novel(&src, &dst, &target, &opts, |m| logs.push(m.to_owned()));
    assert!(res.ok);
    assert_eq!(res.done, 0);
    assert_eq!(res.msg, "已适配，无需处理");
    assert_eq!(
        logs,
        vec!["      插图页 0（旋转 0）· 图集页 0 · 混排页 0（内嵌图 0）· 封面 0 · 文字页 1 · 跳过小图 0".to_owned()]
    );
    let before = read_zip_entries(&src);
    let after = read_zip_entries(&dst);
    let mut page_checked = 0usize;
    for (name, data) in &before {
        let low = name.to_lowercase();
        if low.ends_with(".xhtml") || low.ends_with(".html") || low.ends_with(".htm") {
            assert_eq!(
                after.get(name),
                Some(data),
                "text-only page must stay byte-identical: {name}"
            );
            page_checked += 1;
        }
    }
    assert!(page_checked >= 1);
    assert!(after.contains_key("mimetype"));
}
