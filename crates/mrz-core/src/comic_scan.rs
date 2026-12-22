//! Comic-mode scanning, ported from `resize_core.py` (node 9).
//!
//! Mirrors `scan_epub` / `scan_zip` / `scan_kf8` / `scan_pdf` / `scan`:
//! - EPUB: every zip entry ending in an image extension is probed from its
//!   first 64 KiB (`img_size_bytes`); `.html/.xhtml/.htm` entries contribute
//!   `text_chars`; `kind = "text"` when `chars > TEXT_LIMIT` (20000).
//! - ZIP/CBZ: images only, always `kind = "comic"`.
//! - KF8/MOBI: PDB record table + MOBI first-image record + image magic probes.
//! - PDF: Python uses pypdfium2/pymupdf; the Rust rewrite wires PDFium in node
//!   11 (rendering/writing). Until then the missing-component branch is reported
//!   (PDF samples are not part of the node 9 comparison corpus).
//! - Stats: sorted `h_med = hs[len/2]` (upper median), `w_med = ws[len/2]`,
//!   `h_min` / `h_max`; `size_mb = round(bytes / 1 MiB, 1)`.
//! - Errors: corrupt/not-zip archives report Python's `"File is not a zip file"`
//!   (matching the fixture manifest), missing images `"包内没有图片"`, etc.
//!
//! `scan_paths` parallelises through an explicit rayon pool capped at 16 threads
//! (callers pass the user-selected worker tier; never the global rayon pool).

use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use zip::ZipArchive;

use crate::comic::{verdict_of, Target, VerdictInfo, TEXT_LIMIT};
use crate::html_util::{basename, decode_utf8_ignore, split_ext, text_chars};
use crate::image_probe::img_size_bytes;

/// Image extensions counted by `resize_core.IMG_EXT` (lowercase).
pub const IMG_EXT: &[&str] = &[".jpg", ".jpeg", ".png", ".webp", ".gif", ".bmp"];
/// EPUB archive extension.
pub const EXT_EPUB: &[&str] = &[".epub"];
/// ZIP / CBZ archive extensions.
pub const EXT_ZIP: &[&str] = &[".zip", ".cbz"];
/// PDF extension.
pub const EXT_PDF: &[&str] = &[".pdf"];
/// KF8 / MOBI family extensions.
pub const EXT_KF8: &[&str] = &[".mobi", ".azw3", ".azw", ".prc"];

/// Fields mirroring the Python `info` dict returned by `resize_core.scan`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScanInfo {
    pub file: String,
    pub name: String,
    pub ext: String,
    pub size_mb: f64,
    pub n_img: u64,
    pub h_med: u64,
    pub h_min: u64,
    pub h_max: u64,
    pub w_med: u64,
    pub chars: u64,
    pub kind: String,
    pub err: String,
    pub note: String,
    pub verdict: String,
}

fn round1(v: f64) -> f64 {
    // Format with one decimal then parse back. Unlike multiply/round/divide this
    // formats the exact binary value like Python's round(x, 1) and avoids
    // double rounding surprises; ties follow the same half-to-even rule.
    format!("{:.1}", v).parse::<f64>().unwrap_or(v)
}

fn ext_lower(path: &Path) -> String {
    let s = path.to_string_lossy();
    let name = basename(&s);
    let (_, ext) = split_ext(name);
    ext.to_lowercase()
}

/// Python `_new_info(path)`.
pub fn new_info(path: &Path) -> ScanInfo {
    let p = path.to_string_lossy().into_owned();
    let name = basename(&p).to_owned();
    let ext = ext_lower(path);
    let size_mb = match fs::metadata(path) {
        Ok(meta) if meta.is_file() => round1(meta.len() as f64 / 1_048_576.0),
        _ => 0.0,
    };
    ScanInfo {
        file: p,
        name,
        ext,
        size_mb,
        n_img: 0,
        h_med: 0,
        h_min: 0,
        h_max: 0,
        w_med: 0,
        chars: 0,
        kind: String::new(),
        err: String::new(),
        note: String::new(),
        verdict: String::new(),
    }
}

