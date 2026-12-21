//! Nodes 11-12: ZIP/CBZ, PDF and KF8/Calibre parity against the Python oracle.
//!
//! Baseline: `tools/oracle/baselines/zip_pdf_kf8.json` from
//! `tools/oracle/export_zip_pdf_kf8.py`.
//! - ZIP/CBZ: result/logs/entries/STORED/image dims exact; junk preserved.
//! - PDF: result/logs/page count/MediaBox size/pixel size exact; rendered page
//!   mean RGB within 4.0 and 5x5 sample RGB within 16.0 per channel (native
//!   image encoder + JPEG differences vs Pillow, see DECISIONS.md node 11).
//! - PDF/ZIP scan fields against Python; KF8 missing/success results + output
//!   scan against Python (success requires Calibre 7.26; test prints a skip
//!   notice if Calibre is absent).
//! - KF8 error branches: empty/garbage files, fake Calibre path, cleanup.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs::{self, File};
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use mrz_core::comic::{Options, Target};
use mrz_core::comic_scan::scan;
use mrz_core::env_tools;
use mrz_core::image_probe::img_size_bytes;
use mrz_core::kf8_process::{
    kf8_gate, process_kf8, process_kf8_with_calibre, Kf8Gate, CALIBRE_MISSING_MSG,
};
use mrz_core::pdf_backend::{pdf_page_sizes, render_pdf_pages_at_scale};
use mrz_core::pdf_process::process_pdf;
use mrz_core::pipeline::process_file;
use mrz_core::zip_process::process_zip;
use sha2::{Digest, Sha256};
use zip::ZipArchive;

const BASELINE: &str = include_str!("../../../tools/oracle/baselines/zip_pdf_kf8.json");

static COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("mrz_node11_{}_{}_{}", std::process::id(), tag, n));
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
    serde_json::from_str(BASELINE).expect("zip/pdf/kf8 baseline JSON")
}

fn sha256_file(path: &Path) -> String {
    let mut hasher = Sha256::new();
    let data = fs::read(path).expect("read fixture");
    hasher.update(&data);
    let digest = hasher.finalize();
    let mut s = String::with_capacity(digest.len() * 2);
    for b in digest.iter() {
        let _ = write!(s, "{b:02x}");
    }
    s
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

fn target() -> Target {
    Target::new(1440, 1920)
}

fn scan_fields(info: &mrz_core::comic_scan::ScanInfo) -> BTreeMap<&'static str, serde_json::Value> {
    let mut m = BTreeMap::new();
    m.insert("n_img", info.n_img.into());
    m.insert("h_med", info.h_med.into());
    m.insert("h_min", info.h_min.into());
    m.insert("h_max", info.h_max.into());
    m.insert("w_med", info.w_med.into());
    m.insert("chars", info.chars.into());
    m.insert("kind", info.kind.clone().into());
    m.insert("verdict", info.verdict.clone().into());
    m.insert("err", info.err.clone().into());
    m.insert("note", info.note.clone().into());
    m
}

#[test]
fn fixture_hashes_match_baseline() {
    let root = repo_root();
    let doc = baseline();
    for group in ["zips", "pdfs", "kf8"] {
        for entry in doc["fixtures"][group].as_array().expect("fixture group") {
            let rel = entry["path"].as_str().expect("path");
            let p = root.join(rel);
            assert!(p.is_file(), "missing fixture {rel}");
            assert_eq!(
                p.metadata().unwrap().len(),
                entry["size_bytes"].as_u64().unwrap(),
                "{rel}: size"
            );
            assert_eq!(
                sha256_file(&p),
                entry["sha256"].as_str().unwrap(),
                "{rel}: sha256 changed; regenerate fixtures/baseline"
            );
        }
    }
}

