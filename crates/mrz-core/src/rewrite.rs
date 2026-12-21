//! EPUB XHTML / CSS rewriting, ported from `resize_core.rewrite_html` /
//! `rewrite_css` (node 10).
//!
//! The regex replacements mirror the Python rules one-for-one:
//! 1. CSS `max-width: Npx` / `max-height: Npx` and JSON `"max-width":"Npx"`
//!    declarations become the target dimensions;
//! 2. `<meta name="viewport" content="...">` content becomes
//!    `width=W, height=H`; `width=..., height=...` pairs are rewritten;
//! 3. `<svg>...</svg>` blocks referencing a book image get
//!    `viewBox="0 0 tw th"` and their `<image>` tags get matching
//!    `width` / `height` (lookup: relative to the page, percent-space decoded,
//!    fragment/query stripped, lowercased normalised key, then basename first
//!    match in insertion order — same as Python's `base_index.setdefault`);
//! 4. `CSS_OVERRIDE` is appended before `</head>` (or after `<body ...>`) when
//!    the `/*mrz*/` marker is not present yet.
//!
//! String differences vs Python are covered by the oracle baseline in
//! `tools/oracle/baselines/epub_rewrite.json` (XHTML/CSS sha256 exact match).

use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::sync::LazyLock;

use regex::{Captures, Regex};

use crate::archive_prep::rel_key;
use crate::comic::Target;
use crate::html_util::{read_text_python, read_utf8_strict_newlines};

/// CSS override injected at the end of `<head>` (exact Python `CSS_OVERRIDE`).
pub const CSS_OVERRIDE: &str = "<style type=\"text/css\">/*mrz*/\n\
html,body{margin:0!important;padding:0!important;height:100%;}\n\
img,svg{max-width:100%!important;max-height:100%!important;}\n\
img{width:auto!important;height:auto!important;display:block;margin:0 auto;}\n\
svg{width:100%!important;height:100%!important;display:block;}\n\
</style>";

/// Ordered image size map (`rel_key -> (tw, th)`), mirroring Python's dict
/// insertion order so basename fallback picks the same first entry.
#[derive(Debug, Clone, Default)]
pub struct SizeMap {
    entries: Vec<(String, (u32, u32))>,
    index: HashMap<String, (u32, u32)>,
}

impl SizeMap {
    pub fn new() -> Self {
        Self::default()
    }

    /// Python `size_map[key] = value`: overwrites keep the original position.
    pub fn insert(&mut self, key: String, size: (u32, u32)) {
        if let Some(existing) = self.index.get_mut(&key) {
            *existing = size;
            if let Some(slot) = self.entries.iter_mut().find(|(k, _)| *k == key) {
                slot.1 = size;
            }
        } else {
            self.index.insert(key.clone(), size);
            self.entries.push((key, size));
        }
    }

    pub fn get(&self, key: &str) -> Option<(u32, u32)> {
        self.index.get(key).copied()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, (u32, u32))> {
        self.entries.iter().map(|(k, v)| (k.as_str(), *v))
    }

    /// Python `base_index.setdefault(k.rsplit("/", 1)[-1], v)`: first entry in
    /// insertion order whose last path segment equals `base`.
    pub fn basename_first(&self, base: &str) -> Option<(u32, u32)> {
        self.entries
            .iter()
            .find(|(k, _)| k.rsplit('/').next() == Some(base))
            .map(|(_, v)| *v)
    }
}

