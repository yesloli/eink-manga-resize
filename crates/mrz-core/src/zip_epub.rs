//! ZIP / EPUB read-write foundation (node 6).
//!
//! Mirrors the behaviour of Python's `zipfile` usage in `resize_core.py`:
//! - `pack_epub`: `mimetype` first as STORED, everything else DEFLATED, written
//!   to `<dst>.mrz_tmp` then atomically committed to `dst`;
//! - `pack_zip`: all entries STORED, same temp+commit;
//! - `extract_all`: safe extraction (rejects path traversal);
//! - skip macOS junk (`__MACOSX/...`, `._*` basenames) while packing/extracting;
//! - `EpubBook`: reads `META-INF/container.xml` (roxmltree) and the OPF package.
//!
//! Determinism / byte strategy: timestamps are fixed to 2020-01-01 00:00:00,
//! files are written in sorted order, deflate level 6. Python writes current
//! timestamps, so comparisons with the Python baseline are structural
//! (entry set / compression method / payload bytes), never byte-for-byte.

use std::fmt;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, DateTime, ZipArchive, ZipWriter};

use crate::epub_process::is_image_file;

/// EPUB root mimetype content.
pub const EPUB_MIMETYPE: &[u8] = b"application/epub+zip";
/// Fixed timestamp so rebuilt archives are deterministic.
pub const FIXED_ZIP_TIME: (u16, u8, u8, u8, u8, u8) = (2020, 1, 1, 0, 0, 0);
/// Deflate level used for non-mimetype EPUB entries (Python zlib default is 6).
pub const DEFLATE_LEVEL: i64 = 6;

/// Error type with human-readable Chinese messages; never panics on bad input.
///
/// Node 26: `Io` is a read failure, `Write` is a write failure (temp/output
/// file, disk full, illegal long name), `WriteZip` is a failure feeding the
/// ZIP writer, and `Commit` covers locked/read-only destinations.
#[derive(Debug)]
pub enum ArchiveError {
    Io {
        path: PathBuf,
        source: io::Error,
    },
    Write {
        path: PathBuf,
        source: io::Error,
    },
    WriteZip {
        path: PathBuf,
        source: zip::result::ZipError,
    },
    Zip {
        path: PathBuf,
        source: zip::result::ZipError,
    },
    Xml(String),
    InvalidEpub(String),
    MissingEntry(String),
    UnsafeEntry(String),
    Commit {
        dst: PathBuf,
        source: io::Error,
    },
}

impl fmt::Display for ArchiveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io { path, source } => {
                write!(f, "读取失败（{}）：{}", path.display(), source)
            }
            Self::Write { path, source } => {
                write!(f, "写入失败（{}）：{}", path.display(), source)
            }
            Self::WriteZip { path, source } => {
                write!(f, "写入压缩包失败（{}）：{}", path.display(), source)
            }
            Self::Zip { path, source } => {
                write!(f, "压缩包解析失败（{}）：{}", path.display(), source)
            }
            Self::Xml(msg) => write!(f, "XML 解析失败：{msg}"),
            Self::InvalidEpub(msg) => write!(f, "不是有效的 EPUB：{msg}"),
            Self::MissingEntry(name) => write!(f, "压缩包内缺少条目：{name}"),
            Self::UnsafeEntry(name) => write!(f, "压缩包条目路径不安全：{name}"),
            Self::Commit { dst, source } => {
                let name = dst
                    .file_name()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_else(|| dst.display().to_string());
                write!(
                    f,
                    "无法覆盖「{name}」：文件可能正被占用或设为只读，关掉占用程序/取消只读后重试（{source}）"
                )
            }
        }
    }
}

impl std::error::Error for ArchiveError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io { source, .. } | Self::Write { source, .. } | Self::Commit { source, .. } => {
                Some(source)
            }
            Self::WriteZip { source, .. } | Self::Zip { source, .. } => Some(source),
            _ => None,
        }
    }
}