fn is_image_name(low: &str) -> bool {
    IMG_EXT.iter().any(|ext| low.ends_with(ext))
}

fn is_html_page_ext(low: &str) -> bool {
    low.ends_with(".html") || low.ends_with(".xhtml") || low.ends_with(".htm")
}

fn truncate_chars(s: &str, max: usize) -> String {
    s.chars().take(max).collect()
}

pub(crate) fn zip_error_message(err: &zip::result::ZipError) -> String {
    match err {
        // Python zipfile raises BadZipFile("File is not a zip file") for
        // truncated archives and non-zip data; map to the same text so scan
        // results match the fixture manifest.
        zip::result::ZipError::InvalidArchive(_) => "File is not a zip file".to_owned(),
        other => other.to_string(),
    }
}

fn open_archive(path: &Path) -> Result<ZipArchive<File>, String> {
    let file = File::open(path).map_err(|e| format!("读取失败：{e}"))?;
    ZipArchive::new(file).map_err(|e| zip_error_message(&e))
}

pub(crate) fn list_entry_names(archive: &ZipArchive<File>) -> Vec<String> {
    archive
        .file_names()
        .filter_map(|n| n.ok().map(|c| c.into_owned()))
        .collect()
}

fn read_entry_bytes(archive: &mut ZipArchive<File>, name: &str) -> Option<Vec<u8>> {
    let mut entry = archive.by_name(name).ok()?;
    let mut data = Vec::new();
    match entry.read_to_end(&mut data) {
        Ok(_) => Some(data),
        Err(_) => None,
    }
}

fn finish_stats(info: &mut ScanInfo, mut hs: Vec<u32>, mut ws: Vec<u32>) {
    hs.sort_unstable();
    ws.sort_unstable();
    let n = hs.len();
    info.n_img = n as u64;
    info.h_med = hs[n / 2] as u64;
    info.h_min = hs[0] as u64;
    info.h_max = hs[n - 1] as u64;
    info.w_med = ws[n / 2] as u64;
}

/// Python `resize_core.scan_epub`.
fn scan_epub_impl(path: &Path) -> Result<ScanInfo, String> {
    let mut info = new_info(path);
    let mut archive = open_archive(path)?;
    let names = list_entry_names(&archive);
    let mut hs: Vec<u32> = Vec::new();
    let mut ws: Vec<u32> = Vec::new();
    let mut chars: u64 = 0;
    for name in &names {
        let low = name.to_lowercase();
        if is_image_name(&low) {
            if let Some(data) = read_entry_bytes(&mut archive, name) {
                let head = &data[..data.len().min(65536)];
                if let Some((w, h)) = img_size_bytes(head) {
                    ws.push(w);
                    hs.push(h);
                }
            }
        } else if is_html_page_ext(&low) {
            // `.opf` / `.ncx` entries are read by Python but never counted; no
            // side effects, so they are skipped here.
            if let Some(data) = read_entry_bytes(&mut archive, name) {
                let text = decode_utf8_ignore(&data);
                chars += text_chars(&text) as u64;
            }
        }
    }
    if hs.is_empty() {
        info.err = "包内没有图片".to_owned();
        return Ok(info);
    }
    finish_stats(&mut info, hs, ws);
    info.chars = chars;
    info.kind = if chars > TEXT_LIMIT as u64 {
        "text".to_owned()
    } else {
        "comic".to_owned()
    };
    Ok(info)
}

/// Python `resize_core.scan_zip` (ZIP / CBZ: images only, always "comic").
fn scan_zip_impl(path: &Path) -> Result<ScanInfo, String> {
    let mut info = new_info(path);
    let mut archive = open_archive(path)?;
    let names = list_entry_names(&archive);
    let mut hs: Vec<u32> = Vec::new();
    let mut ws: Vec<u32> = Vec::new();
    for name in &names {
        if !is_image_name(&name.to_lowercase()) {
            continue;
        }
        if let Some(data) = read_entry_bytes(&mut archive, name) {
            let head = &data[..data.len().min(65536)];
            if let Some((w, h)) = img_size_bytes(head) {
                ws.push(w);
                hs.push(h);
            }
        }
    }
    if hs.is_empty() {
        info.err = "包内没有图片".to_owned();
        return Ok(info);
    }
    finish_stats(&mut info, hs, ws);
    info.kind = "comic".to_owned();
    Ok(info)
}

