//! Node 17: real-book two-pass idempotency + `need` vs `done`.
//!
//! Baseline: `tools/oracle/baselines/novel_idempotency.json`
//! (`export_novel_idempotency.py`, 12 sampled books from `项目测试样本`,
//! src -> out1 -> out2 with Python `scan_novel` + `process_epub_novel`).
//!
//! Rust checks (ignored by default, ~30 s):
//! - source scan fields match Python (`page/mixed/text/need/unrecognized/err`);
//! - first pass result/logs + output digest match Python exactly;
//! - `scan(out1).need == 0`, `unrecognized` unchanged;
//! - second pass result/logs match Python, `done == 0`, `msg == 已适配，无需处理`;
//! - Rust output is content-idempotent (`digest(out2) == digest(out1)` and even
//!   bytes equal) — an intentional node-17 fix vs Python, which prepends
//!   `max-width:100%;max-height:100%;` to an existing svg `style` on every
//!   rerun (text drift recorded by `content_equal=false` in the baseline);
//! - `scan.need == run1.done` holds for books with unique image references;
//!   reused references make `need` (references before dedupe) exceed `done`
//!   (unique files), matching Python (documented in the node-17 report).

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs::{self, File};
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use mrz_core::comic::Options;
use mrz_core::image_probe::img_size_bytes;
use mrz_core::novel::NovelTarget;
use mrz_core::novel_process::process_epub_novel;
use mrz_core::novel_scan::{scan_novel, NovelScanInfo};
use sha2::{Digest, Sha256};
use zip::ZipArchive;

const BASELINE: &str = include_str!("../../../tools/oracle/baselines/novel_idempotency.json");
const TEXT_EXTS: &[&str] = &[".html", ".xhtml", ".htm", ".css"];

static COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let p =
            std::env::temp_dir().join(format!("mrz_nidem_{}_{}_{}", std::process::id(), tag, n));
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

struct OutDigest {
    entries: Vec<String>,
    text_sha256: BTreeMap<String, String>,
    image_dims: BTreeMap<String, Option<(u32, u32)>>,
}

fn digest_output(path: &Path) -> OutDigest {
    let mut archive = ZipArchive::new(File::open(path).expect("open zip")).expect("zip");
    let mut names: Vec<String> = Vec::with_capacity(archive.len());
    for i in 0..archive.len() {
        let e = archive.by_index(i).expect("entry");
        names.push(e.name().expect("entry name").into_owned());
    }
    names.sort();
    let mut text_sha256 = BTreeMap::new();
    let mut image_dims = BTreeMap::new();
    for n in &names {
        let mut e = archive.by_name(n).expect("by name");
        let mut data = Vec::new();
        e.read_to_end(&mut data).expect("read entry");
        let low = n.to_lowercase();
        if TEXT_EXTS.iter().any(|x| low.ends_with(x)) {
            text_sha256.insert(n.clone(), sha256_hex(&data));
        }
        if mrz_core::comic_scan::IMG_EXT
            .iter()
            .any(|x| low.ends_with(x))
        {
            image_dims.insert(n.clone(), img_size_bytes(&data[..data.len().min(65536)]));
        }
    }
    OutDigest {
        entries: names,
        text_sha256,
        image_dims,
    }
}

fn compare_scan(info: &NovelScanInfo, exp: &serde_json::Value, label: &str) -> Vec<String> {
    let mut diffs = Vec::new();
    for (name, got, key) in [
        ("page", info.page, "page"),
        ("mixed", info.mixed, "mixed"),
        ("text", info.text, "text"),
        ("need", info.need, "need"),
        ("unrecognized", info.unrecognized, "unrecognized"),
    ] {
        let want = exp[key].as_u64().unwrap_or(0);
        if got != want {
            diffs.push(format!("{label}: {name} got {got}, want {want}"));
        }
    }
    let want_err = exp["err"].as_str().unwrap_or("");
    if info.err != want_err {
        diffs.push(format!(
            "{label}: err got {:?}, want {:?}",
            info.err, want_err
        ));
    }
    diffs
}

