//! Novel-mode scanning, ported from `MangaResize/novel_core.py::scan_novel`
//! (node 14).
//!
//! Classification rules (identical to the Python engine):
//! - inspect every `.xhtml/.html/.htm` zip entry (UTF-8 lossy decode) that
//!   references images via `<img src="...">` or `<svg><image href/xlink:href>`;
//! - `n_img = #<img> + #<image>`, `tl = visible chars after TAG_RE + \s strip`;
//! - `n_img == 1 and tl < 10` -> 插图页 (`page`), `tl < 10` (and `n_img >= 2`)
//!   -> 图集页 (`gallery`), otherwise 混排页 (`mixed`); pages with no image
//!   references are 文字页 (`text`);
//! - references are resolved against the zip entry names (`archive_prep::
//!   resolve_zip_ref`: fragment stripped, percent-decoded variants tried, exact
//!   then case-insensitive); only resolved names are "claimed";
//! - `need` counts images that require work under the `NovelTarget`:
//!   screen-fit plan for page/gallery images (`rot_of` + 1% tolerance loop)
//!   and column-width mismatch for mixed-page inline images (width >= 60% of
//!   the column width and not within tolerance of it), skipping reusable
//!   images already claimed by a page/gallery (first pass order = archive
//!   order) and images with short side < `MIN_SIDE` (400);
//! - OPF-only covers (`<meta name="cover">` or `properties="cover-image"`) add
//!   a `need` when they are not referenced by any page and need a screen fit;
//! - `unrecognized` = image entries (excluding `__MACOSX/` and `._*`) that are
//!   neither claimed by a page reference nor an OPF cover.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use regex::Regex;
use serde::{Deserialize, Serialize};
use zip::ZipArchive;

use crate::archive_prep::resolve_zip_ref;
use crate::comic_scan::{list_entry_names, zip_error_message, IMG_EXT};
use crate::html_util::{basename, decode_utf8_ignore, is_py_whitespace, split_ext};
use crate::image_probe::img_size_bytes;
use crate::novel::{plan_page, NovelTarget, MIN_SIDE, TOLERANCE};

/// Page entry extensions (`novel_core.PAGE_EXT`).
pub const PAGE_EXT: &[&str] = &[".xhtml", ".html", ".htm"];
/// KF8 / MOBI family extensions (`novel_core.KF8_EXT`).
pub const KF8_EXT: &[&str] = &[".mobi", ".azw3", ".azw", ".prc"];

/// Fields mirroring the Python `info` dict returned by `novel_core.scan_novel`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NovelScanInfo {
    pub file: String,
    pub name: String,
    pub ext: String,
    pub size_mb: f64,
    pub page: u64,
    pub mixed: u64,
    pub text: u64,
    pub need: u64,
    /// Images in the archive (excluding macOS junk) not claimed by any page
    /// reference or OPF cover rule.
    pub unrecognized: u64,
    pub err: String,
}

impl NovelScanInfo {
    /// Python `scan_novel` initial dict (all counts zero, `err` empty).
    pub fn new(path: &Path) -> Self {
        let p = path.to_string_lossy().into_owned();
        let name = basename(&p).to_owned();
        let (_, raw_ext) = split_ext(&name);
        let ext = raw_ext.to_lowercase();
        let size_mb = fs::metadata(path)
            .map(|m| m.len() as f64 / 1_048_576.0)
            .unwrap_or(0.0);
        Self {
            file: p,
            name,
            ext,
            size_mb,
            page: 0,
            mixed: 0,
            text: 0,
            need: 0,
            unrecognized: 0,
            err: String::new(),
        }
    }
}

/// `novel_core._NAMED_ENT`: named HTML entities mapped to numeric code points
/// (used by `_xml_ok`'s fallback parse).
pub(crate) const NAMED_ENT: &[(&str, &str)] = &[
    ("nbsp", "160"),
    ("mdash", "8212"),
    ("ndash", "8211"),
    ("hellip", "8230"),
    ("ldquo", "8220"),
    ("rdquo", "8221"),
    ("lsquo", "8216"),
    ("rsquo", "8217"),
    ("midot", "183"),
    ("middot", "183"),
    ("times", "215"),
    ("copy", "169"),
];

/// Look up a named entity numeric value (`novel_core._NAMED_ENT`).
pub(crate) fn named_ent(name: &str) -> Option<&'static str> {
    NAMED_ENT.iter().find(|(k, _)| *k == name).map(|(_, v)| *v)
}