static RE_CSS_MAX_WIDTH: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)max-width\s*:\s*\d+(?:\.\d+)?px").unwrap());
static RE_CSS_MAX_HEIGHT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)max-height\s*:\s*\d+(?:\.\d+)?px").unwrap());
static RE_JSON_MAX_WIDTH: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?i)"max-width"\s*:\s*"\d+(?:\.\d+)?px""#).unwrap());
static RE_JSON_MAX_HEIGHT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?i)"max-height"\s*:\s*"\d+(?:\.\d+)?px""#).unwrap());
static RE_VIEWPORT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?i)(<meta[^>]*name\s*=\s*["']viewport["'][^>]*content\s*=\s*["'])([^"']*)(["'])"#,
    )
    .unwrap()
});
static RE_WH: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)(width\s*=\s*)(\d+)(\s*,\s*height\s*=\s*)(\d+)").unwrap());
static RE_SVG_BLOCK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?is)<svg\b.*?</svg>").unwrap());
static RE_HREF_VALUE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?i)(?:xlink:href|href)\s*=\s*["']([^"']+)["']"#).unwrap());
static RE_HREF_PRESENT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)(?:xlink:href|href)\s*=").unwrap());
static RE_HAS_VIEWBOX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)viewBox\s*=").unwrap());
static RE_VIEWBOX_VALUE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?i)(viewBox\s*=\s*["'])[^"']*(["'])"#).unwrap());
static RE_IMAGE_TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)<image\b[^>]*>").unwrap());
static RE_WIDTH_ATTR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?i)\bwidth\s*=\s*["']\d+(?:\.\d+)?["']"#).unwrap());
static RE_HEIGHT_ATTR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?i)\bheight\s*=\s*["']\d+(?:\.\d+)?["']"#).unwrap());
static RE_HEAD_CLOSE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)</head\s*>").unwrap());
static RE_BODY_OPEN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)(<body[^>]*>)").unwrap());

/// Python `os.path.join(dir, href)` + `normpath` on archive-internal `/` paths.
fn join_rel(dir: &str, href: &str) -> String {
    let href = href.replace('\\', "/");
    if href.starts_with('/') {
        return href;
    }
    if dir.is_empty() {
        href
    } else {
        format!("{}/{}", dir.trim_end_matches('/'), href)
    }
}

/// Python `rewrite_html` nested `_lookup(href)`:
/// - strip percent-encoded spaces (`%20` only, like Python),
/// - strip `#fragment` then `?query`,
/// - resolve relative to the page dir -> normalised lowercase key in `size_map`,
/// - fall back to the first basename match.
fn lookup_size(href: &str, page_dir: Option<&str>, size_map: &SizeMap) -> Option<(u32, u32)> {
    let step1 = href.replace("%20", " ");
    let no_frag = step1.split('#').next().unwrap_or("");
    let h = no_frag.split('?').next().unwrap_or("");
    if let Some(dir) = page_dir {
        let joined = join_rel(dir, h);
        let key = rel_key(&joined);
        if let Some(size) = size_map.get(&key) {
            return Some(size);
        }
        let base = key.rsplit('/').next().unwrap_or(&key);
        return size_map.basename_first(base);
    }
    // root=None: Python's absolute-path lookup never hits relative keys; only
    // the basename fallback can match.
    let key = rel_key(h);
    let base = key.rsplit('/').next().unwrap_or(&key);
    size_map.basename_first(base)
}

/// Python `rewrite_html._fix_svg(block)`.
fn fix_svg(block: &str, page_dir: Option<&str>, size_map: &SizeMap) -> String {
    let mut size: Option<(u32, u32)> = None;
    for caps in RE_HREF_VALUE.captures_iter(block) {
        let h = &caps[1];
        let low = h.to_lowercase();
        if low.starts_with("http:") || low.starts_with("https:") || low.starts_with("data:") {
            continue;
        }
        if let Some(found) = lookup_size(h, page_dir, size_map) {
            size = Some(found);
            break;
        }
    }
    let Some((sw, sh)) = size else {
        return block.to_owned();
    };
    let vb = format!("0 0 {} {}", sw, sh);
    let mut out = if RE_HAS_VIEWBOX.is_match(block) {
        RE_VIEWBOX_VALUE
            .replacen(block, 1, |caps: &Captures| {
                format!("{}{}{}", &caps[1], vb, &caps[2])
            })
            .into_owned()
    } else {
        // The outer `<svg\b...` match starts at byte 0 with `<svg` (any case);
        // Python injects a lowercase `<svg viewBox="...">` before the rest.
        format!("<svg viewBox=\"{}\"{}", vb, &block[4..])
    };
    out = RE_IMAGE_TAG
        .replace_all(&out, |caps: &Captures| {
            let tag = &caps[0];
            if !RE_HREF_PRESENT.is_match(tag) {
                return tag.to_owned();
            }
            let tag = RE_WIDTH_ATTR.replacen(tag, 1, |_: &Captures| format!("width=\"{}\"", sw));
            let tag = RE_HEIGHT_ATTR.replacen(&tag, 1, |_: &Captures| format!("height=\"{}\"", sh));
            tag.into_owned()
        })
        .into_owned();
    out
}