/// macOS metadata junk that is never a book asset.
/// Mirrors Python scan rules: `__MACOSX/...` prefix or `._*` basename.
pub fn is_macos_junk(name: &str) -> bool {
    let n = name.replace('\\', "/");
    if n.starts_with("__MACOSX/") {
        return true;
    }
    let base = n.rsplit('/').next().unwrap_or(&n);
    base.starts_with("._")
}

fn fixed_datetime() -> DateTime {
    let (y, mo, d, h, mi, s) = FIXED_ZIP_TIME;
    DateTime::from_date_and_time(y, mo, d, h, mi, s).expect("fixed zip timestamp must be valid")
}

fn temp_sibling(dst: &Path) -> PathBuf {
    let mut s = dst.as_os_str().to_os_string();
    s.push(".mrz_tmp");
    PathBuf::from(s)
}

fn open_zip(path: &Path) -> Result<ZipArchive<File>, ArchiveError> {
    let file = File::open(path).map_err(|e| ArchiveError::Io {
        path: path.to_path_buf(),
        source: e,
    })?;
    ZipArchive::new(file).map_err(|e| ArchiveError::Zip {
        path: path.to_path_buf(),
        source: e,
    })
}

/// Read all entry names in archive order.
pub fn read_entry_names(path: &Path) -> Result<Vec<String>, ArchiveError> {
    let archive = open_zip(path)?;
    let mut names = Vec::new();
    for item in archive.file_names() {
        let name = item.map_err(|e| ArchiveError::Zip {
            path: path.to_path_buf(),
            source: e,
        })?;
        names.push(name.into_owned());
    }
    Ok(names)
}

/// Read one entry's raw bytes by exact name.
pub fn read_entry(path: &Path, name: &str) -> Result<Vec<u8>, ArchiveError> {
    let mut archive = open_zip(path)?;
    let mut entry = archive.by_name(name).map_err(|e| match e {
        zip::result::ZipError::FileNotFound => ArchiveError::MissingEntry(name.to_owned()),
        other => ArchiveError::Zip {
            path: path.to_path_buf(),
            source: other,
        },
    })?;
    let mut data = Vec::new();
    entry.read_to_end(&mut data).map_err(|e| ArchiveError::Io {
        path: path.to_path_buf(),
        source: e,
    })?;
    Ok(data)
}

/// Atomically replace `dst` with `tmp`, mirroring Python `resize_core._commit`.
///
/// On Windows `std::fs::rename` maps to `MoveFileExW(..., MOVEFILE_REPLACE_EXISTING)`,
/// so an in-use destination fails without destroying the old file; the temp file
/// is removed on failure and a readable error is returned.
pub fn commit_temp(tmp: &Path, dst: &Path) -> Result<(), ArchiveError> {
    if let Err(source) = fs::rename(tmp, dst) {
        let _ = fs::remove_file(tmp);
        return Err(ArchiveError::Commit {
            dst: dst.to_path_buf(),
            source,
        });
    }
    Ok(())
}

/// Extract every entry into `dest` (created if needed), skipping macOS junk.
///
/// Returns the relative names written (with `/` separators, junk excluded).
/// Entries that would escape `dest` (`..` / absolute) are rejected.
pub fn extract_all(src: &Path, dest: &Path) -> Result<Vec<String>, ArchiveError> {
    extract_all_impl(src, dest, true)
}

/// Like [`extract_all`], but keep macOS junk entries.
///
/// Mirrors Python `zipfile.ZipFile.extractall` as used by
/// `resize_core.process_epub`: unknown metadata entries (`__MACOSX/...`, `._*`)
/// are extracted and later re-packed unchanged (node 10 parity; the node 6
/// `extract_all` skip-junk policy remains for callers that want cleanup).
pub fn extract_all_keep_junk(src: &Path, dest: &Path) -> Result<Vec<String>, ArchiveError> {
    extract_all_impl(src, dest, false)
}