pub(crate) const BODY_RE_SRC: &str = r"(?is)<body\b[^>]*>(.*?)</body>";
pub(crate) const TAG_RE_SRC: &str = r"<[^>]+>";

fn body_re() -> &'static Regex {
    static RE: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    RE.get_or_init(|| Regex::new(BODY_RE_SRC).expect("BODY_RE"))
}

fn tag_re() -> &'static Regex {
    static RE: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    RE.get_or_init(|| Regex::new(TAG_RE_SRC).expect("TAG_RE"))
}

/// Python `novel_core._body_of(text)`: `<body ...>...</body>` content (dotall,
/// case-insensitive, non-greedy), or the whole text when there is no body.
pub fn body_of(text: &str) -> String {
    match body_re().captures(text) {
        Some(caps) => caps
            .get(1)
            .map(|m| m.as_str().to_owned())
            .unwrap_or_else(|| text.to_owned()),
        None => text.to_owned(),
    }
}

/// Python `novel_core._text_len(fragment)`: strip `<[^>]+>` tags then count
/// remaining non-whitespace characters (no style/script removal).
pub fn novel_text_len(fragment: &str) -> usize {
    let no_tags = tag_re().replace_all(fragment, "");
    no_tags.chars().filter(|c| !is_py_whitespace(*c)).count()
}

/// Image extensions counted by `resize_core.IMG_EXT`.
fn is_image_name(low: &str) -> bool {
    IMG_EXT.iter().any(|ext| low.ends_with(ext))
}

fn is_page_name(low: &str) -> bool {
    PAGE_EXT.iter().any(|ext| low.ends_with(ext))
}

