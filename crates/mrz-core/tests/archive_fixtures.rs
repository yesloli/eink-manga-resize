//! Node 6: ZIP/EPUB read-write checks against the synthetic fixtures.
//!
//! Covers: roundtrip structure equivalence for every valid fixture EPUB,
//! mimetype stored-first, macOS junk skipping, atomic pack (temp removed),
//! readable errors for corrupt archives, container.xml / OPF parsing.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use mrz_core::image_probe::img_size_bytes;
use mrz_core::zip_epub::{
    extract_all, is_macos_junk, pack_epub, pack_zip, read_entry, read_entry_names, EpubBook,
    EPUB_MIMETYPE,
};
use zip::{CompressionMethod, ZipArchive};

const MANIFEST: &str = include_str!("../../../fixtures/manifest.json");

static COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("mrz_node6_{}_{}_{}", std::process::id(), tag, n));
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

fn manifest() -> serde_json::Value {
    serde_json::from_str(MANIFEST).expect("manifest json")
}

/// Read every entry of a zip (including junk) for byte-level comparison.
fn read_all_entries(path: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut archive = ZipArchive::new(File::open(path).expect("open zip")).expect("parse zip");
    let names: Vec<String> = archive
        .file_names()
        .map(|n| n.expect("entry name").into_owned())
        .collect();
    let mut out = BTreeMap::new();
    for name in names {
        let mut entry = archive.by_name(&name).expect("entry by name");
        if entry.is_dir() {
            continue;
        }
        let mut buf = Vec::new();
        std::io::Read::read_to_end(&mut entry, &mut buf).expect("read entry");
        out.insert(name, buf);
    }
    out
}

#[test]
fn epub_fixtures_roundtrip_structure_preserved() {
    let root = repo_root();
    let doc = manifest();
    let entries = doc["epubs"].as_array().expect("epubs array");
    let mut checked = 0usize;

    for entry in entries {
        let id = entry["id"].as_str().expect("id");
        if id == "ep13_truncated" || id == "ep14_not_zip" {
            continue;
        }
        let src = root.join(entry["path"].as_str().expect("path"));
        let original = read_all_entries(&src);
        let original_names: Vec<String> = original.keys().cloned().collect();

        // --- extract (junk skipped) ---
        let rt = TempDir::new(id);
        let work = rt.path().join("work");
        let extracted = extract_all(&src, &work).expect("extract_all");
        assert!(
            extracted.iter().all(|n| !is_macos_junk(n)),
            "{id}: junk leaked into extracted names"
        );
        for junk in original_names.iter().filter(|n| is_macos_junk(n)) {
            assert!(
                !work.join(junk).exists(),
                "{id}: junk file {junk} should not be extracted"
            );
        }

        // --- pack as EPUB ---
        let dst = rt.path().join("out.epub");
        pack_epub(&work, &dst).expect("pack_epub");
        assert!(
            !rt.path().join("out.epub.mrz_tmp").exists(),
            "{id}: temp file left behind"
        );

        // mimetype must be first and STORED with canonical payload
        {
            let mut archive = ZipArchive::new(File::open(&dst).unwrap()).unwrap();
            {
                let first = archive.by_index(0).expect("first entry");
                assert_eq!(first.name().unwrap().as_ref(), "mimetype", "{id}");
                assert_eq!(
                    first.compression(),
                    CompressionMethod::Stored,
                    "{id}: mimetype must be stored"
                );
            }
            let mut first = archive.by_name("mimetype").expect("mimetype readable");
            let mut mime = Vec::new();
            std::io::Read::read_to_end(&mut first, &mut mime).unwrap();
            assert_eq!(mime, EPUB_MIMETYPE, "{id}: mimetype payload");
        }

        // other non-junk entries: same set (case-insensitively on Windows) and same bytes
        let packed = read_all_entries(&dst);
        let mut packed_other: Vec<String> = packed
            .keys()
            .filter(|n| n.as_str() != "mimetype")
            .cloned()
            .collect();
        let mut expected_other: Vec<String> = original_names
            .iter()
            .filter(|n| !is_macos_junk(n) && n.as_str() != "mimetype")
            .cloned()
            .collect();
        packed_other.sort();
        expected_other.sort();
        assert_eq!(
            packed_other.len(),
            expected_other.len(),
            "{id}: entry count mismatch"
        );
        // Windows NTFS is case-insensitive: ep05 intentionally contains both
        // `OEBPS/images/cover.jpg` and `OEBPS/Images/初音.png`, which collapse to
        // one directory on disk. Compare entry identity case-insensitively and
        // require identical bytes.
        let mut packed_by_lower: BTreeMap<String, (String, Vec<u8>)> = BTreeMap::new();
        for name in &packed_other {
            packed_by_lower.insert(
                name.to_lowercase(),
                (name.clone(), packed.get(name).cloned().unwrap_or_default()),
            );
        }
        for name in &expected_other {
            let lower = name.to_lowercase();
            let (packed_name, packed_bytes) = packed_by_lower
                .get(&lower)
                .unwrap_or_else(|| panic!("{id}: missing entry {name}"));
            assert_eq!(
                packed_bytes,
                original.get(name).unwrap(),
                "{id}: payload mismatch for {name} (packed as {packed_name})"
            );
            if packed_name != name {
                assert_eq!(
                    id, "ep05_case_percent",
                    "{id}: only the case-collision fixture may differ in case"
                );
            }
        }

        // re-open with EpubBook
        let book = EpubBook::open(&dst).expect("reopen packed epub");
        let names = book.entry_names().expect("entry_names");
        assert_eq!(names.first().map(String::as_str), Some("mimetype"));
        assert!(names.contains(&"mimetype".to_owned()));

        // read_entry helper on packed archive
        assert_eq!(
            read_entry(&dst, "mimetype").unwrap(),
            EPUB_MIMETYPE,
            "{id}: read_entry mimetype"
        );
        checked += 1;
    }

    assert_eq!(
        checked, 13,
        "expected 13 valid fixture epubs (12 valid + empty zip)"
    );
}