#[test]
fn zip_cases_match_python_baseline() {
    let root = repo_root();
    let doc = baseline();
    let target = target();
    for (name, cases) in doc["zip"]["results"].as_object().expect("zip results") {
        let src = root.join("fixtures/zips").join(name);
        for (case_name, exp) in cases.as_object().expect("cases") {
            let opts = options_for_case(&doc["cases"][case_name]);
            let td = TempDir::new(&format!("zip_{}_{}", name, case_name));
            let dst = td.path().join("out.cbz");
            let mut logs: Vec<String> = Vec::new();
            let res = if name == "comic.cbz" && case_name == "default" {
                // exercise pipeline dispatch once
                process_file(&src, &dst, &target, &opts, |m| logs.push(m.to_owned()))
            } else {
                process_zip(&src, &dst, &target, &opts, |m| logs.push(m.to_owned()))
            };

            if exp.get("exception").is_some() {
                assert!(!res.ok, "{name}/{case_name}: corrupt zip must fail");
                assert!(!res.msg.trim().is_empty(), "{name}/{case_name}: empty msg");
                assert!(!dst.exists(), "{name}/{case_name}: no output on failure");
                continue;
            }

            assert_eq!(
                res.ok,
                exp["ok"].as_bool().unwrap(),
                "{name}/{case_name}: ok"
            );
            assert_eq!(
                res.msg,
                exp["msg"].as_str().unwrap(),
                "{name}/{case_name}: msg"
            );
            assert_eq!(
                res.done,
                exp["done"].as_u64().unwrap() as usize,
                "{name}/{case_name}: done"
            );
            assert_eq!(
                res.skipped,
                exp["skipped"].as_u64().unwrap() as usize,
                "{name}/{case_name}: skipped"
            );
            let exp_logs: Vec<String> = exp["logs"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap().to_owned())
                .collect();
            assert_eq!(logs, exp_logs, "{name}/{case_name}: logs");
            if !res.ok {
                assert!(
                    !dst.exists(),
                    "{name}/{case_name}: failure must not write output"
                );
                continue;
            }
            assert!(dst.is_file());
            assert!(!td.path().join("out.cbz.mrz_tmp").exists());

            // structure: sorted entries, all STORED, junk preserved, image dims
            let mut archive = ZipArchive::new(File::open(&dst).unwrap()).unwrap();
            let mut names: Vec<String> = (0..archive.len())
                .map(|i| archive.by_index(i).unwrap().name().unwrap().into_owned())
                .collect();
            names.sort();
            let exp_entries: Vec<String> = exp["entries"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap().to_owned())
                .collect();
            assert_eq!(names, exp_entries, "{name}/{case_name}: entries");
            let all_stored = (0..archive.len()).all(|i| {
                archive.by_index(i).unwrap().compression() == zip::CompressionMethod::Stored
            });
            assert_eq!(
                all_stored,
                exp["all_stored"].as_bool().unwrap(),
                "{name}/{case_name}: all entries stored"
            );

            let exp_dims = exp["image_dims"].as_object().unwrap();
            for (entry_name, exp_d) in exp_dims {
                let mut entry = archive.by_name(entry_name).expect("image entry");
                let mut data = Vec::new();
                entry.read_to_end(&mut data).unwrap();
                let got = img_size_bytes(&data[..data.len().min(65536)]);
                let want = exp_d.as_array().map(|arr| {
                    (
                        arr[0].as_u64().unwrap() as u32,
                        arr[1].as_u64().unwrap() as u32,
                    )
                });
                assert_eq!(got, want, "{name}/{case_name}: dims for {entry_name}");
            }
        }
    }
}

fn mean_rgb(img: &image::RgbImage) -> [f64; 3] {
    let raw = img.as_raw();
    let n = (img.width() as f64) * (img.height() as f64);
    let mut acc = [0u64; 3];
    for px in raw.as_chunks::<3>().0 {
        acc[0] += px[0] as u64;
        acc[1] += px[1] as u64;
        acc[2] += px[2] as u64;
    }
    [acc[0] as f64 / n, acc[1] as f64 / n, acc[2] as f64 / n]
}

fn samples_5x5(img: &image::RgbImage) -> Vec<[u8; 3]> {
    let w = img.width();
    let h = img.height();
    let mut out = Vec::with_capacity(25);
    for gy in 0..5 {
        for gx in 0..5 {
            let x = (((gx as f64 + 0.5) * w as f64 / 5.0) as u32).min(w - 1);
            let y = (((gy as f64 + 0.5) * h as f64 / 5.0) as u32).min(h - 1);
            let p = img.get_pixel(x, y);
            out.push([p[0], p[1], p[2]]);
        }
    }
    out
}

