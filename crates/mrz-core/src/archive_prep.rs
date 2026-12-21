//! Archive / EPUB path helpers and the PDF page-count interface (node 5 prep).
//!
//! ZIP read/write itself is selected and wrapped in node 6; PDFium integration
//! arrives in node 11. This module prepares the pure helpers that scanning will
//! share, mirroring `resize_core._rel_key` and `novel_core._ref_variants`
//! (percent decoding), plus the lowercase entry-name map used for
//! case-insensitive references.

use std::collections::{HashMap, HashSet};
use std::path::Path;

/// POSIX-ish `normpath` for archive-internal paths (no drive handling needed).
fn normalize_path(path: &str) -> String {
    let replaced = path.replace('\\', "/");
    let absolute = replaced.starts_with('/');
    let mut parts: Vec<&str> = Vec::new();
    for seg in replaced.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                if let Some(last) = parts.last() {
                    if *last != ".." {
                        parts.pop();
                        continue;
                    }
                }
                if !absolute {
                    parts.push("..");
                }
            }
            other => parts.push(other),
        }
    }
    let joined = parts.join("/");
    if absolute {
        format!("/{joined}")
    } else if joined.is_empty() {
        ".".to_owned()
    } else {
        joined
    }
}

/// Python `resize_core._rel_key`: `os.path.normpath(p).replace("\\", "/").lower()`.
pub fn rel_key(path: &str) -> String {
    normalize_path(path).to_lowercase()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Python `urllib.parse.unquote` for UTF-8 strings (percent-decoding only, `+`
/// is left untouched, invalid UTF-8 becomes U+FFFD like `errors="replace"`).
pub fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(h), Some(l)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                out.push((h << 4) | l);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Python `{n.lower(): n for n in zip_names}` (later duplicates win, as in Python).
pub fn lower_name_map<'a>(names: &[&'a str]) -> HashMap<String, &'a str> {
    let mut map = HashMap::with_capacity(names.len());
    for name in names {
        map.insert(name.to_lowercase(), *name);
    }
    map
}

/// Python `novel_core._ref_variants`: raw href (without fragment) plus its
/// percent-decoded form when they differ.
pub fn ref_variants(href: &str) -> Vec<String> {
    let rel = href.split('#').next().unwrap_or("").trim();
    if rel.is_empty() {
        return Vec::new();
    }
    let mut out = vec![rel.to_owned()];
    if rel.contains('%') {
        let dec = percent_decode(rel);
        if dec != rel {
            out.push(dec);
        }
    }
    out
}

fn join_zip_path(base: &str, rel: &str) -> String {
    let rel = rel.replace('\\', "/");
    if rel.starts_with('/') {
        return normalize_path(&rel);
    }
    if base.is_empty() {
        normalize_path(&rel)
    } else {
        normalize_path(&format!("{}/{}", base.trim_end_matches('/'), rel))
    }
}

/// Python `novel_core._zip_ref`: resolve a page-relative reference against the
/// exact zip entry set, then case-insensitively, trying percent-decoded variants
/// too. Returns the first normalised candidate even when nothing matches
/// (mirroring Python; callers check membership to decide "claimed").
pub fn resolve_zip_ref(
    base: &str,
    href: &str,
    names: &HashSet<String>,
    lower: &HashMap<String, &str>,
) -> Option<String> {
    let mut first: Option<String> = None;
    for rel in ref_variants(href) {
        let p = join_zip_path(base, &rel);
        if first.is_none() {
            first = Some(p.clone());
        }
        if names.contains(&p) {
            return Some(p);
        }
        if let Some(q) = lower.get(&p.to_lowercase()) {
            return Some((*q).to_owned());
        }
    }
    first
}

/// Error type for the deferred PDF probe.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PdfProbeError {
    /// PDFium / PDF backend is not wired up yet (nodes 6/11). Python's
    /// `scan_pdf` uses pypdfium2 (or pymupdf) and reports a missing-component
    /// error when neither is importable.
    Unsupported,
}

impl std::fmt::Display for PdfProbeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unsupported => f.write_str("PDF 页数探测组件不可用"),
        }
    }
}