#[test]
fn pack_epub_skips_macos_junk_and_is_stored_first() {
    // ep08 carries __MACOSX/._orphan1.gif and OEBPS/Images/._orphan2.webp
    let src = repo_root().join("fixtures/epubs/ep08_unrecognized_and_junk.epub");
    let original = read_all_entries(&src);
    assert!(original.keys().any(|n| is_macos_junk(n)));

    let rt = TempDir::new("junk");
    let work = rt.path().join("work");
    extract_all(&src, &work).unwrap();
    let dst = rt.path().join("out.epub");
    pack_epub(&work, &dst).unwrap();

    let packed = read_all_entries(&dst);
    assert!(
        packed.keys().all(|n| !is_macos_junk(n)),
        "junk must be skipped"
    );
    assert!(packed.contains_key("OEBPS/Images/orphan1.gif"));
    assert!(packed.contains_key("OEBPS/Images/orphan2.webp"));
    assert!(!packed.contains_key("__MACOSX/._orphan1.gif"));
    assert!(!packed.contains_key("OEBPS/Images/._orphan2.webp"));
}

#[test]
fn pack_zip_is_all_stored_and_skips_junk() {
    let rt = TempDir::new("packzip");
    let work = rt.path().join("work");
    fs::create_dir_all(work.join("sub")).unwrap();
    fs::create_dir_all(work.join("__MACOSX")).unwrap();
    fs::write(work.join("a.txt"), b"alpha").unwrap();
    fs::write(work.join("sub").join("b.bin"), b"beta").unwrap();
    fs::write(work.join("__MACOSX").join("x.txt"), b"junk").unwrap();
    fs::write(work.join("._junk"), b"junk").unwrap();

    let dst = rt.path().join("out.zip");
    pack_zip(&work, &dst).unwrap();
    assert!(!rt.path().join("out.zip.mrz_tmp").exists());

    let mut archive = ZipArchive::new(File::open(&dst).unwrap()).unwrap();
    let names: Vec<String> = (0..archive.len())
        .map(|i| archive.by_index(i).unwrap().name().unwrap().into_owned())
        .collect();
    assert_eq!(names, vec!["a.txt".to_owned(), "sub/b.bin".to_owned()]);
    for i in 0..archive.len() {
        assert_eq!(
            archive.by_index(i).unwrap().compression(),
            CompressionMethod::Stored
        );
    }
    drop(archive);
    let entries = read_all_entries(&dst);
    assert_eq!(entries.get("a.txt").map(Vec::as_slice), Some(&b"alpha"[..]));
    assert_eq!(
        entries.get("sub/b.bin").map(Vec::as_slice),
        Some(&b"beta"[..])
    );
}