fn extract_all_impl(src: &Path, dest: &Path, skip_junk: bool) -> Result<Vec<String>, ArchiveError> {
    let mut archive = open_zip(src)?;
    fs::create_dir_all(dest).map_err(|e| ArchiveError::Write {
        path: dest.to_path_buf(),
        source: e,
    })?;
    let mut written = Vec::new();
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).map_err(|e| ArchiveError::Zip {
            path: src.to_path_buf(),
            source: e,
        })?;
        let name = entry
            .name()
            .map_err(|e| ArchiveError::Zip {
                path: src.to_path_buf(),
                source: e,
            })?
            .into_owned();
        if skip_junk && is_macos_junk(&name) {
            continue;
        }
        let Some(rel) = entry.enclosed_name() else {
            return Err(ArchiveError::UnsafeEntry(name));
        };
        let out_path = dest.join(&rel);
        if entry.is_dir() {
            fs::create_dir_all(&out_path).map_err(|e| ArchiveError::Write {
                path: out_path.clone(),
                source: e,
            })?;
            continue;
        }
        if let Some(parent) = out_path.parent() {
            fs::create_dir_all(parent).map_err(|e| ArchiveError::Write {
                path: parent.to_path_buf(),
                source: e,
            })?;
        }
        let mut data = Vec::new();
        entry.read_to_end(&mut data).map_err(|e| ArchiveError::Io {
            path: src.to_path_buf(),
            source: e,
        })?;
        fs::write(&out_path, &data).map_err(|e| ArchiveError::Write {
            path: out_path.clone(),
            source: e,
        })?;
        written.push(rel.to_string_lossy().replace('\\', "/"));
    }
    Ok(written)
}

/// Extract every entry tolerantly: CRC mismatches are ignored and unreadable
/// entries are collected and skipped, mirroring Python
/// `resize_core.unzip_tolerant` (used by novel processing).
///
/// macOS junk entries are kept (same as `extract_all_keep_junk`). Returns the
/// entry names that failed to read (bad CRC/decompression errors), in archive
/// order; an error opening the archive itself is returned as `Err`.
pub fn extract_all_tolerant(src: &Path, dest: &Path) -> Result<Vec<String>, ArchiveError> {
    let mut archive = open_zip(src)?;
    fs::create_dir_all(dest).map_err(|e| ArchiveError::Write {
        path: dest.to_path_buf(),
        source: e,
    })?;
    let mut bad: Vec<String> = Vec::new();
    for i in 0..archive.len() {
        let mut entry = archive
            .by_index_with_options(i, zip::ZipReadOptions::new().ignore_crc32(true))
            .map_err(|e| ArchiveError::Zip {
                path: src.to_path_buf(),
                source: e,
            })?;
        let name = entry
            .name()
            .map_err(|e| ArchiveError::Zip {
                path: src.to_path_buf(),
                source: e,
            })?
            .into_owned();
        let Some(rel) = entry.enclosed_name() else {
            return Err(ArchiveError::UnsafeEntry(name));
        };
        let out_path = dest.join(&rel);
        if entry.is_dir() {
            fs::create_dir_all(&out_path).map_err(|e| ArchiveError::Write {
                path: out_path.clone(),
                source: e,
            })?;
            continue;
        }
        if let Some(parent) = out_path.parent() {
            fs::create_dir_all(parent).map_err(|e| ArchiveError::Write {
                path: parent.to_path_buf(),
                source: e,
            })?;
        }
        let mut data = Vec::new();
        if entry.read_to_end(&mut data).is_err() {
            bad.push(name);
            continue;
        }
        fs::write(&out_path, &data).map_err(|e| ArchiveError::Write {
            path: out_path.clone(),
            source: e,
        })?;
    }
    Ok(bad)
}

