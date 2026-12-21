//! Novel-mode XHTML rewriting, ported from `MangaResize/novel_core.py`
//! (nodes 15–16).
//!
//! Rules mirrored one-for-one from Python:
//! - `_xml_ok`: ElementTree parse; on failure substitute the `_NAMED_ENT`
//!   named entities with numeric references, drop `<!DOCTYPE ...>`, retry;
//! - `_fix_svg_attrs`: first `<svg ...>` tag gets fixed pixel `width`/`height`
//!   (via `_put_attr`), `preserveAspectRatio="xMidYMid meet"` when missing and
//!   a `max-width:100%;max-height:100%` style; then the first
//!   `viewBox="0 0 W H"` and the first `<image ... width/height="N">` are
//!   rewritten to the target size;
//! - `_img_fixed`: strip the first `width`/`height` attributes and set
//!   `style="max-width:100%;max-height:100%;height:auto;object-fit:contain"`
//!   (replacing an existing double-quoted `style` attribute);
//! - `_drop_viewport`: remove every `<meta ... viewport ...>` tag;
//! - `_do_page`: full-page illustration (`svg` with `viewBox="0 0 W H"` ->
//!   kind A, otherwise first `<img>` -> kind B): resolve the image against
//!   the page directory (fragment stripped, percent variants, filesystem
//!   isfile), skip missing/unreadable/<`MIN_SIDE`, plan with `_plan_page`
//!   (rotate then fit), mark `page_used`, queue a job unless already near,
//!   rewrite SVG/img attributes and drop viewport;
//! - `_do_mixed`: gallery pages (`gallery = true`) fit every image like a
//!   full-page illustration and claim `page_used`; mixed pages scale inline
//!   images (>= `MIN_SIDE` and width >= 60% of the column width) to the
//!   column width (`nh = max(2, round(h0 * col / w0))`, banker's rounding)
//!   without rotating or touching page structure; images already in
//!   `page_used` are shared and counted in `st.shared`; viewport is dropped
//!   only when the page text changed.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::{Captures, Regex};

use crate::archive_prep::ref_variants;
use crate::epub_process::Job;
use crate::image_probe::img_size_file;
use crate::novel::{plan_page, NovelTarget, MIN_SIDE, TOLERANCE};
use crate::novel_scan::{body_of, named_ent};

/// Counters mirroring the `st` dict in `novel_core.process_epub_novel`.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct RewriteStats {
    pub page: usize,
    pub mixed: usize,
    pub text: usize,
    pub skip: usize,
    pub same: usize,
    pub done: usize,
    pub rot: usize,
    pub inline: usize,
    pub broke: usize,
    pub shared: usize,
    pub gal: usize,
    pub cover: usize,
}

// ---------------------------------------------------------------------------
// regex helpers
// ---------------------------------------------------------------------------

