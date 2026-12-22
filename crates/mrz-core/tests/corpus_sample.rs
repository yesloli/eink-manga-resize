//! v2.2: fast stratified real-corpus retest (covers all 10 categories).
//!
//! Baseline: `tools/oracle/baselines/corpus_sample.json` from
//! `tools/oracle/export_corpus_sample.py` — 21 representative books (2 per
//! category + 1 extra comic-mode book), 44 runs: comic + novel for every
//! book, plus comic_rotate_cw for wide `10_漫画模式` books. Compares
//! ok/msg/done/skipped/logs and output digests (entry names, text sha256,
//! image dimensions sha256) against Python v1.4 — encoder-independent.
//!
//! Run explicitly (≈8–20 s at workers=8 on the new built-in encoder):
//! ```bash
//! CARGO_BUILD_JOBS=2 RUST_TEST_THREADS=2 RAYON_NUM_THREADS=2 \
//!   MRZ_CORPUS_REPORT=reports/corpus-sample-run.json \
//!   cargo test -p mrz-core --test corpus_sample -j 2 -- --ignored --nocapture
//! ```
//! The full suites (`comic_engine_corpus`, `novel_corpus`) remain available
//! for release-gate verification.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs::{self, File};
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use mrz_core::comic::{Options, Target};
use mrz_core::comic_scan::IMG_EXT;
use mrz_core::image_probe::img_size_bytes;
use mrz_core::novel::NovelTarget;
use mrz_core::novel_process::process_novel;
use mrz_core::pipeline::process_file;
use sha2::{Digest, Sha256};
use zip::ZipArchive;

const BASELINE: &str = include_str!("../../../tools/oracle/baselines/corpus_sample.json");
const TEXT_EXTS: &[&str] = &[".html", ".xhtml", ".htm", ".css"];
const WORKERS: usize = 8;

static COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let p =
            std::env::temp_dir().join(format!("mrz_sample_{}_{}_{}", std::process::id(), tag, n));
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
    std::env::var("MRZ_CORPUS_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(r"D:\workspace\项目测试样本"))
}

