//! Node 10: comic EPUB rewrite parity with the Python oracle.
//!
//! Baseline `tools/oracle/baselines/epub_rewrite.json` (from
//! `tools/oracle/export_epub_rewrite.py`):
//! - for all 15 fixture EPUBs × 2 option cases (default / spread rotation on):
//!   result ok/msg/done/skipped/logs, sorted output entry names, sha256 of every
//!   rewritten XHTML/HTML/CSS entry, probed image dimensions;
//! - `out_name` naming matrix.
//!
//! Also verifies:
//! - every `<svg viewBox="0 0 w h">` matches the actual output pixel size of
//!   the referenced image;
//! - processing is idempotent on already-processed output (done == 0, all images
//!   counted as skipped, rewritten text unchanged).

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs::{self, File};
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use mrz_core::archive_prep::rel_key;
use mrz_core::comic::{Options, Target};
use mrz_core::comic_scan::IMG_EXT;
use mrz_core::epub_process::{out_name, process_epub};
use mrz_core::image_probe::img_size_bytes;
use regex::Regex;
use sha2::{Digest, Sha256};
use zip::ZipArchive;

const BASELINE: &str = include_str!("../../../tools/oracle/baselines/epub_rewrite.json");
const TEXT_EXTS: &[&str] = &[".html", ".xhtml", ".htm", ".css"];

static COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("mrz_node10_{}_{}_{}", std::process::id(), tag, n));
        fs::create_dir_all(&path).expect("create temp dir");
        Self(path)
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
    serde_json::from_str(BASELINE).expect("epub rewrite baseline JSON")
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

fn is_text_entry(name: &str) -> bool {
    let low = name.to_lowercase();
    TEXT_EXTS.iter().any(|e| low.ends_with(e))
}

fn is_image_entry(name: &str) -> bool {
    let low = name.to_lowercase();
    IMG_EXT.iter().any(|e| low.ends_with(e))
}

struct OutputZip {
    entries_sorted: Vec<String>,
    text_sha: BTreeMap<String, String>,
    /// lowercase entry name -> probed dims (None when unreadable junk)
    image_dims: BTreeMap<String, Option<(u32, u32)>>,
    texts: BTreeMap<String, String>,
}

fn read_output_zip(path: &Path) -> OutputZip {
    let mut archive = ZipArchive::new(File::open(path).expect("open output epub")).expect("zip");
    let mut names: Vec<String> = (0..archive.len())
        .map(|i| archive.by_index(i).unwrap().name().unwrap().into_owned())
        .collect();
    names.sort();
    let mut text_sha = BTreeMap::new();
    let mut image_dims = BTreeMap::new();
    let mut texts = BTreeMap::new();
    for name in &names {
        let mut entry = archive.by_name(name).expect("by_name");
        let mut data = Vec::new();
        entry.read_to_end(&mut data).expect("read entry");
        drop(entry);
        if is_text_entry(name) {
            text_sha.insert(name.clone(), sha256_hex(&data));
            texts.insert(name.clone(), String::from_utf8_lossy(&data).into_owned());
        }
        if is_image_entry(name) {
            let head = &data[..data.len().min(65536)];
            image_dims.insert(name.to_lowercase(), img_size_bytes(head));
        }
    }
    OutputZip {
        entries_sorted: names,
        text_sha,
        image_dims,
        texts,
    }
}

fn options_for_case(case: &serde_json::Value) -> Options {
    let rotate_spread = case["rotate_spread"].as_bool().unwrap_or(false);
    let rotate_dir = case["rotate_dir"].as_i64().unwrap_or(1);
    let mut opts = Options::new("spline", 2).with_rotate(rotate_spread, rotate_dir);
    opts.workers = 1;
    opts.ffmpeg = None;
    opts.calibre = None;
    opts
}