/// Pure text transformation of Python `rewrite_html` (file I/O excluded).
///
/// `page_dir` is the page's directory relative to the EPUB work root (e.g.
/// `Some("OEBPS/Text")`), or `None` when Python's `root` argument was not set
/// (basename fallback only).
pub fn rewrite_html_text(
    html: &str,
    target: &Target,
    size_map: &SizeMap,
    page_dir: Option<&str>,
) -> String {
    let mut t = html.to_owned();

    // 1) CSS max-width / max-height declarations
    let w_rule = format!("max-width:{}px", target.w);
    let h_rule = format!("max-height:{}px", target.h);
    t = RE_CSS_MAX_WIDTH
        .replace_all(&t, w_rule.as_str())
        .into_owned();
    t = RE_CSS_MAX_HEIGHT
        .replace_all(&t, h_rule.as_str())
        .into_owned();
    let w_json = format!("\"max-width\":\"{}px\"", target.w);
    let h_json = format!("\"max-height\":\"{}px\"", target.h);
    t = RE_JSON_MAX_WIDTH
        .replace_all(&t, w_json.as_str())
        .into_owned();
    t = RE_JSON_MAX_HEIGHT
        .replace_all(&t, h_json.as_str())
        .into_owned();

    // 2) viewport meta + width/height pairs
    t = RE_VIEWPORT
        .replace_all(&t, |caps: &Captures| {
            format!(
                "{}width={}, height={}{}",
                &caps[1], target.w, target.h, &caps[3]
            )
        })
        .into_owned();
    t = RE_WH
        .replace_all(&t, |caps: &Captures| {
            format!("{}{}{}{}", &caps[1], target.w, &caps[3], target.h)
        })
        .into_owned();

    // 3) svg viewBox / <image> sizes
    t = RE_SVG_BLOCK
        .replace_all(&t, |caps: &Captures| fix_svg(&caps[0], page_dir, size_map))
        .into_owned();

    // 4) append CSS override once
    if !t.contains("/*mrz*/") {
        if RE_HEAD_CLOSE.is_match(&t) {
            t = RE_HEAD_CLOSE
                .replacen(&t, 1, |_: &Captures| format!("{}</head>", CSS_OVERRIDE))
                .into_owned();
        } else if RE_BODY_OPEN.is_match(&t) {
            t = RE_BODY_OPEN
                .replacen(&t, 1, |caps: &Captures| {
                    format!("{}{}", &caps[1], CSS_OVERRIDE)
                })
                .into_owned();
        }
    }
    t
}

/// Compute the page directory relative to `root` (None if the path is outside).
fn relative_page_dir(path: &Path, root: &Path) -> Option<String> {
    let rel = path.strip_prefix(root).ok()?;
    let comps: Vec<String> = rel
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    if comps.len() <= 1 {
        return Some(String::new());
    }
    Some(comps[..comps.len() - 1].join("/"))
}

/// Python `resize_core.rewrite_html(path, target, size_map, log, root=None)`.
/// Returns true when the file was changed and written.
pub fn rewrite_html_file(
    path: &Path,
    target: &Target,
    size_map: &SizeMap,
    root: Option<&Path>,
) -> bool {
    let Some(text) = read_text_python(path) else {
        return false;
    };
    let page_dir = root.and_then(|root| relative_page_dir(path, root));
    let out = rewrite_html_text(&text, target, size_map, page_dir.as_deref());
    out != text && fs::write(path, out.as_bytes()).is_ok()
}

/// Pure text transformation of Python `rewrite_css`.
pub fn rewrite_css_text(css: &str, target: &Target) -> String {
    let w_rule = format!("max-width:{}px", target.w);
    let h_rule = format!("max-height:{}px", target.h);
    let t = RE_CSS_MAX_WIDTH.replace_all(css, w_rule.as_str());
    let t = RE_CSS_MAX_HEIGHT.replace_all(&t, h_rule.as_str());
    t.into_owned()
}