fn collect_regular_files(root: &Path) -> Result<Vec<(String, PathBuf)>, ArchiveError> {
    fn walk(dir: &Path, base: &Path, out: &mut Vec<(String, PathBuf)>) -> io::Result<()> {
        let mut entries = fs::read_dir(dir)?.collect::<Result<Vec<_>, _>>()?;
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            let path = entry.path();
            let ft = entry.file_type()?;
            if ft.is_dir() {
                walk(&path, base, out)?;
            } else if ft.is_file() {
                let rel = path.strip_prefix(base).map_err(|_| {
                    io::Error::new(io::ErrorKind::InvalidInput, "path escapes work directory")
                })?;
                let rel_str = rel
                    .components()
                    .map(|c| c.as_os_str().to_string_lossy().into_owned())
                    .collect::<Vec<_>>()
                    .join("/");
                out.push((rel_str, path));
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    walk(root, root, &mut out).map_err(|e| ArchiveError::Io {
        path: root.to_path_buf(),
        source: e,
    })?;
    Ok(out)
}

fn write_entry_from_file<W: Write + io::Seek>(
    writer: &mut ZipWriter<W>,
    rel: &str,
    path: &Path,
    tmp: &Path,
    options: SimpleFileOptions,
) -> Result<(), ArchiveError> {
    writer
        .start_file(rel, options)
        .map_err(|e| ArchiveError::WriteZip {
            path: tmp.to_path_buf(),
            source: e,
        })?;
    let mut src = File::open(path).map_err(|e| ArchiveError::Io {
        path: path.to_path_buf(),
        source: e,
    })?;
    io::copy(&mut src, writer).map_err(|e| ArchiveError::Write {
        path: tmp.to_path_buf(),
        source: e,
    })?;
    Ok(())
}

/// Write through a destination-sibling `*.mrz_tmp` file and atomically commit
/// it to `dst`. Any error from `write` (including a full disk / illegal name)
/// removes the temp file and leaves `dst` untouched — never a half-written
/// output. Shared by the EPUB and ZIP packers; also the injection point for
/// the simulated disk-full test.
fn write_temp_and_commit<F>(dst: &Path, write: F) -> Result<(), ArchiveError>
where
    F: FnOnce(&Path) -> Result<(), ArchiveError>,
{
    let tmp = temp_sibling(dst);
    if tmp.exists() {
        let _ = fs::remove_file(&tmp);
    }
    if let Err(err) = write(&tmp) {
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }
    commit_temp(&tmp, dst)
}

/// Pack a work directory as EPUB (mimetype stored first, others deflated).
///
/// Skips macOS junk files and any existing `mimetype` in the tree. Deterministic
/// (sorted order, fixed timestamp, deflate level 6) and atomic (temp + commit).
pub fn pack_epub(work: &Path, dst: &Path) -> Result<(), ArchiveError> {
    pack_epub_impl(work, dst, true)
}

/// Like [`pack_epub`], but keep macOS junk entries in the archive.
///
/// Mirrors Python `resize_core.pack_epub` (which walks the extracted work dir
/// and packs every file except the top-level `mimetype`); used by the node 10
/// EPUB process pipeline so source metadata entries survive the round trip
/// exactly as they do in Python.
pub fn pack_epub_keep_junk(work: &Path, dst: &Path) -> Result<(), ArchiveError> {
    pack_epub_impl(work, dst, false)
}

fn pack_epub_impl(work: &Path, dst: &Path, skip_junk: bool) -> Result<(), ArchiveError> {
    let files = collect_regular_files(work)?;
    write_temp_and_commit(dst, |tmp| {
        let file = File::create(tmp).map_err(|e| ArchiveError::Write {
            path: tmp.to_path_buf(),
            source: e,
        })?;
        let mut writer = ZipWriter::new(file);
        let mimetype_opts = SimpleFileOptions::default()
            .compression_method(CompressionMethod::Stored)
            .last_modified_time(fixed_datetime());
        writer
            .start_file("mimetype", mimetype_opts)
            .map_err(|e| ArchiveError::WriteZip {
                path: tmp.to_path_buf(),
                source: e,
            })?;
        writer
            .write_all(EPUB_MIMETYPE)
            .map_err(|e| ArchiveError::Write {
                path: tmp.to_path_buf(),
                source: e,
            })?;
        let deflate_opts = SimpleFileOptions::default()
            .compression_method(CompressionMethod::Deflated)
            .compression_level(Some(DEFLATE_LEVEL))
            .last_modified_time(fixed_datetime());
        // Already-compressed media (JPEG/PNG/WebP/GIF/BMP) gains only ~1–4%
        // from deflate while costing most of the packer's CPU time, so store
        // them verbatim. Text/XML entries stay deflated level 6 (EPUB valid;
        // mimetype remains first + stored).
        let media_opts = SimpleFileOptions::default()
            .compression_method(CompressionMethod::Stored)
            .last_modified_time(fixed_datetime());
        for (rel, path) in &files {
            if rel == "mimetype" || (skip_junk && is_macos_junk(rel)) {
                continue;
            }
            let opts = if is_image_file(Path::new(rel)) {
                media_opts
            } else {
                deflate_opts
            };
            write_entry_from_file(&mut writer, rel, path, tmp, opts)?;
        }
        writer.finish().map_err(|e| ArchiveError::WriteZip {
            path: tmp.to_path_buf(),
            source: e,
        })?;
        Ok(())
    })
}

/// Pack a work directory as ZIP/CBZ (all entries stored, no special mimetype).
pub fn pack_zip(work: &Path, dst: &Path) -> Result<(), ArchiveError> {
    pack_zip_impl(work, dst, true)
}

/// Like [`pack_zip`], but keep macOS junk entries.
pub fn pack_zip_keep_junk(work: &Path, dst: &Path) -> Result<(), ArchiveError> {
    pack_zip_impl(work, dst, false)
}

fn pack_zip_impl(work: &Path, dst: &Path, skip_junk: bool) -> Result<(), ArchiveError> {
    let files = collect_regular_files(work)?;
    write_temp_and_commit(dst, |tmp| {
        let file = File::create(tmp).map_err(|e| ArchiveError::Write {
            path: tmp.to_path_buf(),
            source: e,
        })?;
        let mut writer = ZipWriter::new(file);
        let opts = SimpleFileOptions::default()
            .compression_method(CompressionMethod::Stored)
            .last_modified_time(fixed_datetime());
        for (rel, path) in &files {
            if skip_junk && is_macos_junk(rel) {
                continue;
            }
            write_entry_from_file(&mut writer, rel, path, tmp, opts)?;
        }
        writer.finish().map_err(|e| ArchiveError::WriteZip {
            path: tmp.to_path_buf(),
            source: e,
        })?;
        Ok(())
    })
}

/// One `<item>` of the OPF manifest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpfItem {
    pub id: String,
    pub href: String,
    pub media_type: String,
    pub properties: Vec<String>,
}

/// Parsed OPF package document (subset needed by the rewrite/scan nodes).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpfPackage {
    pub version: String,
    pub title: Option<String>,
    pub items: Vec<OpfItem>,
    /// `idref`s in spine order.
    pub spine: Vec<String>,
}