fn compare_run(
    res: &mrz_core::epub_process::ProcessResult,
    logs: &[String],
    exp: &serde_json::Value,
    label: &str,
) -> Vec<String> {
    let mut diffs = Vec::new();
    if res.ok != exp["ok"].as_bool().unwrap_or(false) {
        diffs.push(format!("{label}: ok got {}, want {}", res.ok, exp["ok"]));
    }
    if res.msg != exp["msg"].as_str().unwrap_or("") {
        diffs.push(format!(
            "{label}: msg got {:?}, want {:?}",
            res.msg,
            exp["msg"].as_str().unwrap_or("")
        ));
    }
    if res.done as u64 != exp["done"].as_u64().unwrap_or(0) {
        diffs.push(format!(
            "{label}: done got {}, want {}",
            res.done,
            exp["done"].as_u64().unwrap_or(0)
        ));
    }
    if res.skipped as u64 != exp["skipped"].as_u64().unwrap_or(0) {
        diffs.push(format!(
            "{label}: skipped got {}, want {}",
            res.skipped,
            exp["skipped"].as_u64().unwrap_or(0)
        ));
    }
    let want_logs: Vec<String> = exp["logs"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|v| v.as_str().unwrap_or("").to_owned())
                .collect()
        })
        .unwrap_or_default();
    if logs != want_logs.as_slice() {
        diffs.push(format!("{label}: logs got {logs:?}, want {want_logs:?}"));
    }
    diffs
}

fn compare_digest(
    got: &OutDigest,
    exp: &serde_json::Value,
    label: &str,
    compare_text: bool,
) -> Vec<String> {
    let mut diffs = Vec::new();
    let want_entries: Vec<String> = exp["entries"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|v| v.as_str().unwrap_or("").to_owned())
                .collect()
        })
        .unwrap_or_default();
    if got.entries != want_entries {
        diffs.push(format!(
            "{label}: entries mismatch (got {}, want {})",
            got.entries.len(),
            want_entries.len()
        ));
    }
    let want_dims = exp["image_dims"].as_object().cloned().unwrap_or_default();
    if got.image_dims.len() != want_dims.len() {
        diffs.push(format!(
            "{label}: image count got {}, want {}",
            got.image_dims.len(),
            want_dims.len()
        ));
    }
    for (name, dims) in &got.image_dims {
        let want = want_dims.get(name).and_then(|v| v.as_array()).map(|a| {
            (
                a[0].as_u64().unwrap_or(0) as u32,
                a[1].as_u64().unwrap_or(0) as u32,
            )
        });
        if want.is_some() && *dims != want {
            diffs.push(format!(
                "{label}: image dims {name}: got {dims:?}, want {want:?}"
            ));
        }
    }
    if compare_text {
        let want_text = exp["text_sha256"].as_object().cloned().unwrap_or_default();
        if got.text_sha256.len() != want_text.len() {
            diffs.push(format!(
                "{label}: text count got {}, want {}",
                got.text_sha256.len(),
                want_text.len()
            ));
        }
        for (name, got_hash) in &got.text_sha256 {
            match want_text.get(name) {
                Some(v) if v.as_str() == Some(got_hash.as_str()) => {}
                Some(v) => diffs.push(format!(
                    "{label}: text sha mismatch {name}: got {got_hash}, want {:?}",
                    v.as_str()
                )),
                None => diffs.push(format!("{label}: unexpected text entry {name}")),
            }
        }
    }
    diffs
}