#[test]
fn pdf_cases_match_python_baseline() {
    let root = repo_root();
    let doc = baseline();
    let target = target();
    let mut max_mean_diff = 0.0_f64;
    let mut max_sample_diff = 0_i32;
    for (name, cases) in doc["pdf"]["results"].as_object().expect("pdf results") {
        let src = root.join("fixtures/pdfs").join(name);
        for (case_name, exp) in cases.as_object().expect("cases") {
            let opts = options_for_case(&doc["cases"][case_name]);
            let td = TempDir::new(&format!("pdf_{}_{}", name, case_name));
            let dst = td.path().join("out.pdf");
            let mut logs: Vec<String> = Vec::new();
            let res = if name == "vector.pdf" && case_name == "default" {
                process_file(&src, &dst, &target, &opts, |m| logs.push(m.to_owned()))
            } else {
                process_pdf(&src, &dst, &target, &opts, |m| logs.push(m.to_owned()))
            };
            let exp_logs: Vec<String> = exp["logs"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_str().unwrap().to_owned())
                .collect();
            assert_eq!(
                res.ok,
                exp["ok"].as_bool().unwrap(),
                "{name}/{case_name}: ok"
            );
            assert_eq!(
                res.done,
                exp["done"].as_u64().unwrap() as usize,
                "{name}/{case_name}: done"
            );
            assert_eq!(
                res.skipped,
                exp["skipped"].as_u64().unwrap() as usize,
                "{name}/{case_name}: skipped"
            );
            assert_eq!(logs, exp_logs, "{name}/{case_name}: logs");

            if !res.ok {
                // Node 26: PDFium load errors now use pypdfium2's exact text,
                // so the corrupted-PDF message equals the Python baseline.
                assert_eq!(res.msg, exp["msg"].as_str().unwrap());
                assert!(
                    !res.msg.contains('\n'),
                    "{name}/{case_name}: error message must be a single readable line: {}",
                    res.msg
                );
                assert!(
                    !res.msg.contains("PdfiumLibraryInternalError"),
                    "{name}/{case_name}: raw binding debug leaked: {}",
                    res.msg
                );
                assert!(
                    !dst.exists(),
                    "{name}/{case_name}: failure must not write output"
                );
                assert!(
                    !td.path().join("out.pdf.mrz_tmp.pdf").exists(),
                    "{name}/{case_name}: temp leftover"
                );
                continue;
            }

            assert_eq!(
                res.msg,
                exp["msg"].as_str().unwrap(),
                "{name}/{case_name}: msg"
            );
            assert!(dst.is_file());
            assert!(
                fs::read(&dst).unwrap().starts_with(b"%PDF-"),
                "{name}/{case_name}: output is not a PDF"
            );
            assert!(
                !td.path().join("out.pdf.mrz_tmp.pdf").exists(),
                "{name}/{case_name}: temp leftover"
            );
            // can be reopened by PDFium (pdf_page_sizes / render call it)
            let sizes = pdf_page_sizes(&dst).expect("output PDF opens in PDFium");
            let rendered = render_pdf_pages_at_scale(&dst, 1.0).expect("render output PDF");
            let exp_pages = exp["pages"].as_array().unwrap();
            assert_eq!(
                sizes.len(),
                exp_pages.len(),
                "{name}/{case_name}: page count"
            );
            assert_eq!(rendered.len(), exp_pages.len());
            for (idx, exp_page) in exp_pages.iter().enumerate() {
                let exp_pt = exp_page["size_pt"].as_array().unwrap();
                let (ew, eh) = (exp_pt[0].as_f64().unwrap(), exp_pt[1].as_f64().unwrap());
                let (gw, gh) = (sizes[idx].0 as f64, sizes[idx].1 as f64);
                assert!(
                    (gw - ew).abs() <= 0.01 && (gh - eh).abs() <= 0.01,
                    "{name}/{case_name} page {idx}: size_pt got ({gw},{gh}) want ({ew},{eh})"
                );
                let exp_px = exp_page["pixels"].as_array().unwrap();
                let img = &rendered[idx];
                assert_eq!(
                    (img.width() as u64, img.height() as u64),
                    (exp_px[0].as_u64().unwrap(), exp_px[1].as_u64().unwrap()),
                    "{name}/{case_name} page {idx}: rendered pixels"
                );
                // whole-page mean RGB: tolerance 4.0 per channel
                let mean = mean_rgb(img);
                for c in 0..3 {
                    let want = exp_page["mean_rgb"][c].as_f64().unwrap();
                    let diff = (mean[c] - want).abs();
                    max_mean_diff = max_mean_diff.max(diff);
                    assert!(
                        diff <= 4.0,
                        "{name}/{case_name} page {idx}: mean_rgb[{c}] got {} want {want}",
                        mean[c]
                    );
                }
                // 5x5 sample RGB: tolerance 16 per channel
                let samples = samples_5x5(img);
                let exp_samples = exp_page["samples_5x5"].as_array().unwrap();
                assert_eq!(samples.len(), exp_samples.len());
                for (si, got) in samples.iter().enumerate() {
                    for c in 0..3 {
                        let want = exp_samples[si][c].as_u64().unwrap() as i32;
                        let diff = (got[c] as i32 - want).abs();
                        max_sample_diff = max_sample_diff.max(diff);
                        assert!(
                            diff <= 16,
                            "{name}/{case_name} page {idx} sample {si} c{c}: got {} want {want} (diff {diff})",
                            got[c]
                        );
                    }
                }
            }
        }
    }
    println!(
        "pdf pixel tolerance observed: max_mean_diff={max_mean_diff:.3} (limit 4.0), max_sample_diff={max_sample_diff} (limit 16)"
    );
}

