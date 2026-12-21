//! Nodes 17–18: synthetic edge fixtures + real-corpus unrecognized oracle.
//!
//! Baseline: `tools/oracle/baselines/novel_edges.json` (built from
//! `fixtures/novel_edges/*.epub` via `build_novel_edges.py` +
//! `export_novel_edges.py`) and `tools/oracle/baselines/novel_paths.json`
//! (`export_novel_paths.py`).
//!
//! Default tests cover the four synthetic fixtures (scan, two processing
//! passes, `page_used` sharing, `need` vs `done`, percent/case/backslash
//! refs, OPF-only covers, unrecognized + macOS junk). `#[ignore]` tests scan
//! the real 513-unrecognized book in `日轻翻译` and the top-10 unrecognized
//! books in `项目测试样本`.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs::{self, File};
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use mrz_core::comic::Options;
use mrz_core::image_probe::img_size_bytes;
use mrz_core::novel::NovelTarget;
use mrz_core::novel_process::process_epub_novel;
use mrz_core::novel_rewrite::xml_ok;
use mrz_core::novel_scan::{scan_novel, NovelScanInfo};
use sha2::{Digest, Sha256};
use zip::ZipArchive;

const EDGES: &str = include_str!("../../../tools/oracle/baselines/novel_edges.json");
const PATHS: &str = include_str!("../../../tools/oracle/baselines/novel_paths.json");
const TEXT_EXTS: &[&str] = &[".html", ".xhtml", ".htm", ".css"];
const PAGE_EXTS: &[&str] = &[".xhtml", ".html", ".htm"];

static COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let p =
            std::env::temp_dir().join(format!("mrz_nedge_{}_{}_{}", std::process::id(), tag, n));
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

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
}

fn target() -> NovelTarget {
    NovelTarget::new(1440, 1920, 1300, true, 1)
}