#[test]
fn corrupt_archives_return_readable_errors() {
    let root = repo_root();
    for (rel, _id) in [
        ("fixtures/epubs/ep13_truncated.epub", "truncated"),
        ("fixtures/epubs/ep14_not_zip.epub", "not-zip"),
    ] {
        let path = root.join(rel);
        let err = EpubBook::open(&path)
            .err()
            .unwrap_or_else(|| panic!("{rel} must fail to open"));
        let msg = err.to_string();
        assert!(!msg.trim().is_empty(), "{rel}: empty error message");
        assert!(
            read_entry_names(&path).is_err(),
            "{rel}: entry listing must fail"
        );

        let rt = TempDir::new("corrupt");
        let err = extract_all(&path, rt.path()).expect_err("extract must fail");
        assert!(!err.to_string().trim().is_empty());
    }

    // A valid but empty zip is not an EPUB: readable "missing container.xml"
    let empty = root.join("fixtures/epubs/ep15_empty_zip.epub");
    let mut book = EpubBook::open(&empty).expect("empty zip is a valid zip");
    let err = book.rootfile_path().unwrap_err().to_string();
    assert!(err.contains("container.xml"), "unexpected message: {err}");
}

#[test]
fn ep06_epub_container_and_opf_are_parsed() {
    let root = repo_root();
    let mut book = EpubBook::open(&root.join("fixtures/epubs/ep06_opf_cover_meta.epub")).unwrap();
    assert_eq!(book.rootfile_path().unwrap(), "OEBPS/content.opf");
    let opf = book.opf().unwrap();
    assert_eq!(opf.version, "3.0");
    assert_eq!(opf.title.as_deref(), Some("Synthetic Fixture"));
    assert_eq!(opf.spine, vec!["pg0".to_owned()]);
    assert!(opf.items.iter().any(|i| i.id == "cover-img"
        && i.href == "Images/cover.jpg"
        && i.media_type == "image/jpeg"));
    assert!(opf
        .items
        .iter()
        .any(|i| i.media_type == "application/xhtml+xml" && i.href == "Text/p1.xhtml"));
}

#[test]
fn ep07_cover_property_and_non_ascii_entry() {
    let root = repo_root();
    let mut b7 = EpubBook::open(&root.join("fixtures/epubs/ep07_opf_cover_prop.epub")).unwrap();
    let o7 = b7.opf().unwrap();
    assert!(o7
        .items
        .iter()
        .any(|i| i.href == "Images/cover2.png" && i.properties.iter().any(|p| p == "cover-image")));

    let mut b5 = EpubBook::open(&root.join("fixtures/epubs/ep05_case_percent.epub")).unwrap();
    let bytes = b5.read("OEBPS/Images/初音.png").unwrap();
    assert_eq!(img_size_bytes(&bytes), Some((600, 800)));
}

#[test]
fn ep01_opf_manifest_and_spine_complete() {
    let root = repo_root();
    let mut book = EpubBook::open(&root.join("fixtures/epubs/ep01_basic_novel.epub")).unwrap();
    let opf = book.opf().unwrap();
    assert_eq!(opf.spine.len(), 4);
    assert_eq!(
        opf.spine,
        vec![
            "pg0".to_owned(),
            "pg1".to_owned(),
            "pg2".to_owned(),
            "pg3".to_owned()
        ]
    );
    let xhtml = opf
        .items
        .iter()
        .filter(|i| i.media_type == "application/xhtml+xml")
        .count();
    let images = opf
        .items
        .iter()
        .filter(|i| i.media_type.starts_with("image/"))
        .count();
    assert_eq!(xhtml, 4);
    assert_eq!(images, 3);
    // 5 OPF items? 4 pages + 3 images = 7 total
    assert_eq!(opf.items.len(), 7);
}