/// Parse an OPF package document.
pub fn parse_opf(text: &str, source_name: &str) -> Result<OpfPackage, ArchiveError> {
    let doc = roxmltree::Document::parse(text)
        .map_err(|e| ArchiveError::Xml(format!("OPF（{source_name}）解析失败：{e}")))?;
    let root = doc.root_element();
    if root.tag_name().name() != "package" {
        return Err(ArchiveError::InvalidEpub(format!(
            "OPF（{source_name}）根元素不是 package"
        )));
    }
    let version = root.attribute("version").unwrap_or("").trim().to_owned();
    let mut title: Option<String> = None;
    let mut items = Vec::new();
    let mut spine = Vec::new();
    for node in doc.descendants().filter(|n| n.is_element()) {
        match node.tag_name().name() {
            "title" if title.is_none() => {
                if let Some(t) = node.text() {
                    let t = t.trim();
                    if !t.is_empty() {
                        title = Some(t.to_owned());
                    }
                }
            }
            "item" => {
                let Some(id) = node.attribute("id") else {
                    continue;
                };
                let Some(href) = node.attribute("href") else {
                    continue;
                };
                let media_type = node.attribute("media-type").unwrap_or("").to_owned();
                let properties = node
                    .attribute("properties")
                    .map(|p| p.split_whitespace().map(str::to_owned).collect())
                    .unwrap_or_default();
                items.push(OpfItem {
                    id: id.to_owned(),
                    href: href.to_owned(),
                    media_type,
                    properties,
                });
            }
            "itemref" => {
                if let Some(idref) = node.attribute("idref") {
                    spine.push(idref.to_owned());
                }
            }
            _ => {}
        }
    }
    Ok(OpfPackage {
        version,
        title,
        items,
        spine,
    })
}

