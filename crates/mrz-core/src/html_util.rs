//! HTML / text helpers shared by comic scanning (node 9) and EPUB rewriting (node 10).
//!
//! Ports the pure text pieces of `resize_core.py`:
//! - `text_chars`: strip `<style>` / `<script>` blocks and `<!-- ... -->` comments
//!   (dotall, case-insensitive), strip `<[^>]+>` tags, count remaining
//!   non-whitespace characters (Python `str` code points);
//! - Python `bytes.decode("utf-8", "ignore")` and text-mode universal-newline
//!   translation (`\r\n` / `\r` -> `\n`);
//! - `rewrite_html` file reading: UTF-8 strict, on `UnicodeDecodeError` fall back
//!   to `gb18030` with `errors="ignore"`;
//! - `ntpath.splitext` / basename semantics used by `resize_core.out_name`.

use std::fs;
use std::path::Path;

/// Python `str.isspace()` / regex `\s`: Rust `char::is_whitespace` is the
/// Unicode `White_Space` property; Python additionally treats U+001C..U+001F
/// (file/group/record/unit separators) as whitespace.
fn py_is_space(c: char) -> bool {
    c.is_whitespace() || matches!(c, '\u{1c}'..='\u{1f}')
}

/// Python `re.sub(r"\s", "", t)` test on a single char.
pub(crate) fn is_py_whitespace(c: char) -> bool {
    py_is_space(c)
}

/// Python `re.sub(r"<[^>]+>", "", s)`: a `<` followed by at least one non-`>`
/// character and a closing `>`.
pub(crate) fn strip_tags(s: &str) -> String {
    if !s.contains('<') {
        return s.to_owned();
    }
    let mut out = String::with_capacity(s.len());
    let mut copied = 0usize;
    let mut i = 0usize;
    while let Some(rel) = s[i..].find('<') {
        let lt = i + rel;
        let rest = &s[lt + 1..];
        match rest.find('>') {
            Some(r) if r >= 1 => {
                let gt = lt + 1 + r;
                out.push_str(&s[copied..lt]);
                copied = gt + 1;
                i = gt + 1;
            }
            _ => {
                // `<>` (r == 0) or no `>`: not a `<[^>]+>` match; keep scanning.
                i = lt + 1;
            }
        }
    }
    out.push_str(&s[copied..]);
    out
}

fn starts_with_ignore_case(hay: &str, at: usize, needle_lower: &str) -> bool {
    let Some(slice) = hay.get(at..at + needle_lower.len()) else {
        return false;
    };
    slice.eq_ignore_ascii_case(needle_lower)
}

fn find_ignore_case(hay: &str, from: usize, needle_lower: &str) -> Option<usize> {
    let bytes = hay.as_bytes();
    let needle = needle_lower.as_bytes();
    if needle.is_empty() || bytes.len() < needle.len() {
        return None;
    }
    let mut i = from;
    while i + needle.len() <= bytes.len() {
        if hay.is_char_boundary(i) && bytes[i..i + needle.len()].eq_ignore_ascii_case(needle) {
            return Some(i);
        }
        i += 1;
    }
    None
}

/// Python `\b` boundary check right after `name` ending at byte offset `at`:
/// next char must not be a word character (`\w`: alphanumerics or underscore).
fn is_word_boundary_at(s: &str, at: usize) -> bool {
    match s[at..].chars().next() {
        None => true,
        Some(c) => !(c.is_alphanumeric() || c == '_'),
    }
}

/// If a noise block (`<style ...>...</style\s*>` / `<script ...>...</script\s*>`
/// / `<!-- ... -->`) starts at `lt` (which must be a `<`), return its exclusive end.
fn noise_match_at(html: &str, lt: usize) -> Option<usize> {
    if !html[lt..].starts_with('<') {
        return None;
    }
    // Comment: `<!--.*?-->` (dotall, non-greedy).
    if html[lt..].starts_with("<!--") {
        let after = lt + 4;
        let rel = html[after..].find("-->")?;
        return Some(after + rel + 3);
    }
    // `<style\b[^>]*>` or `<script\b[^>]*>`
    let (name, close_prefix) = if starts_with_ignore_case(html, lt + 1, "style") {
        ("style", "</style")
    } else if starts_with_ignore_case(html, lt + 1, "script") {
        ("script", "</script")
    } else {
        return None;
    };
    let name_end = lt + 1 + name.len();
    if !is_word_boundary_at(html, name_end) {
        return None;
    }
    let gt_rel = html[name_end..].find('>')?;
    let open_end = name_end + gt_rel + 1;
    // Closing tag: `</name\s*>` case-insensitive; search later occurrences.
    let mut search = open_end;
    while let Some(cp) = find_ignore_case(html, search, close_prefix) {
        let after_name = cp + close_prefix.len();
        let mut idx = after_name;
        let mut ok = true;
        loop {
            match html[idx..].chars().next() {
                Some(c) if is_py_whitespace(c) => idx += c.len_utf8(),
                Some('>') => {
                    idx += 1;
                    break;
                }
                _ => {
                    ok = false;
                    break;
                }
            }
        }
        if ok {
            return Some(idx);
        }
        search = cp + 1;
    }
    None
}

