//! Node 14: novel scan classification/statistics against the fixture manifest
//! (`ng state` from Python `novel_core.scan_novel` at build time).
//!
//! Run: cargo test -p mrz-core --test novel_scan -j 2 -- --test-threads=2

use std::collections::BTreeMap;
use std::path::PathBuf;

use mrz_core::novel::NovelTarget;
use mrz_core::novel_scan::{scan_novel, NovelScanInfo};

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
}

fn target() -> NovelTarget {
    NovelTarget::new(1440, 1920, 1300, true, 1)
}

fn check_info(info: &NovelScanInfo, exp: &serde_json::Value, label: &str) {
    let got = BTreeMap::from([
        ("page", info.page),
        ("mixed", info.mixed),
        ("text", info.text),
        ("need", info.need),
        ("unrecognized", info.unrecognized),
    ]);
    for (key, got_val) in got {
        let want = exp[key].as_u64().unwrap_or(0);
        assert_eq!(got_val, want, "{label}: novel.{key} mismatch");
    }
    let want_err = exp["err"].as_str().unwrap_or("");
    assert_eq!(info.err, want_err, "{label}: novel.err mismatch");
}

#[test]
fn fixture_novel_scans_match_python_manifest() {
    let root = repo_root();
    let manifest: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(root.join("fixtures/manifest.json")).expect("read manifest"),
    )
    .expect("parse manifest");
    let target = target();
    let mut checked = 0usize;
    for entry in manifest["epubs"].as_array().expect("epubs") {
        let src = root.join(entry["path"].as_str().expect("path"));
        let info = scan_novel(&src, &target);
        check_info(
            &info,
            &entry["expected"]["novel"],
            entry["id"].as_str().unwrap_or("?"),
        );
        // basic metadata mirrors the path
        assert_eq!(info.file, src.to_string_lossy());
        assert_eq!(
            info.name,
            src.file_name().unwrap().to_string_lossy().to_string()
        );
        assert_eq!(info.ext, ".epub");
        checked += 1;
    }
    assert_eq!(checked, 15, "all 15 fixture epubs must be checked");
}
