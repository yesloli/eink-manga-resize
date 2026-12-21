//! Node 21: light-novel full corpus (日轻翻译, 121 EPUBs) parity + performance.
//!
//! Baseline: `tools/oracle/baselines/novel_corpus121.json` from
//! `tools/oracle/export_novel_corpus.py` (Python 3.14.7 / Pillow, target
//! 1440x1920 column 1300, rotation clockwise, filter spline quality 2,
//! workers 2, native path). The baseline stores structural fields only
//! (result/logs + compact output digests); Python wall-clock timings are
//! recorded in `reports/novel-corpus-node21.md`.
//!
//! Tests:
//! - `novel_corpus121_scan_matches_python_baseline` (default, ~2 s):
//!   scans all 121 books and compares `page/mixed/text/need/unrecognized/err`.
//! - `novel_corpus121_processing_matches_python_baseline` (`#[ignore]`,
//!   full run ~10-15 min at 2 threads): scans + processes every book, compares
//!   `ok/msg/done/skipped/logs` and output digests (sorted entries, XHTML/HTML/
//!   CSS sha256, image dimensions), records Rust timings into
//!   `MRZ_NOVEL_CORPUS_REPORT` when set. `MRZ_NOVEL_CORPUS_LIMIT=N` limits the
//!   run to the first N books for smoke checks.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs::{self, File};
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use mrz_core::comic::Options;
use mrz_core::comic_scan::IMG_EXT;
use mrz_core::image_probe::img_size_bytes;
use mrz_core::novel::NovelTarget;
use mrz_core::novel_process::process_novel;
use mrz_core::novel_scan::scan_novel;
use sha2::{Digest, Sha256};
use zip::ZipArchive;

const BASELINE: &str = include_str!("../../../tools/oracle/baselines/novel_corpus121.json");
const TEXT_EXTS: &[&str] = &[".html", ".xhtml", ".htm", ".css"];

static COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);
impl TempDir {
    fn new(tag: &str) -> Self {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let p =
            std::env::temp_dir().join(format!("mrz_node21_{}_{}_{}", std::process::id(), tag, n));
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

fn sha256_hex(data: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(data);
    let digest = h.finalize();
    let mut s = String::with_capacity(digest.len() * 2);
    for b in digest {
        let _ = write!(s, "{b:02x}");
    }
    s
}

fn corpus_root() -> PathBuf {
    std::env::var("MRZ_LIGHT_CORPUS_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(r"D:\workspace\日轻翻译"))
}

fn target() -> NovelTarget {
    NovelTarget::new(1440, 1920, 1300, true, 1)
}

fn options() -> Options {
    let mut opts = Options::new("spline", 2);
    opts.workers = 2;
    opts.ffmpeg = None;
    opts.calibre = None;
    opts
}

fn scan_fields(info: &mrz_core::novel_scan::NovelScanInfo) -> BTreeMap<&'static str, u64> {
    let mut m = BTreeMap::new();
    m.insert("page", info.page);
    m.insert("mixed", info.mixed);
    m.insert("text", info.text);
    m.insert("need", info.need);
    m.insert("unrecognized", info.unrecognized);
    m
}

struct Digests {
    entries_count: usize,
    text_count: usize,
    image_count: usize,
    valid_image_count: usize,
    entries_sha256: String,
    text_sha256: String,
    dims_sha256: String,
}

fn output_digests(path: &Path) -> Result<Digests, String> {
    let mut archive =
        ZipArchive::new(File::open(path).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    let names: Vec<String> = (0..archive.len())
        .map(|i| {
            archive
                .by_index(i)
                .map(|e| e.name().map(|c| c.into_owned()).unwrap_or_default())
                .unwrap_or_default()
        })
        .collect();
    let mut order: Vec<usize> = (0..names.len()).collect();
    order.sort_by(|&a, &b| names[a].cmp(&names[b]));
    let mut sorted_names: Vec<&str> = order.iter().map(|&i| names[i].as_str()).collect();
    if sorted_names.is_empty() {
        sorted_names = Vec::new();
    }
    let entries_sha256 = sha256_hex(sorted_names.join("\n").as_bytes());
    let mut text_lines = String::new();
    let mut dim_lines = String::new();
    let mut text_count = 0usize;
    let mut image_count = 0usize;
    let mut valid_image_count = 0usize;
    for i in order {
        let name = &names[i];
        let low = name.to_lowercase();
        let is_text = TEXT_EXTS.iter().any(|e| low.ends_with(e));
        let is_image = IMG_EXT.iter().any(|e| low.ends_with(e));
        if !is_text && !is_image {
            continue;
        }
        let mut entry = archive.by_index(i).map_err(|e| e.to_string())?;
        if is_text {
            let mut data = Vec::new();
            entry.read_to_end(&mut data).map_err(|e| e.to_string())?;
            text_count += 1;
            let _ = writeln!(text_lines, "{}\t{}", name, sha256_hex(&data));
        }
        if is_image {
            let mut head = Vec::new();
            entry
                .by_ref()
                .take(65536)
                .read_to_end(&mut head)
                .map_err(|e| e.to_string())?;
            image_count += 1;
            match img_size_bytes(&head) {
                Some((w, h)) => {
                    valid_image_count += 1;
                    let _ = writeln!(dim_lines, "{}\t{}x{}", name, w, h);
                }
                None => {
                    let _ = writeln!(dim_lines, "{}\tnull", name);
                }
            }
        }
    }
    Ok(Digests {
        entries_count: sorted_names.len(),
        text_count,
        image_count,
        valid_image_count,
        entries_sha256,
        text_sha256: sha256_hex(text_lines.as_bytes()),
        dims_sha256: sha256_hex(dim_lines.as_bytes()),
    })
}

#[cfg(windows)]
fn peak_working_set_mb() -> Option<f64> {
    use std::ffi::c_void;
    #[repr(C)]
    struct ProcessMemoryCounters {
        cb: u32,
        page_fault_count: u32,
        peak_working_set_size: usize,
        working_set_size: usize,
        quota_peak_paged_pool_usage: usize,
        quota_paged_pool_usage: usize,
        quota_peak_non_paged_pool_usage: usize,
        quota_non_paged_pool_usage: usize,
        pagefile_usage: usize,
        peak_pagefile_usage: usize,
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentProcess() -> *mut c_void;
        fn K32GetProcessMemoryInfo(
            process: *mut c_void,
            counters: *mut ProcessMemoryCounters,
            cb: u32,
        ) -> i32;
    }
    unsafe {
        let mut c = ProcessMemoryCounters {
            cb: std::mem::size_of::<ProcessMemoryCounters>() as u32,
            page_fault_count: 0,
            peak_working_set_size: 0,
            working_set_size: 0,
            quota_peak_paged_pool_usage: 0,
            quota_paged_pool_usage: 0,
            quota_peak_non_paged_pool_usage: 0,
            quota_non_paged_pool_usage: 0,
            pagefile_usage: 0,
            peak_pagefile_usage: 0,
        };
        if K32GetProcessMemoryInfo(GetCurrentProcess(), &mut c, c.cb) != 0 {
            Some((c.peak_working_set_size as f64 / 1_048_576.0 * 10.0).round() / 10.0)
        } else {
            None
        }
    }
}

#[cfg(not(windows))]
fn peak_working_set_mb() -> Option<f64> {
    None
}

fn book_limit() -> usize {
    std::env::var("MRZ_NOVEL_CORPUS_LIMIT")
        .ok()
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(0)
}

#[test]
fn novel_corpus121_scan_matches_python_baseline() {
    let doc: serde_json::Value = serde_json::from_str(BASELINE).expect("baseline JSON");
    let corpus = corpus_root();
    if !corpus.is_dir() {
        eprintln!(
            "SKIP: 真实轻小说语料目录不存在：{}（设置 MRZ_LIGHT_CORPUS_ROOT 后运行）",
            corpus.display()
        );
        return;
    }
    let target = target();
    let books = doc["books"].as_array().expect("books array");
    let mut mismatches = Vec::new();
    let mut totals = BTreeMap::<&str, u64>::new();
    let mut need_gt_done_scan = 0usize;
    let t0 = Instant::now();
    for (idx, entry) in books.iter().enumerate() {
        let file = entry["file"].as_str().expect("file");
        let src = corpus.join(file);
        let exp = &entry["scan"];
        let info = scan_novel(&src, &target);
        let mut diffs: Vec<String> = Vec::new();
        for (key, got) in scan_fields(&info) {
            let want = exp[key].as_u64().unwrap_or(0);
            if got != want {
                diffs.push(format!("{key}: got {got}, want {want}"));
            }
            *totals.entry(key).or_insert(0) += got;
        }
        let exp_err = exp["err"].as_str().unwrap_or("");
        if info.err != exp_err {
            diffs.push(format!("err: got {:?}, want {:?}", info.err, exp_err));
        }
        if !diffs.is_empty() {
            mismatches.push(serde_json::json!({
                "index": idx, "file": file, "diffs": diffs
            }));
        }
        let exp_need = exp["need"].as_u64().unwrap_or(0);
        let exp_done = entry["result"]["done"].as_u64().unwrap_or(0);
        if exp_need > exp_done {
            need_gt_done_scan += 1;
        }
    }
    let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
    println!(
        "node21 scan: {}/{} books match ({} ms); totals {:?}; books with need>done in Python run: {}",
        books.len() - mismatches.len(),
        books.len(),
        elapsed_ms as u64,
        totals,
        need_gt_done_scan
    );
    assert!(
        mismatches.is_empty(),
        "scan mismatches: {}",
        serde_json::to_string_pretty(&mismatches).unwrap_or_default()
    );
}

#[test]
#[ignore = "processes all 121 real light-novel books (~10-15 min at 2 threads); run for node 21/35"]
fn novel_corpus121_processing_matches_python_baseline() {
    let doc: serde_json::Value = serde_json::from_str(BASELINE).expect("baseline JSON");
    let corpus = corpus_root();
    let target = target();
    let opts = options();
    let all_books = doc["books"].as_array().expect("books array");
    let limit = book_limit();
    let books: Vec<&serde_json::Value> = if limit > 0 {
        all_books.iter().take(limit).collect()
    } else {
        all_books.iter().collect()
    };

    let td = TempDir::new("corpus");
    let mut mismatches: Vec<serde_json::Value> = Vec::new();
    let mut passed = 0usize;
    let mut need_eq_done = 0usize;
    let mut need_gt_done = 0usize;
    let mut output_bytes_total = 0u64;
    let mut done_total = 0u64;
    let mut skipped_total = 0u64;
    let t_all = Instant::now();
    let mut process_ms = 0.0f64;
    let mut scan_ms = 0.0f64;

    for (idx, entry) in books.iter().enumerate() {
        let file = entry["file"].as_str().expect("file");
        let src = corpus.join(file);
        let exp_scan = &entry["scan"];
        let exp = &entry["result"];
        let exp_ok = exp["ok"].as_bool().unwrap_or(false);
        let mut diffs: Vec<String> = Vec::new();

        let ts = Instant::now();
        let info = scan_novel(&src, &target);
        scan_ms += ts.elapsed().as_secs_f64() * 1000.0;
        for (key, got) in scan_fields(&info) {
            let want = exp_scan[key].as_u64().unwrap_or(0);
            if got != want {
                diffs.push(format!("scan.{key}: got {got}, want {want}"));
            }
        }
        if info.err != exp_scan["err"].as_str().unwrap_or("") {
            diffs.push(format!(
                "scan.err: got {:?}, want {:?}",
                info.err, exp_scan["err"]
            ));
        }

        let dst = td.path().join("out.epub");
        let mut logs: Vec<String> = Vec::new();
        let tp = Instant::now();
        let res = process_novel(&src, &dst, &target, &opts, |m| logs.push(m.to_owned()));
        process_ms += tp.elapsed().as_secs_f64() * 1000.0;

        if res.ok != exp_ok {
            diffs.push(format!("ok: got {}, want {exp_ok}", res.ok));
        }
        let exp_msg = exp["msg"].as_str().unwrap_or("");
        if res.msg != exp_msg {
            diffs.push(format!("msg: got {:?}, want {:?}", res.msg, exp_msg));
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
            diffs.push(format!(
                "logs differ: got {} lines, want {}",
                logs.len(),
                exp_logs.len()
            ));
        }
        if exp_ok && res.ok {
            match output_digests(&dst) {
                Ok(d) => {
                    let want = &exp["output"];
                    if d.entries_count != want["entries_count"].as_u64().unwrap_or(0) as usize {
                        diffs.push(format!(
                            "entries_count: got {}, want {}",
                            d.entries_count, want["entries_count"]
                        ));
                    }
                    if d.text_count != want["text_count"].as_u64().unwrap_or(0) as usize {
                        diffs.push(format!(
                            "text_count: got {}, want {}",
                            d.text_count, want["text_count"]
                        ));
                    }
                    if d.image_count != want["image_count"].as_u64().unwrap_or(0) as usize {
                        diffs.push(format!(
                            "image_count: got {}, want {}",
                            d.image_count, want["image_count"]
                        ));
                    }
                    if d.valid_image_count
                        != want["valid_image_count"].as_u64().unwrap_or(0) as usize
                    {
                        diffs.push(format!(
                            "valid_image_count: got {}, want {}",
                            d.valid_image_count, want["valid_image_count"]
                        ));
                    }
                    for (key, got) in [
                        ("entries_sha256", &d.entries_sha256),
                        ("text_sha256", &d.text_sha256),
                        ("dims_sha256", &d.dims_sha256),
                    ] {
                        let w = want[key].as_str().unwrap_or("");
                        if got != w {
                            diffs.push(format!("{key}: got {got}, want {w}"));
                        }
                    }
                }
                Err(e) => diffs.push(format!("digest failed: {e}")),
            }
            if let Ok(m) = fs::metadata(&dst) {
                output_bytes_total += m.len();
            }
        }
        if dst.exists() {
            let _ = fs::remove_file(&dst);
        }

        let scan_need = info.need;
        let run_done = res.done as u64;
        if scan_need == run_done {
            need_eq_done += 1;
        } else if scan_need > run_done {
            need_gt_done += 1;
        }
        done_total += run_done;
        skipped_total += res.skipped as u64;

        if diffs.is_empty() {
            passed += 1;
        } else {
            mismatches.push(serde_json::json!({
                "index": idx, "file": file, "diffs": diffs
            }));
            println!("MISMATCH [{}] {}: {}", idx, file, diffs.join("; "));
        }
        if (idx + 1) % 10 == 0 || idx + 1 == books.len() {
            println!(
                "[{}/{}] passed={} elapsed={:.1}s",
                idx + 1,
                books.len(),
                passed,
                t_all.elapsed().as_secs_f64()
            );
        }
    }

    let total_ms = t_all.elapsed().as_secs_f64() * 1000.0;
    let peak = peak_working_set_mb();
    let summary = serde_json::json!({
        "schema": 1,
        "node": 21,
        "kind": "rust-novel-corpus121",
        "book_count": books.len(),
        "passed": passed,
        "mismatched": mismatches.len(),
        "mismatches": mismatches,
        "need_eq_done": need_eq_done,
        "need_gt_done": need_gt_done,
        "done_total": done_total,
        "skipped_total": skipped_total,
        "output_bytes_total": output_bytes_total,
        "rust_total_ms": (total_ms * 10.0).round() / 10.0,
        "rust_scan_ms": (scan_ms * 10.0).round() / 10.0,
        "rust_process_ms": (process_ms * 10.0).round() / 10.0,
        "rust_peak_working_set_mb": peak,
    });
    if let Ok(path) = std::env::var("MRZ_NOVEL_CORPUS_REPORT") {
        let path = Path::new(&path);
        let path = if path.is_relative() {
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("..")
                .join("..")
                .join(path)
        } else {
            path.to_path_buf()
        };
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(text) = serde_json::to_string_pretty(&summary) {
            let _ = fs::write(&path, text + "\n");
            println!("report written to {}", path.display());
        }
    }
    println!(
        "node21 processing: {}/{} matched, need==done {}, need>done {}, done_total {}, skipped_total {}, \
         total {} ms (scan {} ms, process {} ms), peak {} MB",
        passed,
        books.len(),
        need_eq_done,
        need_gt_done,
        done_total,
        skipped_total,
        summary["rust_total_ms"],
        summary["rust_scan_ms"],
        summary["rust_process_ms"],
        peak.map(|v| format!("{v} MB")).unwrap_or_else(|| "n/a".to_owned())
    );
    assert!(
        mismatches.is_empty(),
        "processing mismatches: {}",
        serde_json::to_string_pretty(&mismatches).unwrap_or_default()
    );
}