/// Verify that every `<svg viewBox="0 0 w h">` referencing a book image matches
/// that image's actual pixel dimensions in the output archive.
fn assert_viewboxes_match_images(out: &OutputZip) {
    let svg_re =
        Regex::new(r#"(?is)<svg\b[^>]*\bviewBox\s*=\s*["']0 0 (\d+) (\d+)["'][^>]*>(.*?)</svg>"#)
            .unwrap();
    let href_re = Regex::new(r#"(?i)(?:xlink:href|href)\s*=\s*["']([^"']+)["']"#).unwrap();
    for (page, text) in &out.texts {
        if page.to_lowercase().ends_with(".css") {
            continue;
        }
        let page_dir = match page.rfind('/') {
            Some(i) => &page[..i],
            None => "",
        };
        for caps in svg_re.captures_iter(text) {
            let vb_w: u32 = caps[1].parse().unwrap();
            let vb_h: u32 = caps[2].parse().unwrap();
            let block = &caps[3];
            // Python uses the first resolvable non-external href in the block.
            for href_caps in href_re.captures_iter(block) {
                let raw = href_caps[1].replace("%20", " ");
                let no_frag = raw.split('#').next().unwrap_or("");
                let h = no_frag.split('?').next().unwrap_or("");
                let low = h.to_lowercase();
                if low.starts_with("http:") || low.starts_with("https:") || low.starts_with("data:")
                {
                    continue;
                }
                let joined = if h.starts_with('/') || page_dir.is_empty() {
                    h.to_owned()
                } else {
                    format!("{page_dir}/{h}")
                };
                let key = rel_key(&joined);
                let dims = out
                    .image_dims
                    .get(&key)
                    .or_else(|| {
                        let base = key.rsplit('/').next().unwrap_or(&key);
                        out.image_dims
                            .iter()
                            .find(|(k, _)| k.rsplit('/').next() == Some(base))
                            .map(|(_, v)| v)
                    })
                    .copied()
                    .flatten();
                if let Some((w, h)) = dims {
                    assert_eq!(
                        (vb_w, vb_h),
                        (w, h),
                        "page {page}: viewBox 0 0 {vb_w} {vb_h} != actual image {h:?}x{w:?} ({key})"
                    );
                    break;
                }
            }
        }
    }
}

#[test]
fn out_name_matches_python_baseline() {
    let doc = baseline();
    let target = Target::new(1440, 1920);
    for (name, expected) in doc["out_names"].as_object().expect("out_names") {
        let src = PathBuf::from(format!("D:/x/{name}"));
        assert_eq!(
            out_name(&src, &target),
            expected.as_str().unwrap(),
            "out_name({name})"
        );
    }
    let target_1080 = Target::new(1080, 1440);
    for (name, expected) in doc["out_names_1080"].as_object().expect("out_names_1080") {
        let src = PathBuf::from(format!("D:/x/{name}"));
        assert_eq!(
            out_name(&src, &target_1080),
            expected.as_str().unwrap(),
            "out_name({name}) @1080"
        );
    }
}

#[test]
fn fixture_epubs_process_matches_python_baseline_and_is_idempotent() {
    let root = repo_root();
    let doc = baseline();
    let target = Target::new(1440, 1920);
    let epubs = doc["epubs"].as_array().expect("epubs");
    assert_eq!(epubs.len(), 15);

    for entry in epubs {
        let id = entry["id"].as_str().expect("id");
        let src = root.join(entry["src"].as_str().expect("src"));
        for (case_name, case_exp) in entry["cases"].as_object().expect("cases") {
            let opts = options_for_case(&doc["cases"][case_name]);
            let td = TempDir::new(&format!("{id}_{case_name}"));
            let dst = td.path().join(out_name(&src, &target));
            let mut logs: Vec<String> = Vec::new();
            let res = process_epub(&src, &dst, &target, &opts, |m| logs.push(m.to_owned()));

            if case_exp.get("exception").is_some() {
                // Python raises for corrupt archives; Rust returns a readable
                // error result instead of panicking.
                assert!(!res.ok, "{id}/{case_name}: corrupt archive must fail");
                assert!(!res.msg.trim().is_empty(), "{id}/{case_name}: empty error");
                assert!(!dst.exists(), "{id}/{case_name}: no partial output");
                continue;
            }

            assert_eq!(
                res.ok,
                case_exp["ok"].as_bool().unwrap(),
                "{id}/{case_name}: ok"
            );
            assert_eq!(
                res.msg,
                case_exp["msg"].as_str().unwrap(),
                "{id}/{case_name}: msg"
            );
            assert_eq!(
                res.done,
                case_exp["done"].as_u64().unwrap() as usize,
                "{id}/{case_name}: done"
            );
            assert_eq!(
                res.skipped,
                case_exp["skipped"].as_u64().unwrap() as usize,
                "{id}/{case_name}: skipped"
            );
            let exp_logs: Vec<String> = case_exp["logs"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap().to_owned())
                .collect();
            assert_eq!(logs, exp_logs, "{id}/{case_name}: logs");

            if !res.ok {
                assert!(
                    !dst.exists(),
                    "{id}/{case_name}: failed run must not write output"
                );
                continue;
            }
            assert!(
                res.size_mb.is_finite() && res.size_mb >= 0.0,
                "{id}/{case_name}: size_mb"
            );
            // Output size depends on the native encoder; Python's size_mb is
            // recorded only for reference.
            assert!(
                case_exp.get("python_size_mb").is_some(),
                "{id}/{case_name}: oracle recorded python size"
            );

            let out = read_output_zip(&dst);
            let exp_entries: Vec<String> = case_exp["entries"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap().to_owned())
                .collect();
            assert_eq!(out.entries_sorted, exp_entries, "{id}/{case_name}: entries");

            let exp_sha: BTreeMap<String, String> = case_exp["text_sha256"]
                .as_object()
                .unwrap()
                .iter()
                .map(|(k, v)| (k.clone(), v.as_str().unwrap().to_owned()))
                .collect();
            assert_eq!(
                out.text_sha, exp_sha,
                "{id}/{case_name}: rewritten text sha256"
            );

            let exp_dims = case_exp["image_dims"].as_object().unwrap();
            assert_eq!(
                out.image_dims.len(),
                exp_dims.len(),
                "{id}/{case_name}: image count"
            );
            for (name, exp) in exp_dims {
                let got = out.image_dims.get(&name.to_lowercase()).copied().flatten();
                let want = exp.as_array().map(|arr| {
                    (
                        arr[0].as_u64().unwrap() as u32,
                        arr[1].as_u64().unwrap() as u32,
                    )
                });
                assert_eq!(got, want, "{id}/{case_name}: image dims for {name}");
            }

            assert_viewboxes_match_images(&out);

            // Idempotency: processing the output again changes no image or text.
            let dst2 = td.path().join("second.epub");
            let mut logs2: Vec<String> = Vec::new();
            let res2 = process_epub(&dst, &dst2, &target, &opts, |m| logs2.push(m.to_owned()));
            assert!(res2.ok, "{id}/{case_name}: second run must succeed");
            assert_eq!(res2.done, 0, "{id}/{case_name}: second run done must be 0");
            assert_eq!(
                res2.skipped,
                out.image_dims.len(),
                "{id}/{case_name}: every image (incl. junk) skipped on second run"
            );
            assert!(
                logs2.iter().any(|l| l == "      改写 0 个样式/页面文件"),
                "{id}/{case_name}: second run must rewrite 0 files, logs={logs2:?}"
            );
            let out2 = read_output_zip(&dst2);
            assert_eq!(
                out2.text_sha, out.text_sha,
                "{id}/{case_name}: idempotent text"
            );
            assert_eq!(
                out2.entries_sorted, out.entries_sorted,
                "{id}/{case_name}: idempotent entries"
            );
            // Image dimensions stay identical on the second run as well.
            assert_eq!(
                out2.image_dims, out.image_dims,
                "{id}/{case_name}: idempotent image dims"
            );
        }
    }
}