#[test]
fn zip_and_pdf_scan_fields_match_python_baseline() {
    let root = repo_root();
    let doc = baseline();
    let target = target();
    for (rel, exp) in doc["scan"].as_object().expect("scan map") {
        let path = root.join(rel);
        let info = scan(&path, Some(&target));
        let got = scan_fields(&info);
        for (key, exp_val) in exp.as_object().expect("scan fields") {
            let got_val = &got[&key.as_str()];
            // Node 26: corrupted-PDF scan error equals the Python baseline.
            assert_eq!(
                got_val, exp_val,
                "{rel}: scan field {key} mismatch (got {got_val}, want {exp_val})"
            );
            if key == "err" && rel.ends_with("not_pdf.pdf") {
                let text = got_val.as_str().unwrap();
                assert!(!text.contains('\n'), "{rel}: err must be one line: {text}");
                assert!(
                    !text.contains("PdfiumLibraryInternalError"),
                    "{rel}: raw binding debug leaked: {text}"
                );
            }
        }
    }
}

#[test]
fn kf8_gate_and_missing_calibre_match_python() {
    let files = vec![
        PathBuf::from("a.epub"),
        PathBuf::from("b.mobi"),
        PathBuf::from("c.azw3"),
    ];
    assert_eq!(kf8_gate(&files, true, false), Kf8Gate::Proceed);
    assert_eq!(
        kf8_gate(&files, false, false),
        Kf8Gate::NeedsCalibre { count: 2 }
    );
    assert_eq!(
        kf8_gate(&files, false, true),
        Kf8Gate::SkipKf8 {
            files: vec![PathBuf::from("b.mobi"), PathBuf::from("c.azw3")]
        }
    );

    let doc = baseline();
    let exp = &doc["kf8"]["missing_result"];
    let target = target();
    let opts = options_for_case(&doc["cases"]["default"]);
    let mut logs: Vec<String> = Vec::new();
    let res = process_kf8_with_calibre(
        Path::new("whatever.mobi"),
        Path::new("out.mobi"),
        &target,
        &opts,
        None,
        &mut |m| logs.push(m.to_owned()),
    );
    assert_eq!(res.ok, exp["ok"].as_bool().unwrap());
    assert_eq!(res.msg, exp["msg"].as_str().unwrap());
    assert_eq!(res.msg, CALIBRE_MISSING_MSG);
    assert_eq!(
        res.msg,
        "需要 Calibre：请在设置里指定 ebook-convert.exe，或先手动转成 EPUB 再处理"
    );
    assert_eq!(res.done, 0);
    assert_eq!(res.skipped, 0);
    assert!(logs.is_empty());
}

