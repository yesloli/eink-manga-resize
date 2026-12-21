//! Node 5: format/dimension probing parity with the Python oracle fixture manifest.
//!
//! `fixtures/manifest.json` is produced by `tools/oracle/build_fixtures.py`
//! using Python Pillow (`resize_core.img_size_file` / `image_format`). These
//! tests also re-verify every fixture file's sha256/size so drift is caught.

use std::fmt::Write as _;
use std::fs;
use std::path::PathBuf;

use mrz_core::image_probe::{image_format_file, img_size_file};
use sha2::{Digest, Sha256};

const MANIFEST: &str = include_str!("../../../fixtures/manifest.json");

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let digest = hasher.finalize();
    let mut s = String::with_capacity(digest.len() * 2);
    for b in digest.iter() {
        let _ = write!(s, "{b:02x}");
    }
    s
}

fn manifest() -> serde_json::Value {
    serde_json::from_str(MANIFEST).expect("fixtures/manifest.json is valid JSON")
}

#[test]
fn fixture_files_match_manifest_hashes() {
    let doc = manifest();
    let mut checked = 0usize;
    for group in ["images", "epubs"] {
        let entries = doc[group].as_array().expect("fixture group is an array");
        for entry in entries {
            let rel = entry["path"].as_str().expect("path");
            let path = repo_root().join(rel);
            let bytes = fs::read(&path).unwrap_or_else(|e| panic!("read {rel}: {e}"));
            assert_eq!(
                bytes.len() as u64,
                entry["size_bytes"].as_u64().expect("size_bytes"),
                "size mismatch for {rel}"
            );
            assert_eq!(
                sha256_hex(&bytes),
                entry["sha256"].as_str().expect("sha256"),
                "sha256 mismatch for {rel}"
            );
            checked += 1;
        }
    }
    assert_eq!(checked, 24);
}

#[test]
fn image_probe_matches_python_manifest() {
    let doc = manifest();
    let entries = doc["images"].as_array().expect("images array");
    let mut checked = 0usize;
    for entry in entries {
        let rel = entry["path"].as_str().expect("path");
        let path = repo_root().join(rel);
        let exp_w = entry["width"].as_u64();
        let exp_h = entry["height"].as_u64();
        match (img_size_file(&path), exp_w, exp_h) {
            (None, None, None) => {}
            (Some((w, h)), Some(ew), Some(eh)) => {
                assert_eq!(u64::from(w), ew, "width mismatch for {rel}");
                assert_eq!(u64::from(h), eh, "height mismatch for {rel}");
            }
            other => panic!("size mismatch for {rel}: {other:?}"),
        }
        assert_eq!(
            image_format_file(&path),
            entry["format"].as_str().expect("format"),
            "format mismatch for {rel}"
        );
        checked += 1;
    }
    assert_eq!(checked, 9);
}
