//! Node 9: comic scan parity with the Python oracle.
//!
//! 1. All 15 synthetic fixture EPUBs against `fixtures/manifest.json`
//!    (`expected.comic` produced by `resize_core.scan(path, Target(1440,1920))`).
//! 2. ZIP / CBZ / corrupt archives and a synthetic PDB (MOBI/KF8) built in temp.
//! 3. `scan_paths` parallel (2 threads) equals sequential results.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use mrz_core::comic::Target;
use mrz_core::comic_scan::{scan, scan_paths, ScanInfo};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

const MANIFEST: &str = include_str!("../../../fixtures/manifest.json");

static COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("mrz_node9_{}_{}_{}", std::process::id(), tag, n));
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

fn target() -> Target {
    Target::new(1440, 1920)
}

#[test]
fn fixture_epubs_match_python_scan_baseline() {
    let root = repo_root();
    let doc: serde_json::Value = serde_json::from_str(MANIFEST).expect("manifest json");
    let epubs = doc["epubs"].as_array().expect("epubs array");
    assert_eq!(epubs.len(), 15);
    for entry in epubs {
        let id = entry["id"].as_str().expect("id");
        let path = root.join(entry["path"].as_str().expect("path"));
        let exp = &entry["expected"]["comic"];
        let info = scan(&path, Some(&target()));
        assert_eq!(
            info.n_img,
            exp["n_img"].as_u64().expect("n_img"),
            "{id}: n_img"
        );
        assert_eq!(
            info.h_med,
            exp["h_med"].as_u64().expect("h_med"),
            "{id}: h_med"
        );
        assert_eq!(
            info.h_min,
            exp["h_min"].as_u64().expect("h_min"),
            "{id}: h_min"
        );
        assert_eq!(
            info.h_max,
            exp["h_max"].as_u64().expect("h_max"),
            "{id}: h_max"
        );
        assert_eq!(
            info.w_med,
            exp["w_med"].as_u64().expect("w_med"),
            "{id}: w_med"
        );
        assert_eq!(
            info.chars,
            exp["chars"].as_u64().expect("chars"),
            "{id}: chars"
        );
        assert_eq!(info.kind, exp["kind"].as_str().expect("kind"), "{id}: kind");
        assert_eq!(
            info.verdict,
            exp["verdict"].as_str().expect("verdict"),
            "{id}: verdict"
        );
        assert_eq!(info.err, exp["err"].as_str().expect("err"), "{id}: err");

        // Without a target: no verdict except 文字版 for text books (Python scan(None)).
        let no_target = scan(&path, None);
        let expect_v = if exp["kind"].as_str() == Some("text") {
            "文字版"
        } else {
            ""
        };
        assert_eq!(no_target.verdict, expect_v, "{id}: verdict without target");
        assert_eq!(no_target.err, info.err, "{id}: err without target");
    }
}

