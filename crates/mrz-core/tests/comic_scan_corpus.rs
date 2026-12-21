//! Node 9: heavy real-corpus scan parity test (ignored by default).
//!
//! Run explicitly (2-thread pool, ~2.9 GB of EPUB decompression):
//!
//! ```bash
//! CARGO_BUILD_JOBS=2 RUST_TEST_THREADS=2 RAYON_NUM_THREADS=2 \
//!   MRZ_SCAN_REPORT=reports/scan-node9-corpus.json \
//!   cargo test -p mrz-core --test comic_scan_corpus -j 2 -- --ignored --nocapture
//! ```
//!
//! Corpus root defaults to `D:\workspace\项目测试样本` and can be overridden
//! with `MRZ_CORPUS_ROOT`. Baseline fields come from the corpus
//! `manifest.json` (`python_baseline.comic`: n_img / h_med / h_min / h_max /
//! kind / verdict / err); scanning uses target 1440x1920 like the baseline.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

use mrz_core::comic::Target;
use mrz_core::comic_scan::scan_paths;

fn corpus_root() -> PathBuf {
    std::env::var("MRZ_CORPUS_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(r"D:\workspace\项目测试样本"))
}

#[test]
#[ignore = "scans the 481-book corpus (~2.9 GB); run with --ignored for node 9/13/35"]
fn corpus_scan_matches_manifest_baseline() {
    let root = corpus_root();
    let manifest_path = root.join("manifest.json");
    let doc: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(&manifest_path)
            .unwrap_or_else(|e| panic!("read {}: {e}", manifest_path.display())),
    )
    .expect("parse corpus manifest");
    let categories = doc["categories"].as_object().expect("categories object");

    let mut files: Vec<PathBuf> = Vec::new();
    let mut rels: Vec<String> = Vec::new();
    let mut expected: Vec<serde_json::Value> = Vec::new();
    for (_cat, cat) in categories {
        let items = cat["items"].as_array().expect("category items");
        for item in items {
            let rel = item["file"].as_str().expect("item.file").to_owned();
            let path = root.join(&rel);
            assert!(path.is_file(), "missing corpus file: {}", path.display());
            files.push(path);
            rels.push(rel);
            expected.push(item["python_baseline"]["comic"].clone());
        }
    }
    assert_eq!(files.len(), 481, "corpus manifest count changed");

    let target = Target::new(1440, 1920);
    let started = Instant::now();
    let infos = scan_paths(&files, Some(&target), 2);
    let elapsed_ms = started.elapsed().as_millis();
    assert_eq!(infos.len(), files.len());

    let mut mismatches: Vec<serde_json::Value> = Vec::new();
    let mut verdict_counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut kind_counts: BTreeMap<String, usize> = BTreeMap::new();
    let mut total_imgs: u64 = 0;
    let mut passed = 0usize;

    for ((rel, exp), info) in rels.iter().zip(expected.iter()).zip(infos.iter()) {
        *verdict_counts.entry(info.verdict.clone()).or_insert(0) += 1;
        *kind_counts.entry(info.kind.clone()).or_insert(0) += 1;
        total_imgs += info.n_img;

        let mut diffs: Vec<String> = Vec::new();
        for key in ["n_img", "h_med", "h_min", "h_max"] {
            let exp_v = exp[key].as_u64().unwrap_or(0);
            let got_v = match key {
                "n_img" => info.n_img,
                "h_med" => info.h_med,
                "h_min" => info.h_min,
                "h_max" => info.h_max,
                _ => unreachable!(),
            };
            if got_v != exp_v {
                diffs.push(format!("{key}: expected {exp_v}, got {got_v}"));
            }
        }
        for key in ["kind", "verdict", "err"] {
            let exp_s = exp[key].as_str().unwrap_or("");
            let got_s = match key {
                "kind" => info.kind.as_str(),
                "verdict" => info.verdict.as_str(),
                "err" => info.err.as_str(),
                _ => unreachable!(),
            };
            if got_s != exp_s {
                diffs.push(format!("{key}: expected {exp_s:?}, got {got_s:?}"));
            }
        }
        if diffs.is_empty() {
            passed += 1;
        } else {
            mismatches.push(serde_json::json!({
                "file": rel,
                "diffs": diffs,
            }));
        }
    }

    println!(
        "corpus scan: {}/{} matched, {} mismatched, elapsed {} ms (2 threads), total images {}",
        passed,
        files.len(),
        mismatches.len(),
        elapsed_ms,
        total_imgs
    );
    println!("verdicts: {:?}", verdict_counts);
    println!("kinds: {:?}", kind_counts);
    for m in mismatches.iter().take(10) {
        println!("MISMATCH: {}", m);
    }

    if let Ok(report_path) = std::env::var("MRZ_SCAN_REPORT") {
        let report = serde_json::json!({
            "schema": 1,
            "node": 9,
            "generator": "cargo test -p mrz-core --test comic_scan_corpus -- --ignored",
            "corpus_root": root.to_string_lossy().replace('\\', "/"),
            "target": {"w": target.w, "h": target.h},
            "threads": 2,
            "total": files.len(),
            "passed": passed,
            "mismatched": mismatches.len(),
            "elapsed_ms": elapsed_ms,
            "total_images": total_imgs,
            "verdict_counts": verdict_counts,
            "kind_counts": kind_counts,
            "mismatches": mismatches,
        });
        let path = Path::new(&report_path);
        // cargo runs tests with the package dir as cwd; resolve relative report
        // paths against the repository root so `reports/...` lands in the repo.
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
        fs::write(&path, text).expect("write scan report");
        println!("report written to {}", path.display());
    }

    assert!(
        mismatches.is_empty(),
        "{} corpus scan mismatches (see stdout/report)",
        mismatches.len()
    );
}