fn opts() -> Options {
    let mut o = Options::new("spline", 2);
    o.workers = 1;
    o.ffmpeg = None;
    o.calibre = None;
    o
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

fn sha256_file(path: &Path) -> String {
    sha256_hex(&fs::read(path).expect("read fixture"))
}

struct OutDigest {
    entries: Vec<String>,
    text_sha256: BTreeMap<String, String>,
    image_dims: BTreeMap<String, Option<(u32, u32)>>,
    invalid_xml: Vec<String>,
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
    let mut invalid_xml = Vec::new();
    for n in &names {
        let mut e = archive.by_name(n).expect("by name");
        let mut data = Vec::new();
        e.read_to_end(&mut data).expect("read entry");
        let low = n.to_lowercase();
        if TEXT_EXTS.iter().any(|x| low.ends_with(x)) {
            text_sha256.insert(n.clone(), sha256_hex(&data));
            if PAGE_EXTS.iter().any(|x| low.ends_with(x)) {
                match std::str::from_utf8(&data) {
                    Ok(t) if xml_ok(t) => {}
                    _ => invalid_xml.push(n.clone()),
                }
            }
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
        invalid_xml,
    }
}

fn compare_scan(info: &NovelScanInfo, exp: &serde_json::Value, label: &str) -> Vec<String> {
    let mut diffs = Vec::new();
    let pairs = [
        ("page", info.page, "page"),
        ("mixed", info.mixed, "mixed"),
        ("text", info.text, "text"),
        ("need", info.need, "need"),
        ("unrecognized", info.unrecognized, "unrecognized"),
    ];
    for (name, got, key) in pairs {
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

fn compare_result(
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

fn compare_digest(got: &OutDigest, exp: &serde_json::Value, label: &str) -> Vec<String> {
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
            "{label}: entries mismatch (got {} / want {})",
            got.entries.len(),
            want_entries.len()
        ));
    }
    let want_text = exp["text_sha256"].as_object().cloned().unwrap_or_default();
    if got.text_sha256.len() != want_text.len() {
        diffs.push(format!(
            "{label}: text file count got {}, want {}",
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
    if !got.invalid_xml.is_empty() {
        diffs.push(format!(
            "{label}: output pages failing xml_ok: {:?}",
            got.invalid_xml
        ));
    }
    diffs
}

fn edge_entry<'a>(baseline: &'a serde_json::Value, name: &str) -> &'a serde_json::Value {
    &baseline["fixtures"][name]
}

#[test]
fn edge_fixtures_scan_process_and_idempotent_match_python() {
    let root = repo_root();
    let baseline: serde_json::Value = serde_json::from_str(EDGES).expect("parse novel_edges");
    let target = target();
    let opts = opts();
    let mut all_diffs: Vec<String> = Vec::new();
    let mut checked = 0usize;

    for (name, exp) in baseline["fixtures"].as_object().expect("fixtures") {
        let src = root.join("fixtures/novel_edges").join(name);
        assert!(src.is_file(), "missing edge fixture {name}");
        let want_sha = exp["sha256"].as_str().unwrap_or("");
        if sha256_file(&src) != want_sha {
            all_diffs.push(format!("{name}: fixture sha256 changed"));
        }

        let scan = scan_novel(&src, &target);
        all_diffs.extend(compare_scan(&scan, &exp["scan"], &format!("{name}/scan")));

        let td = TempDir::new("edge");
        let out1 = td.path().join("out1.epub");
        let mut logs1 = Vec::new();
        let r1 = process_epub_novel(&src, &out1, &target, &opts, |m| logs1.push(m.to_owned()));
        all_diffs.extend(compare_result(
            &r1,
            &logs1,
            &exp["run1"],
            &format!("{name}/run1"),
        ));
        if out1.is_file() {
            let d1 = digest_output(&out1);
            all_diffs.extend(compare_digest(&d1, &exp["run1"], &format!("{name}/run1")));
            let s1 = scan_novel(&out1, &target);
            all_diffs.extend(compare_scan(
                &s1,
                &exp["out1_scan"],
                &format!("{name}/out1_scan"),
            ));

            let out2 = td.path().join("out2.epub");
            let mut logs2 = Vec::new();
            let r2 = process_epub_novel(&out1, &out2, &target, &opts, |m| logs2.push(m.to_owned()));
            all_diffs.extend(compare_result(
                &r2,
                &logs2,
                &exp["run2"],
                &format!("{name}/run2"),
            ));
            let d2 = digest_output(&out2);
            if d1.entries != d2.entries
                || d1.text_sha256 != d2.text_sha256
                || d1.image_dims != d2.image_dims
            {
                all_diffs.push(format!("{name}: second run changed output content"));
            }
            if fs::read(&out1).ok() != fs::read(&out2).ok() {
                all_diffs.push(format!(
                    "{name}: second run output bytes differ (expected deterministic)"
                ));
            }
            let s2 = scan_novel(&out2, &target);
            all_diffs.extend(compare_scan(
                &s2,
                &exp["out2_scan"],
                &format!("{name}/out2_scan"),
            ));
            if s1.need != 0 {
                all_diffs.push(format!("{name}: out1 scan.need={} (expected 0)", s1.need));
            }
        }
        let leftovers: Vec<String> = fs::read_dir(td.path())
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.contains("mrz_tmp") || n.ends_with(".tmp"))
            .collect();
        if !leftovers.is_empty() {
            all_diffs.push(format!("{name}: temp leftovers {leftovers:?}"));
        }
        checked += 1;
    }
    assert_eq!(checked, 4, "expected 4 edge fixtures");
    assert!(
        all_diffs.is_empty(),
        "{} edge fixture differences:\n{}",
        all_diffs.len(),
        all_diffs.join("\n")
    );
}

#[test]
fn edge_duplicates_two_pass_page_used_need_vs_done() {
    let root = repo_root();
    let baseline: serde_json::Value = serde_json::from_str(EDGES).expect("parse novel_edges");
    let exp = edge_entry(&baseline, "edge_duplicates.epub");
    let src = root.join("fixtures/novel_edges/edge_duplicates.epub");
    let target = target();
    let opts = opts();

    let scan = scan_novel(&src, &target);
    assert_eq!(
        (
            scan.page,
            scan.mixed,
            scan.text,
            scan.need,
            scan.unrecognized
        ),
        (1, 2, 0, 4, 0),
        "scan counts (need counts references before dedupe)"
    );
    assert_eq!(exp["scan"]["need"].as_u64(), Some(4));
    assert_eq!(exp["need_eq_done"].as_bool(), Some(false));

    let td = TempDir::new("dup");
    let out1 = td.path().join("out1.epub");
    let mut logs1 = Vec::new();
    let r1 = process_epub_novel(&src, &out1, &target, &opts, |m| logs1.push(m.to_owned()));
    assert!(r1.ok);
    assert_eq!(r1.msg, "完成");
    assert_eq!(r1.done, 2, "unique image files processed");
    assert_eq!(r1.skipped, 0);
    assert!(logs1[0].contains("插图页 1（旋转 1）"));
    assert!(logs1[0].contains("混排页 2（内嵌图 3）"));
    assert_eq!(r1.done + 2, scan.need as usize, "raw jobs 4 -> deduped 2");

    let d1 = digest_output(&out1);
    assert_eq!(
        d1.image_dims.get("OEBPS/Images/shared.png"),
        Some(&Some((960, 1920)))
    );
    assert_eq!(
        d1.image_dims.get("OEBPS/Images/inline.png"),
        Some(&Some((1300, 1625)))
    );
    let s1 = scan_novel(&out1, &target);
    assert_eq!(s1.need, 0);

    let out2 = td.path().join("out2.epub");
    let mut logs2 = Vec::new();
    let r2 = process_epub_novel(&out1, &out2, &target, &opts, |m| logs2.push(m.to_owned()));
    assert!(r2.ok);
    assert_eq!(r2.done, 0);
    assert_eq!(r2.msg, "已适配，无需处理");
    assert!(logs2[0].contains("混排页 2（内嵌图 0）"));
    assert_eq!(fs::read(&out1).unwrap(), fs::read(&out2).unwrap());
    assert_eq!(scan_novel(&out2, &target).need, 0);
}

#[test]
fn edge_paths_percent_case_backslash_and_unrecognized() {
    let root = repo_root();
    let src = root.join("fixtures/novel_edges/edge_paths.epub");
    let target = target();
    let opts = opts();
    let scan = scan_novel(&src, &target);
    assert_eq!(
        (
            scan.page,
            scan.mixed,
            scan.text,
            scan.need,
            scan.unrecognized
        ),
        (2, 1, 1, 3, 1)
    );

    let td = TempDir::new("paths");
    let out = td.path().join("out.epub");
    let mut logs = Vec::new();
    let res = process_epub_novel(&src, &out, &target, &opts, |m| logs.push(m.to_owned()));
    assert!(res.ok);
    assert_eq!(res.done, 3);
    assert_eq!(res.skipped, 0);
    assert!(logs[0].contains("插图页 2（旋转 1）"));
    assert!(logs[0].contains("混排页 1（内嵌图 1）"));
    assert!(logs[0].contains("文字页 1"));

    let d = digest_output(&out);
    // Percent-encoded + case-mismatched Chinese name: page rotation 2:1 -> 960x1920
    assert_eq!(
        d.image_dims.get("OEBPS/Images/初音 ミク.png"),
        Some(&Some((960, 1920)))
    );
    // Uppercase .JPG referenced as lowercase + #fragment: portrait fit -> 1280x1920
    assert_eq!(
        d.image_dims.get("OEBPS/Images/cover.jpg"),
        Some(&Some((1280, 1920)))
    );
    // Backslash + %20 path in mixed page: column fit 1300x975
    assert_eq!(
        d.image_dims.get("OEBPS/Images/back cover.jpg"),
        Some(&Some((1300, 975)))
    );
    // Icon below MIN_SIDE / unreferenced extra stay untouched; junk kept
    assert_eq!(
        d.image_dims.get("OEBPS/Images/icon.png"),
        Some(&Some((300, 200)))
    );
    assert_eq!(
        d.image_dims.get("OEBPS/Images/extra_unused.png"),
        Some(&Some((500, 500)))
    );
    assert!(d.entries.iter().any(|n| n == "OEBPS/Images/._junk.png"));
    assert!(d.entries.iter().any(|n| n.starts_with("__MACOSX/")));
    assert!(d.entries.iter().any(|n| n == "OEBPS/Text/p4.xhtml"));

    let s1 = scan_novel(&out, &target);
    assert_eq!(s1.unrecognized, 1);
    assert_eq!(s1.need, 0);
}

#[test]
fn edge_opf_only_covers_are_claimed_and_processed() {
    let root = repo_root();
    let target = target();
    let opts = opts();
    for (name, cover) in [
        ("edge_opf_meta.epub", "OEBPS/Images/cover_img.png"),
        ("edge_opf_prop.epub", "OEBPS/Images/prop_cover.png"),
    ] {
        let src = root.join("fixtures/novel_edges").join(name);
        let scan = scan_novel(&src, &target);
        assert_eq!(
            (
                scan.page,
                scan.mixed,
                scan.text,
                scan.need,
                scan.unrecognized
            ),
            (0, 0, 1, 1, 1),
            "{name} scan"
        );
        let td = TempDir::new("cover");
        let out = td.path().join("out.epub");
        let mut logs = Vec::new();
        let res = process_epub_novel(&src, &out, &target, &opts, |m| logs.push(m.to_owned()));
        assert!(res.ok, "{name}");
        assert_eq!(res.done, 1, "{name} cover job");
        assert!(logs[0].contains("封面 1"), "{name} log: {}", logs[0]);
        assert!(logs[0].contains("文字页 1"));
        let d = digest_output(&out);
        assert_eq!(
            d.image_dims.get(cover),
            Some(&Some((960, 1920))),
            "{name} cover rot+fit"
        );
        assert_eq!(
            d.image_dims.get("OEBPS/Images/unused.png"),
            Some(&Some((500, 500))),
            "{name} unused stays untouched"
        );
        let s1 = scan_novel(&out, &target);
        assert_eq!((s1.need, s1.unrecognized), (0, 1), "{name} out scan");
    }
}

#[test]
#[ignore = "reads the external 日轻翻译 corpus book with 513 unrecognized images; run with --ignored"]
fn real_513_unrecognized_book_matches_python_oracle() {
    let baseline: serde_json::Value = serde_json::from_str(PATHS).expect("parse novel_paths");
    let light = &baseline["light_corpus_513"];
    let root = std::env::var("MRZ_LIGHT_CORPUS_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(r"D:\workspace\日轻翻译"));
    let src = root.join(light["file"].as_str().unwrap_or(""));
    assert!(src.is_file(), "missing 513 corpus book: {}", src.display());
    let scan = scan_novel(&src, &target());
    let diffs = compare_scan(&scan, &light["scan"], "513-book");
    println!(
        "513 book scan: page={} mixed={} text={} need={} unrecognized={} err={:?}",
        scan.page, scan.mixed, scan.text, scan.need, scan.unrecognized, scan.err
    );
    assert!(
        diffs.is_empty(),
        "513-book scan mismatch:\n{}",
        diffs.join("\n")
    );
    assert_eq!(scan.unrecognized, 513);
}

#[test]
#[ignore = "scans the top-10 unrecognized books in 项目测试样本; run with --ignored"]
fn real_top_unrecognized_books_match_python_oracle() {
    let baseline: serde_json::Value = serde_json::from_str(PATHS).expect("parse novel_paths");
    let corpus = std::env::var("MRZ_CORPUS_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(r"D:\workspace\项目测试样本"));
    let target = target();
    let mut checked = 0usize;
    let mut diffs = Vec::new();
    for item in baseline["top_unrecognized_books"]
        .as_array()
        .expect("top_unrecognized_books")
    {
        let rel = item["file"].as_str().unwrap_or("");
        let src = corpus.join(rel);
        assert!(src.is_file(), "missing corpus book: {}", src.display());
        let scan = scan_novel(&src, &target);
        diffs.extend(compare_scan(&scan, &item["scan"], rel));
        checked += 1;
    }
    println!("top unrecognized books checked: {checked}");
    assert_eq!(checked, 10);
    assert!(
        diffs.is_empty(),
        "{} top-unrecognized mismatches:\n{}",
        diffs.len(),
        diffs.join("\n")
    );
}