fn be16(d: &[u8], i: usize) -> u32 {
    ((d[i] as u32) << 8) | d[i + 1] as u32
}

fn be32(d: &[u8], i: usize) -> u32 {
    ((d[i] as u32) << 24) | ((d[i + 1] as u32) << 16) | ((d[i + 2] as u32) << 8) | d[i + 3] as u32
}

fn read_up_to(f: &mut File, n: usize) -> io::Result<Vec<u8>> {
    let mut buf = vec![0u8; n];
    let mut filled = 0usize;
    while filled < n {
        match f.read(&mut buf[filled..]) {
            Ok(0) => break,
            Ok(k) => filled += k,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
    buf.truncate(filled);
    Ok(buf)
}

/// Python `resize_core.scan_kf8`: PDB record table only (no full unpack).
fn scan_kf8_impl(path: &Path) -> Result<ScanInfo, String> {
    let mut info = new_info(path);
    let fsize = fs::metadata(path)
        .map_err(|e| format!("读取失败：{e}"))?
        .len();
    let mut f = File::open(path).map_err(|e| format!("读取失败：{e}"))?;
    match scan_kf8_body(&mut f, fsize, &mut info) {
        Ok(()) => Ok(info),
        Err(e) => {
            info.err = format!("PDB 解析失败：{e}");
            Ok(info)
        }
    }
}

fn scan_kf8_body(f: &mut File, fsize: u64, info: &mut ScanInfo) -> io::Result<()> {
    let mut head = read_up_to(f, 1 << 20)?;
    if head.len() < 86 {
        info.err = "文件太小，不是有效的 MOBI/AZW3".to_owned();
        return Ok(());
    }
    let n = be16(&head, 76) as usize;
    if n == 0 || n > 200_000 {
        info.err = "PDB 记录表异常".to_owned();
        return Ok(());
    }
    let need = 78 + n * 8;
    if need > head.len() {
        f.seek(SeekFrom::Start(0))?;
        head = read_up_to(f, need)?;
        if head.len() < need {
            info.err = "PDB 记录表不完整".to_owned();
            return Ok(());
        }
    }
    let mut offs: Vec<u64> = (0..n).map(|i| be32(&head, 78 + i * 8) as u64).collect();
    offs.push(fsize);

    // record 0 MOBI header gives the first image record index
    let mut first_image = 1usize;
    let rec_len = 4096usize.min(offs[1].saturating_sub(offs[0]) as usize);
    f.seek(SeekFrom::Start(offs[0]))?;
    let rec0 = read_up_to(f, rec_len)?;
    if rec0.len() >= 20 && &rec0[16..20] == b"MOBI" && rec0.len() >= 16 + 0x6C + 4 {
        let v = be32(&rec0, 16 + 0x6C) as usize;
        if v > 0 && v < n {
            first_image = v;
        }
    }

    let mut hs: Vec<u32> = Vec::new();
    let mut ws: Vec<u32> = Vec::new();
    for i in first_image..n {
        let a = offs[i];
        let b = offs[i + 1];
        if a == 0 || b <= a || b > fsize {
            continue;
        }
        f.seek(SeekFrom::Start(a))?;
        let chunk = read_up_to(f, 65536usize.min((b - a) as usize))?;
        if chunk.is_empty() {
            continue;
        }
        let is_image = (chunk.len() >= 3
            && (&chunk[..3] == b"\xff\xd8\xff" || &chunk[..3] == b"GIF"))
            || (chunk.len() >= 4 && &chunk[..4] == b"\x89PNG");
        if !is_image {
            continue;
        }
        if let Some((w, h)) = img_size_bytes(&chunk) {
            ws.push(w);
            hs.push(h);
        }
    }
    if hs.is_empty() {
        info.err = "未找到图片记录（可能是纯文字书）".to_owned();
        return Ok(());
    }
    finish_stats(info, hs, ws);
    info.kind = "comic".to_owned();
    info.note = "MOBI/KF8，处理时经 Calibre 转 EPUB 往返".to_owned();
    Ok(())
}

/// Python `resize_core.scan_pdf` with the node 11 PDFium backend.
fn scan_pdf_impl(path: &Path) -> ScanInfo {
    scan_pdf_with_availability(path, crate::pdf_backend::library_available())
}

fn scan_pdf_with_availability(path: &Path, available: bool) -> ScanInfo {
    use crate::pdf_backend::{self, PdfError};
    let mut info = new_info(path);
    if !available {
        info.err = pdf_backend::MISSING_PDF_SCAN_MSG.to_owned();
        return info;
    }
    match pdf_backend::scan_pdf_stats(path) {
        Err(PdfError::MissingLibrary) => {
            info.err = pdf_backend::MISSING_PDF_SCAN_MSG.to_owned();
        }
        Err(PdfError::Other(msg)) => {
            info.err = format!("PDF 读取失败：{msg}");
        }
        Ok(data) => {
            if data.hs.is_empty() {
                info.err = "PDF 没有页面".to_owned();
                return info;
            }
            let mut hs = data.hs;
            let mut ws = data.ws;
            hs.sort_unstable();
            ws.sort_unstable();
            let n = hs.len();
            info.n_img = data.page_count as u64;
            info.h_med = hs[n / 2] as u64;
            info.h_min = hs[0] as u64;
            info.h_max = hs[n - 1] as u64;
            info.w_med = ws[n / 2] as u64;
            info.kind = "comic".to_owned();
            info.note = format!(
                "PDF 共 {} 页；有原图可提取时按原图，否则按渲染",
                data.page_count
            );
        }
    }
    info
}

fn scan_dispatch(path: &Path) -> Result<ScanInfo, String> {
    let ext = ext_lower(path);
    if EXT_EPUB.contains(&ext.as_str()) {
        scan_epub_impl(path)
    } else if EXT_ZIP.contains(&ext.as_str()) {
        scan_zip_impl(path)
    } else if EXT_PDF.contains(&ext.as_str()) {
        Ok(scan_pdf_impl(path))
    } else if EXT_KF8.contains(&ext.as_str()) {
        scan_kf8_impl(path)
    } else {
        let mut info = new_info(path);
        info.err = "不支持的格式".to_owned();
        Ok(info)
    }
}

/// Python `resize_core.scan(path, target)`.
///
/// `target = None` sets `verdict = "文字版"` for text books and `""` otherwise
/// (same as Python's `else` branch). With a target, errors/unsupported map to
/// `"读取失败"` and valid books go through `verdict_of`.
pub fn scan(path: &Path, target: Option<&Target>) -> ScanInfo {
    let mut info = match scan_dispatch(path) {
        Ok(info) => info,
        Err(msg) => {
            let mut fresh = new_info(path);
            fresh.err = truncate_chars(&msg, 120);
            fresh
        }
    };
    if let Some(t) = target {
        info.verdict = if !info.err.is_empty() {
            "读取失败".to_owned()
        } else {
            let vi = VerdictInfo::new(
                info.kind.as_str(),
                info.n_img as u32,
                info.w_med as i64,
                info.h_med as i64,
            );
            verdict_of(&vi, t).to_owned()
        };
    } else {
        info.verdict = if info.kind == "text" {
            "文字版".to_owned()
        } else {
            String::new()
        };
    }
    info
}

/// Scan many files in parallel using an explicit rayon pool capped at 2 threads.
/// Result order matches `paths`. Falls back to sequential if the pool cannot be
/// built (never panics).
pub fn scan_paths(paths: &[PathBuf], target: Option<&Target>, threads: usize) -> Vec<ScanInfo> {
    let n = threads.clamp(1, 16);
    if n <= 1 || paths.len() <= 1 {
        return paths.iter().map(|p| scan(p, target)).collect();
    }
    match rayon::ThreadPoolBuilder::new().num_threads(n).build() {
        Ok(pool) => pool.install(|| {
            use rayon::prelude::*;
            paths.par_iter().map(|p| scan(p, target)).collect()
        }),
        Err(_) => paths.iter().map(|p| scan(p, target)).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            let n = COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "mrz_node9_{}_{}_{}",
                std::process::id(),
                tag,
                n
            ));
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

    #[test]
    fn new_info_fields_match_python_layout() {
        let td = TempDir::new("info");
        let p = td.path().join("测试 Book.EPUB");
        fs::write(&p, vec![0u8; 1_572_864]).unwrap(); // 1.5 MiB
        let info = new_info(&p);
        assert_eq!(info.name, "测试 Book.EPUB");
        assert_eq!(info.ext, ".epub");
        assert_eq!(info.size_mb, 1.5);
        assert_eq!(info.n_img, 0);
        assert_eq!(info.kind, "");
        // missing file: 0.0, no panic
        let missing = new_info(&td.path().join("nope.pdf"));
        assert_eq!(missing.size_mb, 0.0);
        assert_eq!(missing.ext, ".pdf");
    }

    #[test]
    fn unsupported_ext_and_missing_file_are_readable_errors() {
        let td = TempDir::new("unsupported");
        let txt = td.path().join("notes.txt");
        fs::write(&txt, b"hello").unwrap();
        let info = scan(&txt, Some(&Target::new(1440, 1920)));
        assert_eq!(info.err, "不支持的格式");
        assert_eq!(info.verdict, "读取失败");
        let info_none = scan(&txt, None);
        assert_eq!(info_none.verdict, "");

        let missing = scan(
            &td.path().join("missing.epub"),
            Some(&Target::new(1440, 1920)),
        );
        assert_eq!(missing.verdict, "读取失败");
        assert!(!missing.err.is_empty());
        assert!(missing.err.chars().count() <= 120);
    }

    #[test]
    fn round1_uses_python_style_one_decimal() {
        assert_eq!(round1(0.0), 0.0);
        assert_eq!(round1(1.0 / 1_048_576.0), 0.0);
        assert_eq!(round1(1_572_864.0 / 1_048_576.0), 1.5);
        assert_eq!(round1(0.25), 0.2);
        assert_eq!(round1(0.35), 0.3); // 0.35 binary value is below 0.35, like Python round(0.35, 1)
    }

    #[test]
    fn pdf_missing_component_branch_is_readable() {
        let td = TempDir::new("pdfmissing");
        let p = td.path().join("x.pdf");
        fs::write(&p, b"not a pdf").unwrap();
        let info = scan_pdf_with_availability(&p, false);
        assert_eq!(info.err, "缺少 PDF 组件（PDFium）");
        let info2 = scan(&p, Some(&Target::new(1440, 1920)));
        assert_eq!(info2.verdict, "读取失败");
        assert!(!info2.err.is_empty());
    }

    #[test]
    fn kf8_short_or_bad_header_reports_python_messages() {
        let td = TempDir::new("kf8");
        let p = td.path().join("tiny.mobi");
        fs::write(&p, b"short").unwrap();
        let info = scan(&p, Some(&Target::new(1440, 1920)));
        assert_eq!(info.err, "文件太小，不是有效的 MOBI/AZW3");
        assert_eq!(info.verdict, "读取失败");

        // 86+ bytes, n = 0 -> "PDB 记录表异常"
        let mut bad = vec![0u8; 200];
        bad[76..78].copy_from_slice(&0u16.to_be_bytes());
        let p2 = td.path().join("bad.mobi");
        fs::write(&p2, &bad).unwrap();
        let info2 = scan(&p2, Some(&Target::new(1440, 1920)));
        assert_eq!(info2.err, "PDB 记录表异常");
    }
}