#[test]
#[ignore = "processes 12 real corpus books twice (~30 s, 2-thread budget); run with --ignored"]
fn real_books_two_pass_idempotency_matches_baseline() {
    let baseline: serde_json::Value = serde_json::from_str(BASELINE).expect("parse baseline");
    let corpus = std::env::var("MRZ_CORPUS_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(r"D:\workspace\项目测试样本"));
    let target = NovelTarget::new(1440, 1920, 1300, true, 1);
    let mut opts = Options::new("spline", 2);
    opts.workers = 1;
    opts.ffmpeg = None;
    opts.calibre = None;

    let t0 = Instant::now();
    let mut diffs: Vec<String> = Vec::new();
    let mut books = 0usize;
    let mut need_eq_done = 0usize;
    let mut need_gt_done = 0usize;
    let mut second_run_done: usize = 0;
    let mut python_drift_books = 0usize;

    for item in baseline["books"].as_array().expect("books") {
        books += 1;
        let rel = item["file"].as_str().unwrap_or("");
        let label = rel.rsplit('/').next().unwrap_or(rel);
        let src = corpus.join(rel);
        assert!(src.is_file(), "missing real corpus book: {}", src.display());

        let scan = scan_novel(&src, &target);
        diffs.extend(compare_scan(&scan, &item["scan"], &format!("{label}/scan")));

        let td = TempDir::new("book");
        let out1 = td.path().join("out1.epub");
        let mut logs1 = Vec::new();
        let r1 = process_epub_novel(&src, &out1, &target, &opts, |m| logs1.push(m.to_owned()));
        diffs.extend(compare_run(
            &r1,
            &logs1,
            &item["run1"],
            &format!("{label}/run1"),
        ));
        if !out1.is_file() {
            diffs.push(format!("{label}: out1 missing"));
            continue;
        }
        let d1 = digest_output(&out1);
        diffs.extend(compare_digest(
            &d1,
            &item["run1"],
            &format!("{label}/run1"),
            true,
        ));

        let s1 = scan_novel(&out1, &target);
        diffs.extend(compare_scan(
            &s1,
            &item["out1_scan"],
            &format!("{label}/out1_scan"),
        ));
        if s1.need != 0 {
            diffs.push(format!("{label}: out1 scan.need={} (want 0)", s1.need));
        }

        let out2 = td.path().join("out2.epub");
        let mut logs2 = Vec::new();
        let r2 = process_epub_novel(&out1, &out2, &target, &opts, |m| logs2.push(m.to_owned()));
        diffs.extend(compare_run(
            &r2,
            &logs2,
            &item["run2"],
            &format!("{label}/run2"),
        ));
        if r2.done != 0 {
            diffs.push(format!("{label}: run2.done={} (want 0)", r2.done));
        }
        if r2.msg != "已适配，无需处理" {
            diffs.push(format!("{label}: run2.msg={:?}", r2.msg));
        }
        second_run_done += r2.done;
        if !out2.is_file() {
            diffs.push(format!("{label}: out2 missing"));
            continue;
        }
        let d2 = digest_output(&out2);
        // Node 17 intentional fix: Rust output is content-idempotent. Python's
        // own rerun may still drift text (svg style cap duplicated); the
        // baseline marks those books with content_equal=false.
        if d1.entries != d2.entries
            || d1.text_sha256 != d2.text_sha256
            || d1.image_dims != d2.image_dims
        {
            diffs.push(format!("{label}: Rust second run changed output content"));
        }
        if fs::read(&out1).ok() != fs::read(&out2).ok() {
            diffs.push(format!("{label}: Rust out1/out2 bytes differ"));
        }
        let s2 = scan_novel(&out2, &target);
        diffs.extend(compare_scan(
            &s2,
            &item["out2_scan"],
            &format!("{label}/out2_scan"),
        ));
        let py_content_equal = item["content_equal"].as_bool().unwrap_or(false);
        if !py_content_equal {
            python_drift_books += 1;
        }
        // Even when Python's second pass drifted text, its entries and image
        // dimensions still match ours.
        diffs.extend(compare_digest(
            &d2,
            &item["run2"],
            &format!("{label}/run2"),
            false,
        ));

        let eq = item["need_eq_done"].as_bool().unwrap_or(false);
        if eq {
            need_eq_done += 1;
            if scan.need != r1.done as u64 {
                diffs.push(format!(
                    "{label}: need==done expected, got need={} done={}",
                    scan.need, r1.done
                ));
            }
        } else {
            need_gt_done += 1;
            if scan.need <= r1.done as u64 {
                diffs.push(format!(
                    "{label}: duplicate-ref book expected need>done, got need={} done={}",
                    scan.need, r1.done
                ));
            }
        }
        println!(
            "{label:40} need={:2} done={:2} run2.done={} out1.need={} py_drift={}",
            scan.need, r1.done, r2.done, s1.need, !py_content_equal
        );
    }

    println!(
        "books={books} need_eq_done={need_eq_done} need_gt_done={need_gt_done} \
         second_run_done_total={second_run_done} python_text_drift_books={python_drift_books} \
         elapsed={:.1}s",
        t0.elapsed().as_secs_f64()
    );
    assert_eq!(books, 12, "expected 12 sampled real books");
    assert!(
        diffs.is_empty(),
        "{} real-book idempotency differences:\n{}",
        diffs.len(),
        diffs.join("\n")
    );
    assert_eq!(second_run_done, 0);
    assert!(
        need_eq_done >= 10,
        "most sampled books have unique image refs"
    );
    assert!(
        need_gt_done >= 1,
        "duplicate-reference book must be in the sample"
    );
}