/// Python `resize_core.rewrite_css(path, target)` (UTF-8 strict read only).
pub fn rewrite_css_file(path: &Path, target: &Target) -> bool {
    let Some(orig) = read_utf8_strict_newlines(path) else {
        return false;
    };
    let out = rewrite_css_text(&orig, target);
    out != orig && fs::write(path, out.as_bytes()).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target() -> Target {
        Target::new(1440, 1920)
    }

    fn size_map() -> SizeMap {
        let mut m = SizeMap::new();
        m.insert("oebps/images/ill.png".to_owned(), (1440, 1920));
        m.insert("oebps/images/wide.png".to_owned(), (1440, 720));
        m
    }

    #[test]
    fn viewport_and_max_width_rewrites() {
        let html = "<html><head><meta name=\"viewport\" content=\"width=600, height=800\"/>\
<style>img{max-width: 100.5px; max-height:800px}</style>\
<script>var o={\"max-width\":\"600px\",\"max-height\":\"800px\"};</script></head><body></body></html>";
        let out = rewrite_html_text(html, &target(), &SizeMap::new(), Some("OEBPS/Text"));
        assert!(out.contains("<meta name=\"viewport\" content=\"width=1440, height=1920\"/>"));
        assert!(out.contains("max-width:1440px"));
        assert!(out.contains("max-height:1920px"));
        assert!(out.contains("\"max-width\":\"1440px\""));
        assert!(out.contains("\"max-height\":\"1920px\""));
        // width=..., height=... pairs are rewritten everywhere
        assert!(out.contains("width=1440, height=1920"));
        // CSS override appended once before </head>
        assert_eq!(out.matches("/*mrz*/").count(), 1);
        assert!(out.contains(&format!("{}</head>", CSS_OVERRIDE)));
    }

    #[test]
    fn svg_viewbox_and_image_dims_follow_size_map() {
        let html = "<head></head><body><svg viewBox=\"0 0 600 800\"><image xlink:href=\"../Images/ill.png\" x=\"0\" y=\"0\" width=\"600\" height=\"800\"/></svg></body>";
        let out = rewrite_html_text(html, &target(), &size_map(), Some("OEBPS/Text"));
        assert!(out.contains("viewBox=\"0 0 1440 1920\""));
        assert!(out.contains("width=\"1440\" height=\"1920\""));
        // no viewBox: injected after `<svg`
        let no_vb = "<body><svg width=\"100\" height=\"200\"><image href=\"../Images/ill.png\" width=\"100\" height=\"200\"/></svg></body>";
        let out2 = rewrite_html_text(no_vb, &target(), &size_map(), Some("OEBPS/Text"));
        assert!(out2.contains("<svg viewBox=\"0 0 1440 1920\" width=\"100\" height=\"200\">"));
        assert!(out2.contains("width=\"1440\" height=\"1920\""));
        // percent-space href + basename fallback + uppercase handling
        let pct = "<body><svg viewBox=\"0 0 1 1\"><image xlink:href=\"../images/ILL.PNG?x=1#f\" width=\"1\" height=\"1\"/></svg></body>";
        let out3 = rewrite_html_text(pct, &target(), &size_map(), Some("OEBPS/Text"));
        assert!(out3.contains("viewBox=\"0 0 1440 1920\""));
        assert!(out3.contains("width=\"1440\" height=\"1920\""));
        // http/data refs are ignored; unknown image keeps the block unchanged
        let ext = "<body><svg viewBox=\"0 0 5 5\"><image xlink:href=\"https://x/y.png\" width=\"5\" height=\"5\"/></svg></body>";
        let out4 = rewrite_html_text(ext, &target(), &size_map(), Some("OEBPS/Text"));
        assert!(out4.contains("viewBox=\"0 0 5 5\""));
        assert!(out4.contains("width=\"5\" height=\"5\""));
    }

    #[test]
    fn css_override_prefers_head_then_body_and_is_idempotent() {
        let body_only = "<html><body class=\"b\"><p>x</p></body></html>";
        let once = rewrite_html_text(body_only, &target(), &SizeMap::new(), Some(""));
        assert!(once.contains("<body class=\"b\"><style type=\"text/css\">/*mrz*/"));
        let twice = rewrite_html_text(&once, &target(), &SizeMap::new(), Some(""));
        assert_eq!(once, twice, "rewrite must be idempotent");
        // file with neither head nor body: no override, unchanged
        let plain = "<p>hello</p>";
        assert_eq!(
            rewrite_html_text(plain, &target(), &SizeMap::new(), None),
            plain
        );
    }

    #[test]
    fn css_file_rewrite_rules() {
        assert_eq!(
            rewrite_css_text("img{max-width: 99.9px;max-height:100px}", &target()),
            "img{max-width:1440px;max-height:1920px}"
        );
        assert_eq!(
            rewrite_css_text("/* nothing */", &target()),
            "/* nothing */"
        );
    }
}