fn options(rotate_spread: bool) -> Options {
    let mut o = Options::new("spline", 2).with_rotate(rotate_spread, 1);
    o.workers = WORKERS;
    o.calibre = None;
    o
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
    let sorted_names: Vec<&str> = order.iter().map(|&i| names[i].as_str()).collect();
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

fn peak_working_set_mb() -> Option<f64> {
    #[cfg(windows)]
    {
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
    {
        None
    }
}

#[test]
#[ignore = "sampled 10-category corpus (21 books / 44 cases, ~10-25 s at workers=8); fast regression check"]
fn sampled_corpus_all_categories_matches_python_baseline() {
    let doc: serde_json::Value = serde_json::from_str(BASELINE).expect("baseline JSON");
    let corpus = corpus_root();
    let books = doc["books"].as_array().expect("books array");
    if !corpus.is_dir() {
        eprintln!(
            "SKIP: 真实语料目录不存在：{}（设置 MRZ_CORPUS_ROOT 后运行）",
            corpus.display()
        );
        return;
    }
    let comic_target = Target::new(1440, 1920);
    let novel_target = NovelTarget::new(1440, 1920, 1300, true, 1);

    let categories: BTreeSet<String> = books
        .iter()
        .map(|b| b["category"].as_str().unwrap_or("").to_owned())
        .filter(|c| !c.is_empty())
        .collect();
    assert_eq!(
        categories.len(),
        10,
        "sample must cover all 10 corpus categories: {categories:?}"
    );

    let mut mismatches: Vec<serde_json::Value> = Vec::new();
    let mut case_ms: BTreeMap<String, f64> = BTreeMap::new();
    let mut case_total: BTreeMap<String, usize> = BTreeMap::new();
    let mut case_ok: BTreeMap<String, usize> = BTreeMap::new();
    let mut done_total = 0u64;
    let mut passed = 0usize;
    let t_all = Instant::now();

    for (idx, entry) in books.iter().enumerate() {
        let file = entry["file"].as_str().expect("file");
        let case = entry["case"].as_str().expect("case");
        let src = corpus.join(file);
        let exp = &entry["result"];
        let exp_ok = exp["ok"].as_bool().unwrap_or(false);
        *case_total.entry(case.to_owned()).or_insert(0) += 1;

        let td = TempDir::new("book");
        let dst = td.path().join("out.epub");
        let mut logs: Vec<String> = Vec::new();
        let t0 = Instant::now();
        let res = match case {
            "novel" => process_novel(&src, &dst, &novel_target, &options(false), |m| {
                logs.push(m.to_owned())
            }),
            "comic" | "comic_rotate_cw" => process_file(
                &src,
                &dst,
                &comic_target,
                &options(case == "comic_rotate_cw"),
                |m| logs.push(m.to_owned()),
            ),
            other => panic!("unknown case {other}"),
        };
        *case_ms.entry(case.to_owned()).or_insert(0.0) += t0.elapsed().as_secs_f64() * 1000.0;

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
        let exp_done = exp["done"].as_u64().unwrap_or(0) as usize;
        let exp_skipped = exp["skipped"].as_u64().unwrap_or(0) as usize;
        if res.done != exp_done {
            diffs.push(format!("done: got {}, want {}", res.done, exp_done));
        }
        if res.skipped != exp_skipped {
            diffs.push(format!(
                "skipped: got {}, want {}",
                res.skipped, exp_skipped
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
                    for (key, got, want) in [
                        (
                            "entries_count",
                            d.entries_count.to_string(),
                            exp_out["entries_count"].to_string(),
                        ),
                        (
                            "text_count",
                            d.text_count.to_string(),
                            exp_out["text_count"].to_string(),
                        ),
                        (
                            "image_count",
                            d.image_count.to_string(),
                            exp_out["image_count"].to_string(),
                        ),
                        (
                            "valid_image_count",
                            d.valid_image_count.to_string(),
                            exp_out["valid_image_count"].to_string(),
                        ),
                        (
                            "entries_sha256",
                            d.entries_sha256.clone(),
                            exp_out["entries_sha256"].as_str().unwrap_or("").to_owned(),
                        ),
                        (
                            "text_sha256",
                            d.text_sha256.clone(),
                            exp_out["text_sha256"].as_str().unwrap_or("").to_owned(),
                        ),
                        (
                            "dims_sha256",
                            d.dims_sha256.clone(),
                            exp_out["dims_sha256"].as_str().unwrap_or("").to_owned(),
                        ),
                    ] {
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
            *case_ok.entry(case.to_owned()).or_insert(0) += 1;
            done_total += res.done as u64;
        }
        if diffs.is_empty() {
            passed += 1;
        } else {
            mismatches.push(serde_json::json!({
                "index": idx + 1,
                "file": file,
                "category": entry["category"],
                "case": case,
                "diffs": diffs,
            }));
        }
    }

    let total_ms = t_all.elapsed().as_secs_f64() * 1000.0;
    let peak = peak_working_set_mb();
    println!(
        "corpus sample: {}/{} matched, {} mismatched, categories={} total {:.0} ms (workers={}), done_total={}, peak {:?} MB",
        passed,
        books.len(),
        mismatches.len(),
        categories.len(),
        total_ms,
        WORKERS,
        done_total,
        peak
    );
    let mut ms_sorted: Vec<(&String, &f64)> = case_ms.iter().collect();
    ms_sorted.sort_by(|a, b| a.0.cmp(b.0));
    println!(
        "per-case: {:?}",
        ms_sorted
            .iter()
            .map(|(k, v)| (k.as_str(), (**v * 10.0).round() / 10.0))
            .collect::<Vec<_>>()
    );
    for m in mismatches.iter().take(10) {
        println!("MISMATCH: {m}");
    }

    if let Ok(report_path) = std::env::var("MRZ_CORPUS_REPORT") {
        let report = serde_json::json!({
            "schema": 1,
            "generator": "cargo test -p mrz-core --test corpus_sample -- --ignored",
            "corpus_root": corpus.to_string_lossy().replace('\\', "/"),
            "workers": WORKERS,
            "book_count": doc["book_count"],
            "case_count": doc["case_count"],
            "categories": categories,
            "passed": passed,
            "mismatched": mismatches.len(),
            "case_total": case_total,
            "case_ok": case_ok,
            "done_total": done_total,
            "rust_elapsed_ms": {
                "total": (total_ms * 10.0).round() / 10.0,
                "by_case": case_ms,
            },
            "python_elapsed_ms": doc["python_elapsed_ms"],
            "rust_peak_working_set_mb": peak,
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
        "{} sampled-corpus mismatches",
        mismatches.len()
    );
}