static RE_SVG_OPEN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)<svg\b[^>]*>").unwrap());
static RE_SVG_PAGE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?i)<svg\b[^>]*\bviewBox\s*=\s*"0 0 (\d+)\s+(\d+)""#).unwrap());
static RE_SVG_BLOCK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?is)<svg\b.*?</svg>").unwrap());
static RE_IMG_TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)<img\b[^>]*?/?>").unwrap());
static RE_SRC: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?i)\bsrc\s*=\s*"([^"]+)""#).unwrap());
static RE_HREF: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?i)\b(?:xlink:)?href\s*=\s*"([^"]+)""#).unwrap());
static RE_META_TAG: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)<meta\b[^>]*?/?>").unwrap());
static RE_VIEWBOX_NUM: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(viewBox\s*=\s*"0 0 )\d+\s+\d+(")"#).unwrap());
static RE_IMAGE_WIDTH_NUM: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(<image\b[^>]*?\bwidth\s*=\s*")\d+(")"#).unwrap());
static RE_IMAGE_HEIGHT_NUM: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(<image\b[^>]*?\bheight\s*=\s*")\d+(")"#).unwrap());
static RE_PRESERVE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"preserveAspectRatio\s*=").unwrap());
static RE_STYLE_OPEN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(\bstyle\s*=\s*")"#).unwrap());
static RE_STYLE_VALUE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"\bstyle\s*=\s*"([^"]*)""#).unwrap());
static RE_TAG_NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^<[a-zA-Z:]+").unwrap());
static RE_IMG_WIDTH_ATTR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"\s+\bwidth\s*=\s*"[^"]*""#).unwrap());
static RE_IMG_HEIGHT_ATTR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"\s+\bheight\s*=\s*"[^"]*""#).unwrap());
static RE_STYLE_FULL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"\bstyle\s*=\s*"[^"]*""#).unwrap());
static RE_NAMED_ENT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"&([a-zA-Z][a-zA-Z0-9]*);").unwrap());
static RE_DOCTYPE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)<!DOCTYPE[^>]*>").unwrap());

// ---------------------------------------------------------------------------
// Python `_xml_ok`
// ---------------------------------------------------------------------------

/// Python `novel_core._xml_ok(text)`: whether `text` parses as XML (original,
/// or after named-entity substitution + DOCTYPE removal). Used before/after a
/// rewrite so pages that were already malformed are not blamed on us.
pub fn xml_ok(text: &str) -> bool {
    if roxmltree::Document::parse(text).is_ok() {
        return true;
    }
    let t = RE_NAMED_ENT.replace_all(text, |caps: &Captures| match named_ent(&caps[1]) {
        Some(num) => format!("&#{};", num),
        None => caps[0].to_owned(),
    });
    let t = RE_DOCTYPE.replace_all(&t, "");
    roxmltree::Document::parse(&t).is_ok()
}

// ---------------------------------------------------------------------------
// Python `_put_attr` / `_fix_svg_attrs` / `_img_fixed` / `_drop_viewport`
// ---------------------------------------------------------------------------

/// Python `novel_core._put_attr(tag, name, value)`.
fn put_attr(tag: &str, name: &str, value: &str) -> String {
    let esc = regex::escape(name);
    let has_pat = format!(r"\b{}\s*=", esc);
    if let Ok(has_re) = Regex::new(&has_pat) {
        if has_re.is_match(tag) {
            let val_pat = format!(r#"(\b{}\s*=\s*")[^"]*(")"#, esc);
            if let Ok(val_re) = Regex::new(&val_pat) {
                return val_re
                    .replacen(tag, 1, |c: &Captures| {
                        format!("{}{}{}", &c[1], value, &c[2])
                    })
                    .into_owned();
            }
            return tag.to_owned();
        }
    }
    match RE_TAG_NAME.find(tag) {
        Some(m) => {
            let mut out = String::with_capacity(tag.len() + name.len() + value.len() + 4);
            out.push_str(&tag[..m.end()]);
            out.push_str(&format!(" {}=\"{}\"", name, value));
            out.push_str(&tag[m.end()..]);
            out
        }
        None => tag.to_owned(),
    }
}

fn fix_svg_tag(tag: &str, tw: u32, th: u32) -> String {
    let mut tag = put_attr(tag, "width", &tw.to_string());
    tag = put_attr(&tag, "height", &th.to_string());
    if !RE_PRESERVE.is_match(&tag) {
        tag = put_attr(&tag, "preserveAspectRatio", "xMidYMid meet");
    }
    let cap = "max-width:100%;max-height:100%";
    if RE_STYLE_OPEN.is_match(&tag) {
        // Node 17 idempotency fix (intentional deviation from Python): Python
        // unconditionally prepends `cap;` to an existing style attribute, so
        // re-running the processor on its own output grows
        // `style="cap;cap;…"` on every pass. Skip the prefix when the style
        // already starts with the cap; first-run output is unchanged (source
        // books in the corpus have no pre-capped svg style).
        let already_capped = RE_STYLE_VALUE
            .captures(&tag)
            .map(|c| c[1].starts_with(cap))
            .unwrap_or(false);
        if !already_capped {
            tag = RE_STYLE_OPEN
                .replacen(&tag, 1, |c: &Captures| format!("{}{};", &c[1], cap))
                .into_owned();
        }
    } else if tag.trim_end().ends_with("/>") {
        let t = tag.trim_end();
        tag = format!("{} style=\"{}\"/>", t[..t.len() - 2].trim_end(), cap);
    } else {
        let t = tag.trim_end();
        let body = t
            .strip_suffix('>')
            .map(|s| s.trim_end())
            .unwrap_or(t.trim_end());
        tag = format!("{} style=\"{}\">", body, cap);
    }
    tag
}

/// Python `novel_core._fix_svg_attrs(text, tw, th)`.
pub fn fix_svg_attrs(text: &str, tw: u32, th: u32) -> String {
    let mut out = RE_SVG_OPEN
        .replacen(text, 1, |caps: &Captures| fix_svg_tag(&caps[0], tw, th))
        .into_owned();
    out = RE_VIEWBOX_NUM
        .replacen(&out, 1, |caps: &Captures| {
            format!("{}{} {}{}", &caps[1], tw, th, &caps[2])
        })
        .into_owned();
    out = RE_IMAGE_WIDTH_NUM
        .replacen(&out, 1, |caps: &Captures| {
            format!("{}{}{}", &caps[1], tw, &caps[2])
        })
        .into_owned();
    out = RE_IMAGE_HEIGHT_NUM
        .replacen(&out, 1, |caps: &Captures| {
            format!("{}{}{}", &caps[1], th, &caps[2])
        })
        .into_owned();
    out
}

/// Python `novel_core._img_fixed(tag, tw, th)` (sizes are ignored by Python).
pub fn img_fixed(tag: &str, _tw: u32, _th: u32) -> String {
    let tag = RE_IMG_WIDTH_ATTR
        .replacen(tag, 1, |_: &Captures| String::new())
        .into_owned();
    let tag = RE_IMG_HEIGHT_ATTR
        .replacen(&tag, 1, |_: &Captures| String::new())
        .into_owned();
    let style = "max-width:100%;max-height:100%;height:auto;object-fit:contain";
    if RE_STYLE_FULL.is_match(&tag) {
        return RE_STYLE_FULL
            .replacen(&tag, 1, |_: &Captures| format!("style=\"{}\"", style))
            .into_owned();
    }
    let trimmed = tag.trim_end();
    let tail = if trimmed.ends_with("/>") { "/>" } else { ">" };
    let body = trimmed[..trimmed.len() - tail.len()].trim_end();
    format!("{} style=\"{}\"{}", body, style, tail)
}

/// Python `novel_core._drop_viewport(text)`.
pub fn drop_viewport(text: &str) -> String {
    RE_META_TAG
        .replace_all(text, |caps: &Captures| {
            let tag = &caps[0];
            if tag.to_lowercase().contains("viewport") {
                String::new()
            } else {
                tag.to_owned()
            }
        })
        .into_owned()
}

// ---------------------------------------------------------------------------
// filesystem path resolution mirroring Python `_resolve` + `normpath`
// ---------------------------------------------------------------------------

/// Lexical path normalisation mirroring Windows `ntpath.normpath`: collapse
/// `.`, repeated separators and `..` without touching the filesystem.
pub fn normalize_fs_path(path: &Path) -> PathBuf {
    use std::ffi::OsString;
    use std::path::Component;
    let mut prefix: Option<OsString> = None;
    let mut has_root = false;
    let mut parts: Vec<OsString> = Vec::new();
    for comp in path.components() {
        match comp {
            Component::Prefix(p) => prefix = Some(p.as_os_str().to_os_string()),
            Component::RootDir => has_root = true,
            Component::CurDir => {}
            Component::ParentDir => match parts.last() {
                Some(last) if last != ".." => {
                    parts.pop();
                }
                _ => {
                    if !has_root {
                        parts.push("..".into());
                    }
                }
            },
            Component::Normal(s) => parts.push(s.to_os_string()),
        }
    }
    let mut out = PathBuf::new();
    if let Some(p) = prefix {
        out.push(p);
    }
    if has_root {
        out.push(std::path::MAIN_SEPARATOR_STR);
    }
    for p in parts {
        out.push(p);
    }
    if out.as_os_str().is_empty() {
        out.push(".");
    }
    out
}

/// Python `novel_core._resolve(base, href)`:
/// strip `#fragment`/whitespace, reject remote/data/mailto, try raw then
/// percent-decoded variants (`archive_prep::ref_variants`), return the first
/// existing file, else the first normalised candidate (caller checks is_file).
pub(crate) fn resolve_href(base_dir: &Path, href: &str) -> Option<PathBuf> {
    let href = href.split('#').next().unwrap_or("").trim();
    if href.is_empty() {
        return None;
    }
    let low = href.to_lowercase();
    if low.starts_with("http:")
        || low.starts_with("https:")
        || low.starts_with("data:")
        || low.starts_with("mailto:")
    {
        return None;
    }
    let mut first: Option<PathBuf> = None;
    for rel in ref_variants(href) {
        let rel_os = if std::path::MAIN_SEPARATOR == '\\' {
            rel.replace('/', "\\")
        } else {
            rel.replace('\\', "/")
        };
        let p = normalize_fs_path(&base_dir.join(rel_os));
        if first.is_none() {
            first = Some(p.clone());
        }
        if p.is_file() {
            return Some(p);
        }
    }
    first
}

/// Python `os.path.relpath(p, work).replace(os.sep, "/")` for normalised
/// paths under the work directory (falls back to `..` components otherwise).
pub fn rel_to_work(work_norm: &Path, p_norm: &Path) -> String {
    if let Ok(rel) = p_norm.strip_prefix(work_norm) {
        return rel
            .components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join("/");
    }
    let wc: Vec<_> = work_norm.components().collect();
    let pc: Vec<_> = p_norm.components().collect();
    let mut common = 0usize;
    while common < wc.len() && common < pc.len() {
        let a = wc[common].as_os_str().to_string_lossy().to_lowercase();
        let b = pc[common].as_os_str().to_string_lossy().to_lowercase();
        if a != b {
            break;
        }
        common += 1;
    }
    let mut out: Vec<String> = Vec::new();
    for _ in common..wc.len() {
        out.push("..".to_owned());
    }
    for c in &pc[common..] {
        out.push(c.as_os_str().to_string_lossy().into_owned());
    }
    out.join("/")
}

// ---------------------------------------------------------------------------
// `_do_page` / `_do_mixed`
// ---------------------------------------------------------------------------

fn within_tolerance(value: u32, base: u32) -> bool {
    (value as f64 - base as f64).abs() <= (base as f64 * TOLERANCE).max(2.0)
}

/// `decide(p)` inside Python `_do_mixed`: returns
/// `(tw, th, rot, needs_resample)` or `None` when the image is unusable/small.
fn decide_mixed(
    p: &Path,
    target: &NovelTarget,
    col: u32,
    gallery: bool,
) -> Option<(u32, u32, u8, bool)> {
    let (w0, h0) = img_size_file(p)?;
    if w0.min(h0) < MIN_SIDE {
        return None;
    }
    if gallery {
        let (tw, th, rot) = plan_page(w0, h0, target);
        let near = rot == 0 && within_tolerance(tw, w0) && within_tolerance(th, h0);
        return Some((tw, th, rot, !near));
    }
    // Mixed pages: scale to exactly the column width; leave clearly small
    // images (width < 60% of the column) alone.
    if (w0 as f64) < col as f64 * 0.6 {
        return Some((w0, h0, 0, false));
    }
    let nh = (h0 as f64 * col as f64 / w0 as f64)
        .round_ties_even()
        .max(2.0) as u32;
    let near = within_tolerance(w0, col) && within_tolerance(h0, nh);
    Some((col, nh, 0, !near))
}

/// Python `novel_core._do_page` (full-page illustration page).
pub(crate) fn do_page(
    page_abs: &Path,
    text: &str,
    target: &NovelTarget,
    jobs: &mut Vec<Job>,
    st: &mut RewriteStats,
    page_used: &mut HashSet<PathBuf>,
) -> String {
    let base = page_abs.parent().unwrap_or_else(|| Path::new(""));
    let body = body_of(text);

    let (kind_a, href_opt) = if let Some(m) = RE_SVG_PAGE.captures(&body) {
        let start = m.get(0).map(|x| x.start()).unwrap_or(0);
        let block = match body[start..].find("</svg>") {
            Some(rel) => &body[start..start + rel],
            None => &body[start..],
        };
        (true, RE_HREF.captures(block).map(|c| c[1].to_owned()))
    } else {
        let hm = RE_IMG_TAG
            .find(&body)
            .and_then(|t| RE_SRC.captures(t.as_str()))
            .map(|c| c[1].to_owned());
        (false, hm)
    };
    let Some(href) = href_opt else {
        st.skip += 1;
        return text.to_owned();
    };
    let Some(p) = resolve_href(base, &href) else {
        st.skip += 1;
        return text.to_owned();
    };
    if !p.is_file() {
        st.skip += 1;
        return text.to_owned();
    }
    let Some((w0, h0)) = img_size_file(&p) else {
        st.skip += 1;
        return text.to_owned();
    };
    if w0.min(h0) < MIN_SIDE {
        st.skip += 1;
        return text.to_owned();
    }

    page_used.insert(p.clone());
    let (tw, th, rot) = plan_page(w0, h0, target);
    if rot != 0 {
        st.rot += 1;
    }

    let near = within_tolerance(tw, w0) && within_tolerance(th, h0);
    if rot == 0 && near {
        st.same += 1;
    } else {
        jobs.push(Job {
            src: p.clone(),
            tw,
            th,
            rot,
        });
        st.done += 1;
    }

    let out = if kind_a {
        fix_svg_attrs(text, tw, th)
    } else {
        RE_IMG_TAG
            .replacen(text, 1, |caps: &Captures| img_fixed(&caps[0], tw, th))
            .into_owned()
    };
    drop_viewport(&out)
}

#[allow(clippy::too_many_arguments)]
fn handle_svg(
    block: &str,
    base: &Path,
    target: &NovelTarget,
    col: u32,
    gallery: bool,
    jobs: &mut Vec<Job>,
    st: &mut RewriteStats,
    page_used: &mut HashSet<PathBuf>,
) -> String {
    let Some(hm) = RE_HREF.captures(block) else {
        return block.to_owned();
    };
    let Some(p) = resolve_href(base, &hm[1]) else {
        return block.to_owned();
    };
    if !p.is_file() {
        return block.to_owned();
    }
    if page_used.contains(&p) {
        st.shared += 1;
        return block.to_owned();
    }
    let Some((tw, th, rot, resize)) = decide_mixed(&p, target, col, gallery) else {
        return block.to_owned();
    };
    if gallery {
        page_used.insert(p.clone());
    }
    if resize {
        jobs.push(Job {
            src: p.clone(),
            tw,
            th,
            rot,
        });
        st.done += 1;
        st.inline += 1;
    }
    fix_svg_attrs(block, tw, th)
}

#[allow(clippy::too_many_arguments)]
fn handle_img(
    tag: &str,
    base: &Path,
    target: &NovelTarget,
    col: u32,
    gallery: bool,
    jobs: &mut Vec<Job>,
    st: &mut RewriteStats,
    page_used: &mut HashSet<PathBuf>,
) -> String {
    let Some(sm) = RE_SRC.captures(tag) else {
        return tag.to_owned();
    };
    let Some(p) = resolve_href(base, &sm[1]) else {
        return tag.to_owned();
    };
    if !p.is_file() {
        return tag.to_owned();
    }
    if page_used.contains(&p) {
        st.shared += 1;
        return tag.to_owned();
    }
    let Some((tw, th, rot, resize)) = decide_mixed(&p, target, col, gallery) else {
        return tag.to_owned();
    };
    if gallery {
        page_used.insert(p.clone());
    }
    if resize {
        jobs.push(Job {
            src: p.clone(),
            tw,
            th,
            rot,
        });
        st.done += 1;
        st.inline += 1;
    }
    img_fixed(tag, tw, th)
}

/// Python `novel_core._do_mixed` (`gallery=false` for mixed pages,
/// `gallery=true` for gallery pages).
#[allow(clippy::too_many_arguments)]
pub(crate) fn do_mixed(
    page_abs: &Path,
    text: &str,
    target: &NovelTarget,
    jobs: &mut Vec<Job>,
    st: &mut RewriteStats,
    page_used: &mut HashSet<PathBuf>,
    gallery: bool,
) -> String {
    let base = page_abs.parent().unwrap_or_else(|| Path::new(""));
    let col = target.column;
    let new1 = {
        let jobs_ref = &mut *jobs;
        let st_ref = &mut *st;
        let used_ref = &mut *page_used;
        RE_SVG_BLOCK
            .replace_all(text, |caps: &Captures| {
                handle_svg(
                    &caps[0], base, target, col, gallery, jobs_ref, st_ref, used_ref,
                )
            })
            .into_owned()
    };
    let new2 = {
        let jobs_ref = &mut *jobs;
        let st_ref = &mut *st;
        let used_ref = &mut *page_used;
        RE_IMG_TAG
            .replace_all(&new1, |caps: &Captures| {
                handle_img(
                    &caps[0], base, target, col, gallery, jobs_ref, st_ref, used_ref,
                )
            })
            .into_owned()
    };
    if new2 != text {
        drop_viewport(&new2)
    } else {
        text.to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xml_ok_matches_python_examples() {
        assert!(xml_ok("<html><body><p>a</p></body></html>"));
        assert!(xml_ok(
            "<!DOCTYPE html><html xmlns=\"http://www.w3.org/1999/xhtml\"><body>&nbsp;</body></html>"
        ));
        assert!(!xml_ok("<html><body><p>unclosed</body></html>"));
        assert!(!xml_ok("<html><body>a & b</body></html>"));
        assert!(!xml_ok("<html><body>&unknown;</body></html>"));
    }

    #[test]
    fn fix_svg_attrs_matches_python_rules() {
        let text = r#"<div><svg width="100%" height="100%" viewBox="0 0 600 800"><image xlink:href="a.png" width="600" height="800"/></svg></div>"#;
        let out = fix_svg_attrs(text, 1440, 1920);
        assert!(out.contains(r#"<svg preserveAspectRatio="xMidYMid meet""#));
        assert!(out.contains(r#"width="1440""#));
        assert!(out.contains(r#"height="1920""#));
        assert!(out.contains(r#"viewBox="0 0 1440 1920""#));
        assert!(out.contains(r#"style="max-width:100%;max-height:100%">"#));
        assert!(out.contains(r#"<image xlink:href="a.png" width="1440" height="1920"/>"#));
        // existing style gets the cap prepended; existing preserveAspectRatio wins
        let with_style = r#"<svg style="x:1" preserveAspectRatio="none" viewBox="0 0 10 20"><image width="10" height="20" href="b.png"/></svg>"#;
        let out2 = fix_svg_attrs(with_style, 100, 200);
        assert!(out2.contains(r#"style="max-width:100%;max-height:100%;x:1""#));
        assert!(out2.contains(r#"preserveAspectRatio="none""#));
        assert!(out2.contains(r#"viewBox="0 0 100 200""#));
        // Node 17: applying the rewrite again is idempotent (Python would
        // prepend `cap;` a second time).
        let out2_again = fix_svg_attrs(&out2, 100, 200);
        assert_eq!(out2_again, out2);
        assert!(!out2_again.contains("max-width:100%;max-height:100%;max-width:100%"));
        // self-closing svg without style
        let self_closing = r#"<svg width="1" viewBox="0 0 5 5" />"#;
        let out3 = fix_svg_attrs(self_closing, 8, 9);
        assert!(out3.contains(r#"width="8""#));
        assert!(out3.contains(r#"height="9""#));
        assert!(out3.contains(r#"viewBox="0 0 8 9""#));
        assert!(out3.contains(r#"style="max-width:100%;max-height:100%"/>"#));
    }

    #[test]
    fn img_fixed_replaces_or_appends_style() {
        let out = img_fixed(
            r#"<img src="a.png" width="600" height="800" alt="x"/>"#,
            10,
            20,
        );
        assert_eq!(
            out,
            r#"<img src="a.png" alt="x" style="max-width:100%;max-height:100%;height:auto;object-fit:contain"/>"#
        );
        let out2 = img_fixed(r#"<IMG SRC="b.png" style="color:red">"#, 1, 2);
        assert_eq!(
            out2,
            r#"<IMG SRC="b.png" style="max-width:100%;max-height:100%;height:auto;object-fit:contain">"#
        );
    }

    #[test]
    fn drop_viewport_removes_only_viewport_metas() {
        let html = r#"<head><meta charset="utf-8"/><meta name="viewport" content="width=1"/><meta name="other" content="viewport"/></head>"#;
        let out = drop_viewport(html);
        assert!(!out.contains("width=1"));
        assert!(out.contains(r#"<meta charset="utf-8"/>"#));
        // Python checks "viewport" in tag.lower(); other meta mentioning viewport also dropped
        assert!(!out.contains(r#"name="other""#));
    }

    #[test]
    fn resolve_href_handles_fragment_percent_and_missing() {
        let td = std::env::temp_dir().join(format!("mrz_nresolve_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&td);
        std::fs::create_dir_all(td.join("Text")).unwrap();
        std::fs::create_dir_all(td.join("Images")).unwrap();
        std::fs::write(td.join("Images/初音.png"), b"x").unwrap();
        std::fs::write(td.join("Images/cover.jpg"), b"x").unwrap();
        let base = td.join("Text");
        // percent-encoded non-ASCII entry
        let p = resolve_href(&base, "../Images/%E5%88%9D%E9%9F%B3.png#frag").unwrap();
        assert_eq!(p, normalize_fs_path(&td.join("Images/初音.png")));
        // case-insensitive on Windows filesystem: href casing preserved in the
        // returned path but is_file() sees the real file.
        let p2 = resolve_href(&base, "../images/COVER.JPG").unwrap();
        assert!(p2.is_file());
        // remote/data/mailto rejected; missing returns first candidate
        assert!(resolve_href(&base, "https://x/y.png").is_none());
        assert!(resolve_href(&base, "data:image/png;base64,xx").is_none());
        assert!(resolve_href(&base, "mailto:a@b").is_none());
        let missing = resolve_href(&base, "../Images/nope.png").unwrap();
        assert!(!missing.is_file());
        let _ = std::fs::remove_dir_all(&td);
    }

    fn tmp_dir(tag: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!(
            "mrz_nrewrite_{}_{}_{}",
            std::process::id(),
            tag,
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(p.join("Text")).unwrap();
        std::fs::create_dir_all(p.join("Images")).unwrap();
        p
    }

    fn png(path: &Path, w: u32, h: u32) {
        image::RgbImage::from_pixel(w, h, image::Rgb([200, 208, 216]))
            .save(path)
            .unwrap();
    }

    #[test]
    fn do_page_4x3_no_rotation_and_2x1_rotation() {
        let td = tmp_dir("page");
        png(&td.join("Images/p43.png"), 800, 600);
        png(&td.join("Images/wide.png"), 1200, 600);
        let target = NovelTarget::new(1440, 1920, 1300, true, 1);

        // 4:3 landscape is NOT rotated (ratio 1.333 < ROT_RATIO 1.35); it is
        // fit to the screen: scale=min(1440/800,1920/600)=1.8 -> 1440x1080.
        let page = normalize_fs_path(&td.join("Text/p43.xhtml"));
        let text = "<html><head><meta name=\"viewport\" content=\"width=1\"/></head><body><svg width=\"100%\" viewBox=\"0 0 800 600\"><image href=\"../Images/p43.png\" width=\"800\" height=\"600\"/></svg></body></html>";
        let mut st = RewriteStats::default();
        let mut jobs: Vec<Job> = Vec::new();
        let mut used: HashSet<PathBuf> = HashSet::new();
        let out = do_page(&page, text, &target, &mut jobs, &mut st, &mut used);
        assert_eq!(st.rot, 0);
        assert_eq!(st.skip, 0);
        assert_eq!(jobs.len(), 1);
        assert_eq!((jobs[0].tw, jobs[0].th, jobs[0].rot), (1440, 1080, 0));
        assert_eq!(used.len(), 1);
        assert!(out.contains(r#"viewBox="0 0 1440 1080""#));
        assert!(!out.contains("name=\"viewport\""));

        // 2:1 wide rotates clockwise then fits: swapped 600x1200 -> 960x1920.
        let page2 = normalize_fs_path(&td.join("Text/wide.xhtml"));
        let text2 = "<html><body><svg viewBox=\"0 0 1200 600\"><image href=\"../Images/wide.png\" width=\"1200\" height=\"600\"/></svg></body></html>";
        let mut st2 = RewriteStats::default();
        let mut jobs2: Vec<Job> = Vec::new();
        let mut used2: HashSet<PathBuf> = HashSet::new();
        let out2 = do_page(&page2, text2, &target, &mut jobs2, &mut st2, &mut used2);
        assert_eq!(st2.rot, 1);
        assert_eq!(jobs2.len(), 1);
        assert_eq!((jobs2[0].tw, jobs2[0].th, jobs2[0].rot), (960, 1920, 1));
        assert!(out2.contains(r#"viewBox="0 0 960 1920""#));
        let _ = std::fs::remove_dir_all(&td);
    }

    #[test]
    fn do_page_skips_missing_and_small_images() {
        let td = tmp_dir("skip");
        png(&td.join("Images/small.png"), 300, 200);
        let target = NovelTarget::new(1440, 1920, 1300, true, 1);
        let page = normalize_fs_path(&td.join("Text/p.xhtml"));

        let text = "<html><body><img src=\"../Images/missing.png\"/></body></html>";
        let mut st = RewriteStats::default();
        let mut jobs = Vec::new();
        let mut used = HashSet::new();
        let out = do_page(&page, text, &target, &mut jobs, &mut st, &mut used);
        assert_eq!(out, text);
        assert_eq!(st.skip, 1);
        assert!(jobs.is_empty());

        let text2 = "<html><body><img src=\"../Images/small.png\"/></body></html>";
        let mut st2 = RewriteStats::default();
        let mut used2 = HashSet::new();
        let out2 = do_page(&page, text2, &target, &mut jobs, &mut st2, &mut used2);
        assert_eq!(out2, text2);
        assert_eq!(st2.skip, 1);
        assert!(used2.is_empty());
        let _ = std::fs::remove_dir_all(&td);
    }

    #[test]
    fn do_mixed_boundaries_column_scaling_and_shared_skip() {
        let td = tmp_dir("mixed");
        png(&td.join("Images/huge.png"), 2400, 1200);
        png(&td.join("Images/mid.png"), 800, 600);
        png(&td.join("Images/small.png"), 300, 200);
        png(&td.join("Images/narrow.png"), 500, 800);
        png(&td.join("Images/shared.png"), 1200, 600);
        let target = NovelTarget::new(1440, 1920, 1300, true, 1);
        let page = normalize_fs_path(&td.join("Text/m.xhtml"));
        let text = concat!(
            "<html><head><meta name=\"viewport\" content=\"width=720\" /></head><body>",
            "<p>混排页正文足够长。</p>",
            "<img src=\"../Images/huge.png\" width=\"2400\" height=\"1200\"/>",
            "<img src=\"../Images/mid.png\"/>",
            "<img src=\"../Images/small.png\" width=\"300\" height=\"200\"/>",
            "<img src=\"../Images/narrow.png\"/>",
            "<img src=\"../Images/missing.png\"/>",
            "<img src=\"../Images/shared.png\"/>",
            "</body></html>"
        );
        let shared_path = normalize_fs_path(&td.join("Images/shared.png"));
        let mut page_used: HashSet<PathBuf> = HashSet::from([shared_path.clone()]);
        let mut st = RewriteStats::default();
        let mut jobs: Vec<Job> = Vec::new();
        let out = do_mixed(
            &page,
            text,
            &target,
            &mut jobs,
            &mut st,
            &mut page_used,
            false,
        );

        // huge 2400x1200 -> col 1300, nh=round(1200*1300/2400)=650
        // mid 800x600 (>= 0.6*1300=780) -> nh=round(600*1300/800)=975
        // small (<780) and shared (in page_used) and missing: no job.
        // narrow.png 500x800 has min side >= MIN_SIDE so `decide` returns
        // (w0,h0,0,false): no resize job, but its <img> tag gets `_img_fixed`.
        let dims: Vec<(u32, u32, u8)> = jobs.iter().map(|j| (j.tw, j.th, j.rot)).collect();
        assert_eq!(dims, vec![(1300, 650, 0), (1300, 975, 0)]);
        assert_eq!(st.shared, 1);
        assert_eq!(st.inline, 2);
        assert!(out.contains(r#"<img src="../Images/huge.png" style="max-width:100%;max-height:100%;height:auto;object-fit:contain"/>"#));
        assert!(out.contains(
            r#"<img src="../Images/narrow.png" style="max-width:100%;max-height:100%;height:auto;object-fit:contain"/>"#
        ));
        // images whose short side < MIN_SIDE are returned as None by decide:
        // the tag is untouched (Python returns the original tag string).
        assert!(out.contains(r#"<img src="../Images/small.png" width="300" height="200"/>"#));
        assert!(out.contains(r#"<img src="../Images/missing.png"/>"#));
        assert!(out.contains(r#"<img src="../Images/shared.png"/>"#));
        // viewport dropped because page changed; no rotations in mixed mode
        assert!(!out.contains("name=\"viewport\""));
        assert!(jobs.iter().all(|j| j.rot == 0));

        // A mixed page whose only image reference is missing stays untouched
        // (including its viewport meta), matching Python's `new != text` guard.
        let text_missing =
            "<html><head><meta name=\"viewport\" content=\"width=720\"/></head><body><p>正文</p><img src=\"../Images/missing.png\"/></body></html>";
        let mut used2 = HashSet::new();
        let mut jobs2 = Vec::new();
        let mut st2 = RewriteStats::default();
        let out2 = do_mixed(
            &page,
            text_missing,
            &target,
            &mut jobs2,
            &mut st2,
            &mut used2,
            false,
        );
        assert_eq!(out2, text_missing);
        assert!(jobs2.is_empty());

        // Gallery mode claims page_used, rotates 2:1 wide and fits to screen.
        let gal = concat!(
            "<html><body>",
            "<img src=\"../Images/shared.png\"/>",
            "<img src=\"../Images/small.png\"/>",
            "</body></html>"
        );
        let mut used3: HashSet<PathBuf> = HashSet::new();
        let mut jobs3 = Vec::new();
        let mut st3 = RewriteStats::default();
        let out3 = do_mixed(&page, gal, &target, &mut jobs3, &mut st3, &mut used3, true);
        // shared.png 1200x600 rotates -> 960x1920; small 300x200 < MIN_SIDE skipped by decide
        let dims3: Vec<(u32, u32, u8)> = jobs3.iter().map(|j| (j.tw, j.th, j.rot)).collect();
        assert_eq!(dims3, vec![(960, 1920, 1)]);
        assert!(used3.contains(&shared_path));
        assert_eq!(st3.inline, 1);
        assert!(out3.contains(
            r#"<img src="../Images/shared.png" style="max-width:100%;max-height:100%;height:auto;object-fit:contain"/>"#
        ));
        // gallery images below MIN_SIDE are skipped by `decide` (no style change)
        assert!(out3.contains(r#"<img src="../Images/small.png"/>"#));
        let _ = std::fs::remove_dir_all(&td);
    }

    #[test]
    fn rel_to_work_matches_python_relpath_shape() {
        let work = normalize_fs_path(Path::new("D:/w/MangaResizeRust/work"));
        let p = normalize_fs_path(Path::new("D:/w/MangaResizeRust/work/OEBPS/Text/a.xhtml"));
        assert_eq!(rel_to_work(&work, &p), "OEBPS/Text/a.xhtml");
        let up = normalize_fs_path(Path::new("D:/w/MangaResizeRust/other/b.png"));
        assert_eq!(rel_to_work(&work, &up), "../other/b.png");
    }
}