#[test]
fn kf8_success_and_error_paths_with_calibre() {
    let Some(calibre) = env_tools::find_calibre(None) else {
        eprintln!("SKIP: Calibre not found; skipping KF8 round-trip success test");
        return;
    };
    let doc = baseline();
    let root = repo_root();
    let target = target();
    let opts = options_for_case(&doc["cases"]["default"]);
    let src = root.join("fixtures/kf8/sample.mobi");
    let exp = &doc["kf8"]["success_result"];

    let td = TempDir::new("kf8_ok");
    let dst = td.path().join("out.mobi");
    let mut logs: Vec<String> = Vec::new();
    let res = process_kf8(&src, &dst, &target, &opts, |m| logs.push(m.to_owned()));
    assert_eq!(res.ok, exp["ok"].as_bool().unwrap(), "kf8 success ok");
    assert_eq!(res.msg, exp["msg"].as_str().unwrap(), "kf8 success msg");
    assert_eq!(
        res.done,
        exp["done"].as_u64().unwrap() as usize,
        "kf8 success done"
    );
    assert_eq!(
        res.skipped,
        exp["skipped"].as_u64().unwrap() as usize,
        "kf8 success skipped"
    );
    let exp_logs: Vec<String> = exp["logs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_owned())
        .collect();
    assert_eq!(logs, exp_logs, "kf8 success logs");
    assert!(dst.is_file() && dst.metadata().unwrap().len() > 0);
    // no temp leftovers beside the destination
    let siblings: Vec<String> = fs::read_dir(td.path())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert!(
        siblings.iter().all(|n| !n.contains("mrz_tmp")),
        "temp leftovers: {siblings:?}"
    );

    // output scan fields (n_img / dims / verdict) match Python baseline
    let out_scan = scan(&dst, Some(&target));
    let got = scan_fields(&out_scan);
    for (key, exp_val) in exp["output_scan"].as_object().unwrap() {
        assert_eq!(
            &got[&key.as_str()],
            exp_val,
            "kf8 output scan field {key} mismatch"
        );
    }

    // Error branches with the real Calibre: empty and garbage MOBI files fail
    // readably, leave no output/temp files, and never panic.
    for (tag, content) in [("empty", &b""[..]), ("garbage", &b"not a mobi file\n"[..])] {
        let td_err = TempDir::new(&format!("kf8_{tag}"));
        let bad = td_err.path().join("bad.mobi");
        fs::write(&bad, content).unwrap();
        let out = td_err.path().join("out.mobi");
        let mut err_logs: Vec<String> = Vec::new();
        let r = process_kf8(&bad, &out, &target, &opts, |m| err_logs.push(m.to_owned()));
        assert!(!r.ok, "{tag}: expected failure");
        assert!(!r.msg.trim().is_empty(), "{tag}: readable message");
        assert!(!out.exists(), "{tag}: no output written");
        let names: Vec<String> = fs::read_dir(td_err.path())
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert!(
            names.iter().all(|n| !n.contains("mrz_tmp")),
            "{tag}: temp leftovers: {names:?}"
        );
        assert_eq!(r.done, 0);
    }

    // Forged Calibre path: graceful readable error, no leftovers.
    let td_fake = TempDir::new("kf8_fakecal");
    let out = td_fake.path().join("out.mobi");
    let mut fake_logs: Vec<String> = Vec::new();
    let r = process_kf8_with_calibre(
        &src,
        &out,
        &target,
        &opts,
        Some("Z:/definitely-no-such-dir/ebook-convert.exe"),
        &mut |m| fake_logs.push(m.to_owned()),
    );
    assert!(!r.ok);
    assert!(!r.msg.trim().is_empty());
    assert!(!out.exists());
    assert!(!td_fake.path().join("out.mrz_tmp.mobi").exists());

    // Explicit valid Calibre path override takes precedence over config resolution.
    let td_explicit = TempDir::new("kf8_explicit");
    let out2 = td_explicit.path().join("out.mobi");
    let r2 = process_kf8_with_calibre(&src, &out2, &target, &opts, Some(&calibre), &mut |_| {});
    assert!(r2.ok, "explicit calibre path must succeed: {}", r2.msg);
    assert!(out2.is_file());
}