/// Python `novel_core._cover_path(read, names)`: find the cover image listed
/// in the first OPF entry carrying `<meta name="cover" content="ID">`
/// (resolving the manifest item with that id) or an item with
/// `properties="...cover-image..."`. `read(name)` returns the entry bytes
/// (`None` on failure, like a Python exception inside the per-OPF try).
pub(crate) fn cover_path<F>(mut read: F, names: &[String]) -> Option<String>
where
    F: FnMut(&str) -> Option<Vec<u8>>,
{
    use regex::Regex;
    let mut name_set: HashSet<String> = HashSet::with_capacity(names.len());
    for n in names {
        name_set.insert(n.clone());
    }
    let lower_owned: HashMap<String, String> = {
        let mut m = HashMap::with_capacity(names.len());
        for n in names {
            m.insert(n.to_lowercase(), n.clone());
        }
        m
    };
    let lower_refs: HashMap<String, &str> = lower_owned
        .iter()
        .map(|(k, v)| (k.clone(), v.as_str()))
        .collect();

    let cover_meta =
        Regex::new(r#"(?i)<meta\b[^>]*name\s*=\s*["']cover["'][^>]*content\s*=\s*["']([^"']+)"#)
            .expect("cover meta regex");
    let cover_prop =
        Regex::new(r#"(?i)<item\b[^>]*properties\s*=\s*["'][^"']*cover-image[^"']*["'][^>]*>"#)
            .expect("cover prop regex");
    let item_href = Regex::new(r#"(?i)href\s*=\s*["']([^"']+)["']"#).expect("item href regex");

    for n in names {
        if !n.to_lowercase().ends_with(".opf") {
            continue;
        }
        let Some(bytes) = read(n) else {
            continue;
        };
        let opf = decode_utf8_ignore(&bytes);
        let mut href: Option<String> = None;
        if let Some(m) = cover_meta.captures(&opf) {
            let id = &m[1];
            let item_pat = format!(
                r#"(?i)<item\b[^>]*id\s*=\s*["']{}["'][^>]*>"#,
                regex::escape(id)
            );
            if let Ok(item_re) = Regex::new(&item_pat) {
                if let Some(item) = item_re.find(&opf) {
                    if let Some(hm) = item_href.captures(item.as_str()) {
                        href = Some(hm[1].to_owned());
                    }
                }
            }
        }
        if href.is_none() {
            if let Some(it) = cover_prop.find(&opf) {
                if let Some(hm) = item_href.captures(it.as_str()) {
                    href = Some(hm[1].to_owned());
                }
            }
        }
        if let Some(href) = href {
            let dir = posix_dirname(n);
            return resolve_zip_ref(&dir, &href, &name_set, &lower_refs);
        }
    }
    None
}

/// Python `posixpath.dirname`.
pub(crate) fn posix_dirname(path: &str) -> String {
    match path.rfind('/') {
        Some(i) => path[..i].to_owned(),
        None => String::new(),
    }
}

/// Python `novel_core._zip_ref(base, href, names, lower)` (shared with
/// `archive_prep::resolve_zip_ref`).
pub(crate) fn zip_ref(
    base: &str,
    href: &str,
    names: &HashSet<String>,
    lower: &HashMap<String, &str>,
) -> Option<String> {
    resolve_zip_ref(base, href, names, lower)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PageKind {
    Page,
    Gallery,
    Mixed,
}

/// Outcome of reading one archive page entry (for scan_novel's first loop).
struct ParsedPage {
    kind: PageKind,
    refs: Vec<String>,
}

/// Python `novel_core.scan_novel(path, target)`.
pub fn scan_novel(path: &Path, target: &NovelTarget) -> NovelScanInfo {
    let mut info = NovelScanInfo::new(path);
    match scan_novel_inner(path, target, &mut info) {
        Ok(()) => info,
        Err(msg) => {
            info.err = format!("读取失败：{msg}");
            info
        }
    }
}

fn scan_novel_inner(
    path: &Path,
    target: &NovelTarget,
    info: &mut NovelScanInfo,
) -> Result<(), String> {
    let file = fs::File::open(path).map_err(|e| e.to_string())?;
    let mut archive = ZipArchive::new(file).map_err(|e| zip_error_message(&e))?;
    let names = list_entry_names(&archive);

    // sizes: entry name -> Option<(w, h)>; errors leave the key absent.
    let mut sizes: HashMap<String, Option<(u32, u32)>> = HashMap::new();
    let mut all_imgs: HashSet<String> = HashSet::new();
    for n in &names {
        let low = n.to_lowercase();
        if !is_image_name(&low) {
            continue;
        }
        if n.starts_with("__MACOSX/") || basename(n).starts_with("._") {
            continue;
        }
        all_imgs.insert(n.clone());
        let mut entry = match archive.by_name(n) {
            Ok(e) => e,
            Err(_) => continue,
        };
        let mut head = Vec::new();
        let mut take = (&mut entry).take(65536);
        if take.read_to_end(&mut head).is_err() {
            continue;
        }
        sizes.insert(n.clone(), img_size_bytes(&head));
    }

    let name_set: HashSet<String> = names.iter().cloned().collect();
    let lower_owned: HashMap<String, String> = {
        let mut m = HashMap::with_capacity(names.len());
        for n in &names {
            m.insert(n.to_lowercase(), n.clone());
        }
        m
    };
    let lower_map: HashMap<String, &str> = lower_owned
        .iter()
        .map(|(k, v)| (k.clone(), v.as_str()))
        .collect();

    let mut parsed: Vec<ParsedPage> = Vec::new();
    let mut claimed: HashSet<String> = HashSet::new();

    for n in &names {
        let low = n.to_lowercase();
        if !is_page_name(&low) {
            continue;
        }
        let mut entry = match archive.by_name(n) {
            Ok(e) => e,
            Err(_) => continue,
        };
        let mut data = Vec::new();
        if entry.read_to_end(&mut data).is_err() {
            continue;
        }
        let txt = decode_utf8_ignore(&data);
        let body = body_of(&txt);
        let base = posix_dirname(n);

        // Only <img src> and <image href/xlink:href>; <a href> is not an image.
        let mut raw_refs: Vec<String> = Vec::new();
        for tag in IMG_TAG_RE.find_iter(&body) {
            if let Some(m) = SRC_RE.captures(tag.as_str()) {
                raw_refs.push(m[1].to_owned());
            }
        }
        for tag in SVG_IMAGE_TAG_RE.find_iter(&body) {
            if let Some(m) = HREF_RE.captures(tag.as_str()) {
                raw_refs.push(m[1].to_owned());
            }
        }
        if raw_refs.is_empty() {
            info.text += 1;
            continue;
        }
        let mut refs: Vec<String> = Vec::new();
        for rel in &raw_refs {
            let low_rel = rel.to_lowercase();
            if low_rel.starts_with("http:")
                || low_rel.starts_with("https:")
                || low_rel.starts_with("data:")
            {
                continue;
            }
            if let Some(p) = zip_ref(&base, rel, &name_set, &lower_map) {
                if name_set.contains(&p) {
                    claimed.insert(p.clone());
                }
                refs.push(p);
            }
        }
        let tl = novel_text_len(&body);
        let kind = if raw_refs.len() == 1 && tl < 10 {
            PageKind::Page
        } else if tl < 10 {
            PageKind::Gallery
        } else {
            PageKind::Mixed
        };
        parsed.push(ParsedPage { kind, refs });
    }

    let need_screen = |reference: &str| -> bool {
        let Some(Some((w0, h0))) = sizes.get(reference).copied() else {
            return false;
        };
        if w0.min(h0) < MIN_SIDE {
            return false;
        }
        let (tw, th, rot) = plan_page(w0, h0, target);
        rot != 0
            || (tw as f64 - w0 as f64).abs() > (w0 as f64 * TOLERANCE).max(2.0)
            || (th as f64 - h0 as f64).abs() > (h0 as f64 * TOLERANCE).max(2.0)
    };

    // First pass: page/gallery images claim their "screen-fit" targets.
    let mut page_used: HashSet<String> = HashSet::new();
    for pp in &parsed {
        match pp.kind {
            PageKind::Page => {
                if let Some(first) = pp.refs.first() {
                    if need_screen(first) {
                        info.need += 1;
                    }
                    if let Some(Some(size)) = sizes.get(first).copied() {
                        if size.0.min(size.1) >= MIN_SIDE {
                            page_used.insert(first.clone());
                        }
                    }
                }
            }
            PageKind::Gallery => {
                for r in &pp.refs {
                    if page_used.contains(r) {
                        continue;
                    }
                    if need_screen(r) {
                        info.need += 1;
                    }
                    if let Some(Some(size)) = sizes.get(r).copied() {
                        if size.0.min(size.1) >= MIN_SIDE {
                            page_used.insert(r.clone());
                        }
                    }
                }
            }
            PageKind::Mixed => {}
        }
    }

    // Second pass: counts + mixed-page inline images need a column-width fit.
    for pp in &parsed {
        match pp.kind {
            PageKind::Page | PageKind::Gallery => {
                info.page += 1;
            }
            PageKind::Mixed => {
                info.mixed += 1;
                for r in &pp.refs {
                    if page_used.contains(r) {
                        continue;
                    }
                    let Some(Some(size)) = sizes.get(r).copied() else {
                        continue;
                    };
                    if size.0.min(size.1) < MIN_SIDE {
                        continue;
                    }
                    let col = target.column;
                    if (size.0 as f64) < col as f64 * 0.6 {
                        continue;
                    }
                    if (size.0 as f64 - col as f64).abs() > (col as f64 * TOLERANCE).max(2.0) {
                        info.need += 1;
                    }
                }
            }
        }
    }

    // OPF cover: count toward `claimed`, and toward `need` when not referenced.
    {
        let cover = cover_path(
            |name| {
                let mut entry = archive.by_name(name).ok()?;
                let mut data = Vec::new();
                entry.read_to_end(&mut data).ok()?;
                Some(data)
            },
            &names,
        );
        if let Some(c) = &cover {
            if name_set.contains(c) {
                claimed.insert(c.clone());
            }
            if !parsed.iter().any(|pp| pp.refs.iter().any(|r| r == c)) && need_screen(c) {
                info.need += 1;
            }
        }
    }

    info.unrecognized = all_imgs.difference(&claimed).count() as u64;
    Ok(())
}

/// Python `scan_novel` across multiple paths with an explicit rayon pool
/// capped at 2 threads (`threads <= 1` runs sequentially).
pub fn scan_novel_paths(
    paths: &[PathBuf],
    target: &NovelTarget,
    threads: usize,
) -> Vec<NovelScanInfo> {
    let threads = threads.clamp(1, 16);
    if threads <= 1 || paths.len() <= 1 {
        return paths.iter().map(|p| scan_novel(p, target)).collect();
    }
    use rayon::prelude::*;
    match rayon::ThreadPoolBuilder::new().num_threads(threads).build() {
        Ok(pool) => pool.install(|| paths.par_iter().map(|p| scan_novel(p, target)).collect()),
        Err(_) => paths.iter().map(|p| scan_novel(p, target)).collect(),
    }
}

pub(crate) static IMG_TAG_RE: std::sync::LazyLock<Regex> =
    std::sync::LazyLock::new(|| Regex::new(r#"(?i)<img\b[^>]*?/?>"#).expect("IMG_RE"));
pub(crate) static SVG_IMAGE_TAG_RE: std::sync::LazyLock<Regex> =
    std::sync::LazyLock::new(|| Regex::new(r#"(?i)<image\b[^>]*?/?>"#).expect("SVG_IMG_RE"));
pub(crate) static SRC_RE: std::sync::LazyLock<Regex> =
    std::sync::LazyLock::new(|| Regex::new(r#"(?i)\bsrc\s*=\s*"([^"]+)""#).expect("SRC_RE"));
pub(crate) static HREF_RE: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
    Regex::new(r#"(?i)\b(?:xlink:)?href\s*=\s*"([^"]+)""#).expect("HREF_RE")
});

#[cfg(test)]
mod tests {
    use super::*;
    use crate::archive_prep::lower_name_map;
    use crate::novel::NovelTarget;

    #[test]
    fn body_of_and_text_len_follow_python_rules() {
        assert_eq!(body_of("<html><body class='x'>hi</body></html>"), "hi");
        assert_eq!(body_of("<p>no body</p>"), "<p>no body</p>");
        // style/script contents are NOT stripped by novel `_text_len`
        assert_eq!(novel_text_len("<style>.x{}</style><p>ab c</p>"), 7);
        assert_eq!(novel_text_len("<p>中文 测试</p>"), 4);
        assert_eq!(novel_text_len("<p>a\u{3000}b</p>"), 2);
    }

    #[test]
    fn kf8_and_page_ext_constants() {
        assert_eq!(PAGE_EXT, &[".xhtml", ".html", ".htm"]);
        assert_eq!(KF8_EXT, &[".mobi", ".azw3", ".azw", ".prc"]);
        assert_eq!(crate::comic_scan::EXT_EPUB, &[".epub"]);
    }

    #[test]
    fn cover_path_meta_and_property_forms() {
        let meta_opf = br#"<package><metadata><meta name="cover" content="c1"/></metadata><manifest><item id="c1" href="Images/cover.jpg" media-type="image/jpeg"/></manifest></package>"#;
        let prop_opf = br#"<package><manifest><item href="Images/c.jpg" properties="cover-image"/></manifest></package>"#;
        let names: Vec<String> = vec![
            "OEBPS/content.opf".into(),
            "OEBPS/Images/cover.jpg".into(),
            "OEBPS/Images/c.jpg".into(),
        ];
        let read_meta = |n: &str| -> Option<Vec<u8>> {
            if n == "OEBPS/content.opf" {
                Some(meta_opf.to_vec())
            } else {
                None
            }
        };
        assert_eq!(
            cover_path(read_meta, &names).as_deref(),
            Some("OEBPS/Images/cover.jpg")
        );
        let read_prop = |n: &str| -> Option<Vec<u8>> {
            if n == "OEBPS/content.opf" {
                Some(prop_opf.to_vec())
            } else {
                None
            }
        };
        assert_eq!(
            cover_path(read_prop, &names).as_deref(),
            Some("OEBPS/Images/c.jpg")
        );
        // missing opf readable -> None; empty names -> None
        assert_eq!(cover_path(|_| None, &names), None);
    }

    #[test]
    fn resolve_zip_ref_handles_case_and_percent() {
        let names = [
            "OEBPS/Images/初音.png".to_owned(),
            "OEBPS/Images/Cover.JPG".to_owned(),
        ];
        let set: HashSet<String> = names.iter().cloned().collect();
        let refs: Vec<&str> = names.iter().map(|s| s.as_str()).collect();
        let lower = lower_name_map(&refs);
        let pct = resolve_zip_ref(
            "OEBPS/Text",
            "../Images/%E5%88%9D%E9%9F%B3.png",
            &set,
            &lower,
        );
        assert_eq!(pct.as_deref(), Some("OEBPS/Images/初音.png"));
        let case = resolve_zip_ref("OEBPS/Text", "../images/cover.jpg", &set, &lower);
        assert_eq!(case.as_deref(), Some("OEBPS/Images/Cover.JPG"));
    }

    #[test]
    fn missing_archive_reports_readable_error() {
        let td =
            std::env::temp_dir().join(format!("mrz_nscan_{}_missing.epub", std::process::id()));
        let _ = fs::write(&td, b"not a zip");
        let t = NovelTarget::new(1440, 1920, 1300, true, 1);
        let info = scan_novel(&td, &t);
        assert_eq!(info.err, "读取失败：File is not a zip file");
        assert_eq!((info.page, info.mixed, info.text, info.need), (0, 0, 0, 0));
        let _ = fs::remove_file(&td);
    }
}