/// Python `resize_core.text_chars`: visible character count after removing
/// style/script blocks, comments, tags and whitespace.
pub fn text_chars(html: &str) -> usize {
    if html.is_empty() {
        return 0;
    }
    // 1) strip noise blocks, replacing each with a single space
    let mut no_noise = String::with_capacity(html.len());
    let mut copied = 0usize;
    let mut i = 0usize;
    while let Some(rel) = html[i..].find('<') {
        let lt = i + rel;
        if let Some(end) = noise_match_at(html, lt) {
            no_noise.push_str(&html[copied..lt]);
            no_noise.push(' ');
            copied = end;
            i = end;
        } else {
            i = lt + 1;
        }
    }
    no_noise.push_str(&html[copied..]);
    // 2) strip tags, 3) count non-whitespace code points
    let visible = strip_tags(&no_noise);
    visible.chars().filter(|c| !is_py_whitespace(*c)).count()
}

/// Python `bytes.decode("utf-8", "ignore")`: drop invalid byte sequences.
pub fn decode_utf8_ignore(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len());
    let mut rest = bytes;
    loop {
        match std::str::from_utf8(rest) {
            Ok(s) => {
                out.push_str(s);
                break;
            }
            Err(e) => {
                let valid = e.valid_up_to();
                if valid > 0 {
                    // SAFETY: `valid_up_to` guarantees valid UTF-8 for this prefix.
                    if let Ok(s) = std::str::from_utf8(&rest[..valid]) {
                        out.push_str(s);
                    }
                }
                match e.error_len() {
                    Some(len) => rest = &rest[valid + len..],
                    None => break, // truncated sequence at the end: ignore
                }
            }
        }
    }
    out
}

/// Python text-mode universal newlines: `\r\n` and lone `\r` become `\n`.
pub fn normalize_newlines(s: &str) -> String {
    if !s.contains('\r') {
        return s.to_owned();
    }
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\r' {
            if chars.peek() == Some(&'\n') {
                chars.next();
            }
            out.push('\n');
        } else {
            out.push(c);
        }
    }
    out
}

/// `open(path, encoding="utf-8", errors="ignore").read()` (text guard).
pub fn read_utf8_ignore_newlines(path: &Path) -> Option<String> {
    let bytes = fs::read(path).ok()?;
    let text = decode_utf8_ignore(&bytes);
    Some(normalize_newlines(&text))
}

/// Decode GB18030 dropping malformed sequences (Python `gb18030`, `errors="ignore"`).
pub fn decode_gb18030_ignore(bytes: &[u8]) -> String {
    match encoding_rs::GB18030.decode_without_bom_handling_and_without_replacement(bytes) {
        Some(cow) => cow.into_owned(),
        None => encoding_rs::GB18030
            .decode_without_bom_handling(bytes)
            .0
            .into_owned(),
    }
}

/// Strict UTF-8 + universal-newline translation (`rewrite_css` reading).
pub fn read_utf8_strict_newlines(path: &Path) -> Option<String> {
    let bytes = fs::read(path).ok()?;
    let text = std::str::from_utf8(&bytes).ok()?;
    Some(normalize_newlines(text))
}

/// `rewrite_html` / `rewrite_css` reading: UTF-8 strict, fallback GB18030
/// `errors="ignore"`, then Python universal-newline translation.
pub fn read_text_python(path: &Path) -> Option<String> {
    let bytes = fs::read(path).ok()?;
    let text = match std::str::from_utf8(&bytes) {
        Ok(s) => s.to_owned(),
        Err(_) => decode_gb18030_ignore(&bytes),
    };
    Some(normalize_newlines(&text))
}

/// Python `ntpath.basename` for paths that may use either separator.
pub fn basename(path: &str) -> &str {
    match path.rfind(['/', '\\']) {
        Some(i) => &path[i + 1..],
        None => path,
    }
}