#[test]
fn scan_paths_parallel_equals_sequential() {
    let root = repo_root();
    let doc: serde_json::Value = serde_json::from_str(MANIFEST).expect("manifest json");
    let paths: Vec<PathBuf> = doc["epubs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| root.join(e["path"].as_str().unwrap()))
        .collect();
    let t = target();
    let sequential: Vec<ScanInfo> = paths.iter().map(|p| scan(p, Some(&t))).collect();
    let parallel = scan_paths(&paths, Some(&t), 2);
    assert_eq!(sequential, parallel);
    let one_thread = scan_paths(&paths, Some(&t), 1);
    assert_eq!(sequential, one_thread);
}

fn write_zip(path: &Path, entries: &[(&str, &[u8])], deflated: bool) {
    let file = fs::File::create(path).expect("create zip");
    let mut zw = ZipWriter::new(file);
    let opts = SimpleFileOptions::default().compression_method(if deflated {
        CompressionMethod::Deflated
    } else {
        CompressionMethod::Stored
    });
    for (name, data) in entries {
        zw.start_file(*name, opts).expect("start entry");
        zw.write_all(data).expect("write entry");
    }
    zw.finish().expect("finish zip");
}

#[test]
fn zip_and_cbz_scan_images_only() {
    let root = repo_root();
    let png = fs::read(root.join("fixtures/images/sample_png_640x480.png")).unwrap();
    let jpg = fs::read(root.join("fixtures/images/sample_jpg_641x481.jpg")).unwrap();
    let webp = fs::read(root.join("fixtures/images/sample_webp_642x482.webp")).unwrap();
    let td = TempDir::new("zipscan");

    for (name, deflated) in [("book.cbz", false), ("book.zip", true)] {
        let p = td.path().join(name);
        write_zip(
            &p,
            &[
                ("Images/a.png", &png),
                ("Images/b.jpg", &jpg),
                ("Images/c.WEBP", &webp),
                ("notes.txt", b"not an image"),
                ("OEBPS/Text/p1.xhtml", b"<p>text ignored by scan_zip</p>"),
            ],
            deflated,
        );
        let info = scan(&p, Some(&target()));
        assert_eq!(
            info.ext,
            if name.ends_with(".cbz") {
                ".cbz"
            } else {
                ".zip"
            }
        );
        assert_eq!(info.n_img, 3, "{name}");
        assert_eq!(
            (info.h_med, info.h_min, info.h_max),
            (481, 480, 482),
            "{name}"
        );
        assert_eq!(info.w_med, 641, "{name}");
        assert_eq!(info.chars, 0, "{name}: zip scan does not count text");
        assert_eq!(info.kind, "comic", "{name}");
        assert_eq!(info.err, "", "{name}");
        // plan(641,481) -> (1440,1082); not point-perfect, needs upscale
        assert_eq!(info.verdict, "需放大", "{name}");
    }

    // archive without images
    let noimg = td.path().join("noimg.cbz");
    write_zip(&noimg, &[("a.txt", b"hello")], false);
    let info = scan(&noimg, Some(&target()));
    assert_eq!(info.err, "包内没有图片");
    assert_eq!(info.verdict, "读取失败");

    // corrupt cbz -> same Python error text as corrupt epub
    let bad = td.path().join("bad.cbz");
    fs::write(&bad, b"definitely not a zip").unwrap();
    let info = scan(&bad, Some(&target()));
    assert_eq!(info.err, "File is not a zip file");
    assert_eq!(info.verdict, "读取失败");
}

fn kf8_record0(first_image: Option<u32>) -> Vec<u8> {
    let mut rec0 = vec![0u8; 256];
    rec0[16..20].copy_from_slice(b"MOBI");
    if let Some(v) = first_image {
        rec0[16 + 0x6C..16 + 0x6C + 4].copy_from_slice(&v.to_be_bytes());
    }
    rec0
}

/// Minimal PDB container: 78-byte header (record count at 76) + n*8 offset
/// table (4-byte BE offset) + concatenated records.
fn build_pdb(records: &[Vec<u8>]) -> Vec<u8> {
    let n = records.len();
    let table_len = 78 + n * 8;
    let mut out = vec![0u8; table_len];
    out[76..78].copy_from_slice(&(n as u16).to_be_bytes());
    let mut cur = table_len;
    for (i, rec) in records.iter().enumerate() {
        let off = cur as u32;
        out[78 + i * 8..78 + i * 8 + 4].copy_from_slice(&off.to_be_bytes());
        cur += rec.len();
    }
    for rec in records {
        out.extend_from_slice(rec);
    }
    out
}

#[test]
fn kf8_pdb_scan_matches_python_rules() {
    let root = repo_root();
    let jpg = fs::read(root.join("fixtures/images/sample_jpg_641x481.jpg")).unwrap();
    let png = fs::read(root.join("fixtures/images/sample_png_640x480.png")).unwrap();
    let td = TempDir::new("kf8");

    // MOBI header first_image = 2 -> skip text record 1, scan records 2 & 3
    let pdb = build_pdb(&[
        kf8_record0(Some(2)),
        b"text record".to_vec(),
        jpg.clone(),
        png.clone(),
    ]);
    let p = td.path().join("book.mobi");
    fs::write(&p, &pdb).unwrap();
    let info = scan(&p, Some(&target()));
    assert_eq!(info.err, "");
    assert_eq!(info.n_img, 2);
    assert_eq!((info.h_med, info.h_min, info.h_max), (481, 480, 481));
    assert_eq!(info.w_med, 641);
    assert_eq!(info.kind, "comic");
    assert_eq!(info.note, "MOBI/KF8，处理时经 Calibre 转 EPUB 往返");
    assert_eq!(info.verdict, "需放大");

    // No MOBI marker -> first_image defaults to 1 (record 1 is the JPEG)
    let pdb2 = build_pdb(&[kf8_record0(None), jpg.clone()]);
    let p2 = td.path().join("plain.azw3");
    fs::write(&p2, &pdb2).unwrap();
    let info2 = scan(&p2, Some(&target()));
    assert_eq!(info2.err, "");
    assert_eq!(info2.n_img, 1);
    assert_eq!((info2.h_med, info2.w_med), (481, 641));
    assert_eq!(info2.kind, "comic");
    assert_eq!(info2.verdict, "需放大");

    // text-only records -> no image records
    let pdb3 = build_pdb(&[kf8_record0(None), b"only text here".to_vec()]);
    let p3 = td.path().join("textonly.mobi");
    fs::write(&p3, &pdb3).unwrap();
    let info3 = scan(&p3, Some(&target()));
    assert_eq!(info3.err, "未找到图片记录（可能是纯文字书）");
    assert_eq!(info3.verdict, "读取失败");
}
