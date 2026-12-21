//! Comic processing dispatcher (nodes 11-12), mirroring
//! `resize_core.process_file`: EPUB -> `process_epub`, ZIP/CBZ ->
//! `process_zip`, PDF -> `process_pdf`, MOBI/AZW3/AZW/PRC -> `process_kf8`,
//! otherwise `不支持的格式：<ext>`.

use std::path::Path;

use crate::comic::{Options, Target};
use crate::epub_process::{process_epub, ProcessResult};
use crate::html_util::{basename, split_ext};
use crate::kf8_process::process_kf8;
use crate::pdf_process::process_pdf;
use crate::zip_process::process_zip;

/// Lowercase extension including the leading dot (Python `os.path.splitext(path)[1].lower()`).
pub fn file_ext_lower(path: &Path) -> String {
    split_ext(basename(&path.to_string_lossy()))
        .1
        .to_lowercase()
}

/// Python `resize_core.process_file`.
pub fn process_file<F: FnMut(&str)>(
    src: &Path,
    dst: &Path,
    target: &Target,
    opts: &Options,
    log: F,
) -> ProcessResult {
    let ext = file_ext_lower(src);
    match ext.as_str() {
        ".epub" => process_epub(src, dst, target, opts, log),
        ".zip" | ".cbz" => process_zip(src, dst, target, opts, log),
        ".pdf" => process_pdf(src, dst, target, opts, log),
        ".mobi" | ".azw3" | ".azw" | ".prc" => process_kf8(src, dst, target, opts, log),
        _ => ProcessResult::fail(format!("不支持的格式：{ext}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unsupported_extension_message_matches_python() {
        let target = Target::new(1440, 1920);
        let opts = Options::new("spline", 2);
        let res = process_file(
            Path::new("D:/x/book.txt"),
            Path::new("D:/x/out.txt"),
            &target,
            &opts,
            |_| {},
        );
        assert!(!res.ok);
        assert_eq!(res.msg, "不支持的格式：.txt");
        assert_eq!(file_ext_lower(Path::new("D:/x/BOOK.MOBI")), ".mobi");
    }
}
