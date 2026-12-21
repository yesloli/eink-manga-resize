//! Node 13: real-corpus comic engine parity + performance (ignored by default).
//!
//! Baseline: `tools/oracle/baselines/real_corpus_process.json` from
//! `tools/oracle/export_real_corpus_process.py` (90 books default case + 22
//! books rotate_cw case). Runs the Rust pipeline on the same books under the
//! 2-thread limit and compares:
//! - `ProcessResult` ok / msg / done / skipped / logs (文字版 char-count message
//!   compared by prefix because traversal order may stop at a different file);
//! - output zip digests: sorted entry names, sha256 of every XHTML/HTML/CSS
//!   entry, probed image dimensions for every image entry (first 64 KiB);
//! - `scan need == process done` relation: every default-case book whose scan
//!   verdict is 需放大/需缩小 (85 books) must process ok; count matches.
//!
//! Run explicitly (≈1.5-3 min, 2 threads; writes a report if
//! `MRZ_CORPUS_REPORT` is set):
//! ```bash
//! CARGO_BUILD_JOBS=2 RUST_TEST_THREADS=2 RAYON_NUM_THREADS=2 \
//!   MRZ_CORPUS_REPORT=reports/comic-engine-node13-corpus.json \
//!   cargo test -p mrz-core --test comic_engine_corpus -j 2 -- --ignored --nocapture
//! ```

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs::{self, File};
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use mrz_core::comic::{Options, Target};
use mrz_core::comic_scan::IMG_EXT;
use mrz_core::image_probe::img_size_bytes;
use mrz_core::pipeline::process_file;
use sha2::{Digest, Sha256};
use zip::ZipArchive;

const BASELINE: &str = include_str!("../../../tools/oracle/baselines/real_corpus_process.json");
const TEXT_EXTS: &[&str] = &[".html", ".xhtml", ".htm", ".css"];

static COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);
impl TempDir {
    fn new(tag: &str) -> Self {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let p =
            std::env::temp_dir().join(format!("mrz_node13_{}_{}_{}", std::process::id(), tag, n));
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
    for b in digest.iter() {
        let _ = write!(s, "{b:02x}");
    }
    s
}

fn corpus_root() -> PathBuf {
    std::env::var("MRZ_CORPUS_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(r"D:\workspace\项目测试样本"))
}

fn options_for_case(case: &serde_json::Value) -> Options {
    let rotate_spread = case["rotate_spread"].as_bool().unwrap_or(false);
    let rotate_dir = case["rotate_dir"].as_i64().unwrap_or(1);
    let mut opts = Options::new("spline", 2).with_rotate(rotate_spread, rotate_dir);
    opts.workers = 2;
    opts.ffmpeg = None;
    opts.calibre = None;
    opts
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
    // Read entry names / contents by index to avoid name lookup issues with
    // duplicate or case-colliding names in real books.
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
        let ok = K32GetProcessMemoryInfo(GetCurrentProcess(), &mut c, c.cb);
        if ok != 0 {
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

#[test]
#[ignore = "processes ~112 real corpus book/case pairs (~660+ images); run for node 13/35"]
fn real_corpus_comic_processing_matches_python_baseline() {
    let doc: serde_json::Value = serde_json::from_str(BASELINE).expect("baseline JSON");
    let corpus = corpus_root();
    let target = Target::new(1440, 1920);
    let books = doc["books"].as_array().expect("books array");
    let mut mismatches: Vec<serde_json::Value> = Vec::new();
    let mut elapsed_ms: BTreeMap<String, u128> = BTreeMap::new();
    let mut case_total: BTreeMap<String, usize> = BTreeMap::new();
    let mut case_ok: BTreeMap<String, usize> = BTreeMap::new();
    let mut need_books = 0usize;
    let mut need_processed_ok = 0usize;
    let mut need_done_total = 0usize;
    let mut passed = 0usize;

    for case_name in ["default", "rotate_cw"] {
        let opts = options_for_case(&doc["cases"][case_name]);
        let t0 = Instant::now();
        for entry in books
            .iter()
            .filter(|b| b["case"].as_str() == Some(case_name))
        {
            let file = entry["file"].as_str().expect("file");
            let src = corpus.join(file);
            let exp = &entry["result"];
            let exp_ok = exp["ok"].as_bool().unwrap();
            *case_total.entry(case_name.to_owned()).or_insert(0) += 1;

            let td = TempDir::new("book");
            let dst = td.path().join("out.epub");
            let mut logs: Vec<String> = Vec::new();
            let res = process_file(&src, &dst, &target, &opts, |m| logs.push(m.to_owned()));

            let mut diffs: Vec<String> = Vec::new();
            if res.ok != exp_ok {
                diffs.push(format!("ok: got {}, want {exp_ok}", res.ok));
            }
            let exp_msg = exp["msg"].as_str().unwrap_or("");
            let text_skip = !exp_ok && exp_msg.starts_with("文字版（正文约 ");
            if text_skip {
                if !res.msg.starts_with("文字版（正文约 ") {
                    diffs.push(format!(
                        "msg(prefix): got {:?}, want {:?}",
                        res.msg, exp_msg
                    ));
                }
            } else if res.msg != exp_msg {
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
                diffs.push(format!("logs: got {:?}, want {:?}", logs, exp_logs));
            }

            if exp_ok && res.ok {
                match output_digests(&dst) {
                    Ok(d) => {
                        let exp_out = &exp["output"];
                        if d.entries_count
                            != exp_out["entries_count"].as_u64().unwrap_or(0) as usize
                        {
                            diffs.push(format!(
                                "entries_count: got {}, want {}",
                                d.entries_count, exp_out["entries_count"]
                            ));
                        }
                        if d.text_count != exp_out["text_count"].as_u64().unwrap_or(0) as usize {
                            diffs.push(format!(
                                "text_count: got {}, want {}",
                                d.text_count, exp_out["text_count"]
                            ));
                        }
                        if d.image_count != exp_out["image_count"].as_u64().unwrap_or(0) as usize {
                            diffs.push(format!(
                                "image_count: got {}, want {}",
                                d.image_count, exp_out["image_count"]
                            ));
                        }
                        if d.valid_image_count
                            != exp_out["valid_image_count"].as_u64().unwrap_or(0) as usize
                        {
                            diffs.push(format!(
                                "valid_image_count: got {}, want {}",
                                d.valid_image_count, exp_out["valid_image_count"]
                            ));
                        }
                        for (key, got) in [
                            ("entries_sha256", &d.entries_sha256),
                            ("text_sha256", &d.text_sha256),
                            ("dims_sha256", &d.dims_sha256),
                        ] {
                            let want = exp_out[key].as_str().unwrap_or("");
                            if got != want {
                                diffs.push(format!("{key}: got {got}, want {want}"));
                            }
                        }
                    }
                    Err(e) => diffs.push(format!("output digest error: {e}")),
                }
                let leftovers: Vec<String> = fs::read_dir(td.path())
                    .map(|rd| {
                        rd.filter_map(|e| e.ok())
                            .map(|e| e.file_name().to_string_lossy().into_owned())
                            .filter(|n| n.contains("mrz_tmp"))
                            .collect()
                    })
                    .unwrap_or_default();
                if !leftovers.is_empty() {
                    diffs.push(format!("temp leftovers: {leftovers:?}"));
                }
            }

            if res.ok {
                *case_ok.entry(case_name.to_owned()).or_insert(0) += 1;
            }
            if case_name == "default" {
                let verdict = entry["scan"]["verdict"].as_str().unwrap_or("");
                if verdict == "需放大" || verdict == "需缩小" {
                    need_books += 1;
                    if res.ok {
                        need_processed_ok += 1;
                        need_done_total += res.done;
                    }
                }
            }
            if diffs.is_empty() {
                passed += 1;
            } else {
                mismatches.push(serde_json::json!({
                    "file": file,
                    "case": case_name,
                    "diffs": diffs,
                }));
            }
        }
        elapsed_ms.insert(case_name.to_owned(), t0.elapsed().as_millis());
    }

    let peak = peak_working_set_mb();
    let total = books.len();
    let total_ms: u128 = elapsed_ms.values().sum();
    println!(
        "real corpus process: {}/{} matched, {} mismatched, rust elapsed {} ms (default {} ms, rotate_cw {} ms), peak working set {:?} MB",
        passed,
        total,
        mismatches.len(),
        total_ms,
        elapsed_ms.get("default").copied().unwrap_or(0),
        elapsed_ms.get("rotate_cw").copied().unwrap_or(0),
        peak
    );
    println!(
        "need/process: need_books={} need_processed_ok={} need_done_total={} case_ok={:?} case_total={:?}",
        need_books, need_processed_ok, need_done_total, case_ok, case_total
    );
    for m in mismatches.iter().take(10) {
        println!("MISMATCH: {}", m);
    }

    if let Ok(report_path) = std::env::var("MRZ_CORPUS_REPORT") {
        let report = serde_json::json!({
            "schema": 1,
            "node": 13,
            "generator": "cargo test -p mrz-core --test comic_engine_corpus -- --ignored",
            "corpus_root": corpus.to_string_lossy().replace('\\', "/"),
            "target": {"w": target.w, "h": target.h},
            "threads": 2,
            "total": total,
            "passed": passed,
            "mismatched": mismatches.len(),
            "case_total": case_total,
            "case_ok": case_ok,
            "need_books": need_books,
            "need_processed_ok": need_processed_ok,
            "need_done_total": need_done_total,
            "need_equals_done_ok": need_books == need_processed_ok,
            "rust_elapsed_ms": {
                "default": elapsed_ms.get("default").copied().unwrap_or(0),
                "rotate_cw": elapsed_ms.get("rotate_cw").copied().unwrap_or(0),
                "total": total_ms,
            },
            "python_elapsed_ms": {
                "default": doc["cases"]["default"]["python_elapsed_ms"],
                "rotate_cw": doc["cases"]["rotate_cw"]["python_elapsed_ms"],
            },
            "rust_peak_working_set_mb": peak,
            "python_peak_working_set_mb": doc["python_peak_working_set_mb"],
            "mismatches": mismatches,
        });
        let path = Path::new(&report_path);
        let path = if path.is_relative() {
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("..")
                .join("..")
                .join(path)
        } else {
            path.to_path_buf()
        };
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                let _ = fs::create_dir_all(parent);
            }
        }
        let text = serde_json::to_string_pretty(&report).expect("serialize report") + "\n";
        fs::write(&path, text).expect("write report");
        println!("report written to {}", path.display());
    }

    assert!(
        mismatches.is_empty(),
        "{} real-corpus processing mismatches",
        mismatches.len()
    );
    assert_eq!(
        need_books, need_processed_ok,
        "scan need books must all be processed successfully"
    );
}