impl std::error::Error for PdfProbeError {}

/// Placeholder PDF page-count probe interface.
///
/// Python `scan_pdf` needs the full page count plus page sizes; the Rust side
/// keeps this small interface so node 6/11 can plug a PDFium-backed
/// implementation in without touching callers. Always returns
/// `Err(PdfProbeError::Unsupported)` for now.
pub fn pdf_page_count_stub(_path: &Path) -> Result<u32, PdfProbeError> {
    Err(PdfProbeError::Unsupported)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rel_key_matches_python_style() {
        assert_eq!(rel_key("OEBPS/Text/../Images/X.PNG"), "oebps/images/x.png");
        assert_eq!(rel_key("a//b/./c"), "a/b/c");
        assert_eq!(rel_key("A\\B\\C.JPG"), "a/b/c.jpg");
        assert_eq!(rel_key(""), ".");
        assert_eq!(rel_key("../x/./y"), "../x/y");
        assert_eq!(rel_key("/a/../b"), "/b");
    }

    #[test]
    fn percent_decode_matches_urllib_unquote() {
        assert_eq!(
            percent_decode("Images/%E5%88%9D%E9%9F%B3.png"),
            "Images/初音.png"
        );
        assert_eq!(percent_decode("back%20cover.jpg"), "back cover.jpg");
        assert_eq!(percent_decode("100%"), "100%");
        assert_eq!(percent_decode("%ZZ"), "%ZZ");
        assert_eq!(percent_decode("a+b"), "a+b"); // unquote, not unquote_plus
        assert_eq!(percent_decode("%2f"), "/");
    }

    #[test]
    fn lower_name_map_picks_original_case() {
        let names = ["OEBPS/Images/Cover.JPG", "OEBPS/Images/初音.png"];
        let map = lower_name_map(&names);
        assert_eq!(
            map.get("oebps/images/cover.jpg").copied(),
            Some("OEBPS/Images/Cover.JPG")
        );
        assert_eq!(
            map.get("oebps/images/初音.png").copied(),
            Some("OEBPS/Images/初音.png")
        );
    }

    #[test]
    fn pdf_stub_reports_unsupported() {
        assert_eq!(
            pdf_page_count_stub(Path::new("whatever.pdf")),
            Err(PdfProbeError::Unsupported)
        );
    }

    #[test]
    fn ref_variants_and_zip_ref_resolution() {
        assert_eq!(
            ref_variants("../Images/a.png#frag"),
            vec!["../Images/a.png".to_owned()]
        );
        assert_eq!(
            ref_variants("../Images/%E5%88%9D%E9%9F%B3.png"),
            vec![
                "../Images/%E5%88%9D%E9%9F%B3.png".to_owned(),
                "../Images/初音.png".to_owned()
            ]
        );
        assert!(ref_variants("  ").is_empty());

        let names_vec = ["OEBPS/images/cover.jpg", "OEBPS/Images/初音.png"];
        let names: HashSet<String> = names_vec.iter().map(|s| s.to_string()).collect();
        let lower = lower_name_map(&names_vec);

        // case-insensitive resolution
        assert_eq!(
            resolve_zip_ref("OEBPS/Text", "../images/COVER.JPG", &names, &lower),
            Some("OEBPS/images/cover.jpg".to_owned())
        );
        // percent-decoded resolution
        assert_eq!(
            resolve_zip_ref(
                "OEBPS/Text",
                "../Images/%E5%88%9D%E9%9F%B3.png",
                &names,
                &lower
            ),
            Some("OEBPS/Images/初音.png".to_owned())
        );
        // missing target still returns the first normalised candidate
        assert_eq!(
            resolve_zip_ref("OEBPS/Text", "../Images/missing.png", &names, &lower),
            Some("OEBPS/Images/missing.png".to_owned())
        );
        // absolute-style href is not joined to base (posixpath.join semantics)
        assert_eq!(
            resolve_zip_ref("OEBPS/Text", "/abs/x.png", &names, &lower),
            Some("/abs/x.png".to_owned())
        );
    }
}