/// Python `ntpath.splitext` on a file name (no directory), returning
/// `(base, ext)`; leading dots are part of the base, a trailing dot is an
/// empty extension (`"a."` -> `("a", ".")`).
pub fn split_ext(name: &str) -> (&str, &str) {
    let sep_index: i64 = match name.rfind(['/', '\\']) {
        Some(i) => i as i64,
        None => -1,
    };
    let dot_index: i64 = match name.rfind('.') {
        Some(i) => i as i64,
        None => -1,
    };
    if dot_index > sep_index {
        let mut filename_index = (sep_index + 1) as usize;
        let dot_idx = dot_index as usize;
        while filename_index < dot_idx {
            let ch = name[filename_index..].chars().next().unwrap_or('.');
            if ch != '.' {
                return (&name[..dot_idx], &name[dot_idx..]);
            }
            filename_index += ch.len_utf8();
        }
    }
    (name, "")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_chars_matches_python_rules() {
        // style/script/comments are invisible, tags stripped, whitespace ignored
        assert_eq!(text_chars("<p>abc 123</p>"), 6);
        assert_eq!(text_chars("<style>.x{content:'12345'}</style><p>hi</p>"), 2);
        assert_eq!(text_chars("<SCRIPT type='x'>var a=1;</SCRIPT><p>ok</p>"), 2);
        assert_eq!(text_chars("<!-- comment --><p>hi</p>"), 2);
        assert_eq!(text_chars("<p>中文 测试</p>"), 4);
        // case-insensitive closing with trailing whitespace
        assert_eq!(text_chars("<style>x</STYLE  ><p>a</p>"), 1);
        // `<styles>` is not a style tag (word boundary): only its tags are stripped
        assert_eq!(text_chars("<styles>x</styles>"), 1);
        // unclosed style tag is left as text after tag stripping
        assert_eq!(text_chars("<style>abc"), 3);
        // closing tag may carry whitespace before `>`
        assert_eq!(text_chars("<script>a</script\n><p>x</p>"), 1);
        assert_eq!(text_chars("<style>x</style\x0c><p>y</p>"), 1);
        // `<[^>]+>` requires at least one char inside
        assert_eq!(text_chars("<>a<b>"), 3);
    }

    #[test]
    fn text_chars_angle_bracket_edges() {
        // Python: re.sub(r"<[^>]+>", "", "<>a<b>") -> "<>a" -> 3 visible chars
        assert_eq!(text_chars("<>a<b>"), 3);
        assert_eq!(text_chars("a < b"), 3); // lone `<` stays visible
        assert_eq!(text_chars("a <> b"), 4); // `<>` stays visible
                                             // unicode whitespace (full-width space) is ignored like Python \s
        assert_eq!(text_chars("<p>a\u{3000}b</p>"), 2);
    }

    #[test]
    fn utf8_ignore_drops_invalid_bytes() {
        let bytes = b"ok\xff\xfe bad\xe4\xb8 end";
        assert_eq!(decode_utf8_ignore(bytes), "ok bad end");
        // truncated multi-byte sequence at the end is dropped
        assert_eq!(decode_utf8_ignore(b"ab\xe4\xb8"), "ab");
        assert_eq!(decode_utf8_ignore(b"\x89PNG\r\n"), "PNG\r\n");
    }

    #[test]
    fn newline_normalization_like_python_text_mode() {
        assert_eq!(normalize_newlines("a\r\nb\rc\nd"), "a\nb\nc\nd");
        assert_eq!(normalize_newlines("plain\n"), "plain\n");
    }

    #[test]
    fn gb18030_fallback_decodes_chinese() {
        let (bytes, _, _) = encoding_rs::GB18030.encode("中文测试");
        assert_eq!(decode_gb18030_ignore(&bytes), "中文测试");
    }

    #[test]
    fn split_ext_matches_ntpath_cases() {
        assert_eq!(split_ext("书.epub"), ("书", ".epub"));
        assert_eq!(split_ext("a..b.epub"), ("a..b", ".epub"));
        assert_eq!(split_ext(".hidden"), (".hidden", ""));
        assert_eq!(split_ext("..x.epub"), ("..x", ".epub"));
        assert_eq!(split_ext("a."), ("a", "."));
        assert_eq!(split_ext("plain"), ("plain", ""));
        assert_eq!(split_ext("tar.gz"), ("tar", ".gz"));
    }
}
