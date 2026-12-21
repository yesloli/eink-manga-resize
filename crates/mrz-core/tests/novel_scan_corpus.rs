//! Node 14: novel scan against all 481 real corpus EPUBs.
//!
//! Compares `page / mixed / text / need / unrecognized / err` with
//! `项目测试样本/manifest.json`'s `python_baseline.novel` (ignored by default;
//! run explicitly, 2 threads):
//!
//! ```bash
//! MRZ_NOVEL_SCAN_REPORT=reports/novel-scan-node14-corpus.json \
//!   cargo test -p mrz-core --test novel_scan_corpus -j 2 -- --ignored --nocapture
//! ```

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::time::Instant;

use mrz_core::novel::NovelTarget;
use mrz_core::novel_scan::scan_novel_paths;
use serde_json::json;

fn corpus_root() -> PathBuf {
    std::env::var("MRZ_CORPUS_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(r"D:\workspace\项目测试样本"))
}

#[test]
#[ignore = "scans 481 real corpus epubs (~seconds); run for node 14/21"]
fn novel_scan_matches_manifest_baseline() {
    let root = corpus_root();
    let manifest_path = root.join("manifest.json");
    let manifest: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&manifest_path).expect("read manifest"))
            .expect("parse manifest");
    let mut items: Vec<(String, serde_json::Value)> = Vec::new();
    for (cat, cat_obj) in manifest["categories"].as_object().expect("categories") {
        for item in cat_obj["items"].as_array().expect("items") {
            items.push((cat.clone(), item.clone()));
        }
    }
    let paths: Vec<PathBuf> = items
        .iter()
        .map(|(_, it)| root.join(it["file"].as_str().expect("file")))
        .collect();
    let target = NovelTarget::new(1440, 1920, 1300, true, 1);

    let t0 = Instant::now();
    let infos = scan_novel_paths(&paths, &target, 2);
    let elapsed_ms = t0.elapsed().as_millis();

    let mut mismatches: Vec<serde_json::Value> = Vec::new();
    let mut totals = BTreeMap::<&str, u64>::new();
    for ((_, item), info) in items.iter().zip(infos.iter()) {
        let exp = &item["python_baseline"]["novel"];
        let mut diffs: Vec<String> = Vec::new();
        let pairs: [(&str, u64, &str); 6] = [
            ("page", info.page, "page"),
            ("mixed", info.mixed, "mixed"),
            ("text", info.text, "text"),
            ("need", info.need, "need"),
            ("unrecognized", info.unrecognized, "unrecognized"),
            ("err", 0, "err"),
        ];
        for (key, got_num, exp_key) in pairs {
            if key == "err" {
                let want = exp[exp_key].as_str().unwrap_or("");
                if info.err != want {
                    diffs.push(format!("err: got {:?}, want {:?}", info.err, want));
                }
                continue;
            }
            let want = exp[exp_key].as_u64().unwrap_or(0);
            *totals.entry(exp_key).or_insert(0) += want;
            if got_num != want {
                diffs.push(format!("{key}: got {got_num}, want {want}"));
            }
        }
        if !diffs.is_empty() {
            mismatches.push(json!({
                "file": item["file"],
                "diffs": diffs,
            }));
        }
    }

    let total = items.len();
    let passed = total - mismatches.len();
    println!(
        "novel corpus scan: {passed}/{total} matched, {} mismatched, elapsed {elapsed_ms} ms (2 threads)",
        mismatches.len()
    );
    println!(
        "totals: page={} mixed={} text={} need={} unrecognized={}",
        totals.get("page").copied().unwrap_or(0),
        totals.get("mixed").copied().unwrap_or(0),
        totals.get("text").copied().unwrap_or(0),
        totals.get("need").copied().unwrap_or(0),
        totals.get("unrecognized").copied().unwrap_or(0),
    );
    for m in mismatches.iter().take(10) {
        println!("MISMATCH: {m}");
    }

    if let Ok(report_path) = std::env::var("MRZ_NOVEL_SCAN_REPORT") {
        let path = PathBuf::from(&report_path);
        let path = if path.is_relative() {
            PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("..")
                .join("..")
                .join(path)
        } else {
            path
        };
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let reporter = json!({
            "schema": 1,
            "node": 14,
            "generator": "cargo test -p mrz-core --test novel_scan_corpus -- --ignored",
            "corpus_root": root.to_string_lossy().replace('\\', "/"),
            "target": {"w": target.w, "h": target.h, "column": target.column},
            "threads": 2,
            "total": total,
            "passed": passed,
            "mismatched": mismatches.len(),
            "elapsed_ms": elapsed_ms,
            "totals": {
                "page": totals.get("page").copied().unwrap_or(0),
                "mixed": totals.get("mixed").copied().unwrap_or(0),
                "text": totals.get("text").copied().unwrap_or(0),
                "need": totals.get("need").copied().unwrap_or(0),
                "unrecognized": totals.get("unrecognized").copied().unwrap_or(0),
            },
            "mismatches": mismatches,
        });
        let text = serde_json::to_string_pretty(&reporter).expect("serialize report") + "\n";
        fs::write(&path, text).expect("write report");
        println!("report written to {}", path.display());
    }

    assert_eq!(
        mismatches.len(),
        0,
        "{} novel-scan mismatches vs manifest baseline",
        mismatches.len()
    );
}