/// EPUB reader (ZIP container + `container.xml` + OPF).
pub struct EpubBook {
    path: PathBuf,
    archive: ZipArchive<File>,
}

impl EpubBook {
    pub fn open(path: &Path) -> Result<Self, ArchiveError> {
        let archive = open_zip(path)?;
        Ok(Self {
            path: path.to_path_buf(),
            archive,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// All entry names in archive order.
    pub fn entry_names(&self) -> Result<Vec<String>, ArchiveError> {
        let mut names = Vec::new();
        for item in self.archive.file_names() {
            let name = item.map_err(|e| ArchiveError::Zip {
                path: self.path.clone(),
                source: e,
            })?;
            names.push(name.into_owned());
        }
        Ok(names)
    }

    /// Read one entry by exact name.
    pub fn read(&mut self, name: &str) -> Result<Vec<u8>, ArchiveError> {
        let mut entry = self.archive.by_name(name).map_err(|e| match e {
            zip::result::ZipError::FileNotFound => ArchiveError::MissingEntry(name.to_owned()),
            other => ArchiveError::Zip {
                path: self.path.clone(),
                source: other,
            },
        })?;
        let mut data = Vec::new();
        entry.read_to_end(&mut data).map_err(|e| ArchiveError::Io {
            path: self.path.clone(),
            source: e,
        })?;
        Ok(data)
    }

    /// Resolve the rootfile path (`full-path`) from `META-INF/container.xml`.
    pub fn rootfile_path(&mut self) -> Result<String, ArchiveError> {
        let data = match self.read("META-INF/container.xml") {
            Err(ArchiveError::MissingEntry(_)) => {
                return Err(ArchiveError::InvalidEpub(
                    "缺少 META-INF/container.xml".to_owned(),
                ));
            }
            other => other?,
        };
        let text = String::from_utf8_lossy(&data);
        let doc = roxmltree::Document::parse(&text)
            .map_err(|e| ArchiveError::Xml(format!("container.xml 解析失败：{e}")))?;
        for node in doc.descendants().filter(|n| n.is_element()) {
            if node.tag_name().name() != "rootfile" {
                continue;
            }
            if let Some(fp) = node.attribute("full-path") {
                let fp = fp.trim();
                if !fp.is_empty() {
                    return Ok(fp.to_owned());
                }
            }
        }
        Err(ArchiveError::InvalidEpub(
            "container.xml 中没有可用的 rootfile@full-path".to_owned(),
        ))
    }

    /// Read and parse the OPF package document.
    pub fn opf(&mut self) -> Result<OpfPackage, ArchiveError> {
        let root = self.rootfile_path()?;
        let data = self.read(&root)?;
        let text = String::from_utf8_lossy(&data);
        parse_opf(&text, &root)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn macos_junk_rules_match_python() {
        assert!(is_macos_junk("__MACOSX/._cover.jpg"));
        assert!(is_macos_junk("__MACOSX/foo/bar.png"));
        assert!(is_macos_junk("OEBPS/Images/._orphan.webp"));
        assert!(is_macos_junk("._cover.png"));
        assert!(is_macos_junk("OEBPS\\Images\\._x.png"));
        assert!(!is_macos_junk("OEBPS/Images/cover.jpg"));
        assert!(!is_macos_junk("OEBPS/Text/._notdir?/x.xhtml")); // only basename matters
        assert!(!is_macos_junk("OEBPS/__MACOSX_not_prefix/x.png"));
        assert!(!is_macos_junk("OEBPS/foo._bar.png"));
    }

    #[test]
    fn temp_sibling_appends_suffix() {
        assert_eq!(
            temp_sibling(Path::new("D:/x/book.epub")),
            PathBuf::from("D:/x/book.epub.mrz_tmp")
        );
    }

    #[test]
    fn commit_temp_replaces_existing_file() {
        let dir = std::env::temp_dir().join(format!(
            "mrz_commit_test_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        fs::create_dir_all(&dir).expect("create temp dir");
        let tmp = dir.join("a.tmp");
        let dst = dir.join("a.txt");
        fs::write(&tmp, b"new").unwrap();
        fs::write(&dst, b"old").unwrap();
        commit_temp(&tmp, &dst).expect("commit replaces existing");
        assert_eq!(fs::read(&dst).unwrap(), b"new");
        assert!(!tmp.exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn simulated_disk_full_leaves_no_partial_output_or_temp_file() {
        let dir = std::env::temp_dir().join(format!(
            "mrz_diskfull_test_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        fs::create_dir_all(&dir).expect("create temp dir");
        let dst = dir.join("book_1920高.epub");
        fs::write(&dst, b"old-version").unwrap();

        // Fault injection: the writer fails mid-way with StorageFull after
        // having written a partial temp file; the existing output must stay
        // intact and the temp sibling must be removed.
        let err = write_temp_and_commit(&dst, |tmp| {
            fs::write(tmp, b"partial-bytes").unwrap();
            Err(ArchiveError::Write {
                path: tmp.to_path_buf(),
                source: io::Error::new(io::ErrorKind::StorageFull, "磁盘已满（模拟）"),
            })
        })
        .expect_err("simulated write failure must be returned");
        assert!(err.to_string().starts_with("写入失败（"), "{err}");
        assert!(err.to_string().contains("磁盘已满（模拟）"), "{err}");
        assert_eq!(fs::read(&dst).unwrap(), b"old-version");
        assert!(!temp_sibling(&dst).exists());
        let names: Vec<String> = fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, vec!["book_1920高.epub".to_owned()]);
        let mrz: crate::error::MrzError = err.into();
        assert_eq!(mrz.kind().code(), "io");
        assert!(mrz.is_storage_full());

        // Same when there was no previous output: nothing is created.
        let fresh = dir.join("new_1920高.epub");
        let err = write_temp_and_commit(&fresh, |tmp| {
            fs::write(tmp, b"partial").unwrap();
            Err(ArchiveError::Write {
                path: tmp.to_path_buf(),
                source: io::Error::new(io::ErrorKind::StorageFull, "磁盘已满（模拟）"),
            })
        })
        .expect_err("simulated write failure must be returned");
        assert!(err.to_string().contains("写入失败"));
        assert!(!fresh.exists());
        assert!(!temp_sibling(&fresh).exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn write_failure_messages_say_write_not_read() {
        let err = ArchiveError::Write {
            path: PathBuf::from("D:/out/a_1920高.epub.mrz_tmp"),
            source: io::Error::new(
                io::ErrorKind::InvalidFilename,
                "文件名、目录名或卷标语法不正确。",
            ),
        };
        let msg = err.to_string();
        assert!(msg.contains("写入失败"), "{msg}");
        assert!(!msg.contains("读取失败"), "{msg}");
        assert!(msg.contains("mrz_tmp"), "{msg}");

        let err = ArchiveError::WriteZip {
            path: PathBuf::from("D:/out/a.mrz_tmp"),
            source: zip::result::ZipError::UnsupportedArchive("模拟 zip 写入错误"),
        };
        assert!(err.to_string().contains("写入压缩包失败"), "{err}");
    }
}
