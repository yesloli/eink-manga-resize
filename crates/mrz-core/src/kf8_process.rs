//! KF8 / MOBI + Calibre pipeline and interactions (node 12).
//!
//! Mirrors `resize_core.process_kf8` and the two Python UIs' Calibre gate:
//! - `kf8_gate`: pure decision helper equivalent to `studio/backend.py::start`
//!   (`kf8 and not calibre and not skip_kf8` -> `NeedsCalibre { count }`;
//!   `skip_kf8` with missing Calibre -> skip those files; otherwise proceed);
//! - `process_kf8`: resolve Calibre (`opts.calibre` non-empty, else
//!   `env_tools::find_calibre(None)`), convert input to a temporary EPUB with
//!   `ebook-convert <src> <mid> --no-default-epub-cover`, run `process_epub`
//!   on it, convert the processed EPUB back to the destination extension
//!   (`ebook-convert <out_epub> <tmp_out>`), and atomically commit. All
//!   temporary files/directories are cleaned on every exit path (including the
//!   destination-sibling `.mrz_tmp` file on conversion/commit failures).
//!
//! Calibre invocation (same as Python):
//! - args for the first conversion: `ebook-convert <src> <mid> --no-default-epub-cover`
//!   (the flag is valid for EPUB output);
//! - args for the second conversion: `ebook-convert <out_epub> <tmp_out>`;
//! - timeout 1800 s, stdout/stderr captured, Windows `CREATE_NO_WINDOW`
//!   (`0x08000000`) so no console flashes; non-zero exit reports the last 400
//!   chars of stderr (or stdout, or `exit N`), truncated to 200 chars in the
//!   `ProcessResult.msg` like Python `str(e)[:200]`;
//! - timeout error message: `Calibre 转换超时`.
//!
//! GUI interaction states exposed to later nodes: `Kf8Gate::{Proceed,
//! NeedsCalibre{count}, SkipKf8{files}}` + `CALIBRE_URL` + missing message.

use std::ffi::OsString;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use crate::comic::{Options, Target};
use crate::env_tools;
use crate::epub_process::{process_epub, size_mb_of, ProcessResult, WorkDir};
use crate::html_util::{basename, split_ext};
use crate::zip_epub::commit_temp;

/// Calibre download page used by the Python dialogs.
pub const CALIBRE_URL: &str = "https://calibre-ebook.com/download_windows";
/// Exact Python `process_kf8` message when no Calibre is available.
pub const CALIBRE_MISSING_MSG: &str =
    "需要 Calibre：请在设置里指定 ebook-convert.exe，或先手动转成 EPUB 再处理";
/// Default timeout for each Calibre invocation (Python `_run(..., timeout=1800)`).
pub const CALIBRE_TIMEOUT: Duration = Duration::from_secs(1800);
/// KF8 / MOBI family extensions (Python `resize_core.EXT_KF8`).
pub const KF8_EXT: &[&str] = &[".mobi", ".azw3", ".azw", ".prc"];

/// Gate decision for a list of comic-mode files (mirrors Studio `start`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kf8Gate {
    /// No KF8 files, or Calibre is available: process everything normally.
    Proceed,
    /// Missing Calibre and at least one KF8 file: GUI shows the prompt
    /// (download page / choose "skip" / cancel); `count` is the KF8 file count.
    NeedsCalibre { count: usize },
    /// User chose to skip KF8 files while Calibre is missing: caller skips
    /// these exact paths.
    SkipKf8 { files: Vec<PathBuf> },
}

/// True when `path` ends with one of `KF8_EXT` (case-insensitive, full path
/// suffix like Python `path.lower().endswith(KF8_EXT)`).
pub fn is_kf8_path(path: &Path) -> bool {
    let low = path.to_string_lossy().to_lowercase();
    KF8_EXT.iter().any(|ext| low.ends_with(ext))
}

/// Pure Calibre gate for comic-mode processing.
pub fn kf8_gate(files: &[PathBuf], calibre_available: bool, skip_kf8: bool) -> Kf8Gate {
    let kf8: Vec<PathBuf> = files.iter().filter(|p| is_kf8_path(p)).cloned().collect();
    if kf8.is_empty() || calibre_available {
        return Kf8Gate::Proceed;
    }
    if skip_kf8 {
        Kf8Gate::SkipKf8 { files: kf8 }
    } else {
        Kf8Gate::NeedsCalibre { count: kf8.len() }
    }
}

pub(crate) enum CmdFailure {
    Timeout,
    Failed(String),
}

fn read_all<R: Read + Send + 'static>(reader: Option<R>) -> thread::JoinHandle<Vec<u8>> {
    thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut r) = reader {
            let _ = r.read_to_end(&mut buf);
        }
        buf
    })
}

pub(crate) fn tail_chars(s: &str, max: usize) -> String {
    let chars: Vec<char> = s.chars().collect();
    if chars.len() <= max {
        s.to_owned()
    } else {
        chars[chars.len() - max..].iter().collect()
    }
}

pub(crate) fn head_chars(s: &str, max: usize) -> String {
    s.chars().take(max).collect()
}

/// Run a tool with captured stdout/stderr, hidden console window on Windows and
/// the given timeout. Mirrors Python `_run`.
pub(crate) fn run_tool(
    program: &str,
    args: &[OsString],
    timeout: Duration,
) -> Result<(), CmdFailure> {
    let mut cmd = Command::new(program);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| CmdFailure::Failed(format!("无法启动 {}：{e}", program)))?;
    let out_handle = read_all(child.stdout.take());
    let err_handle = read_all(child.stderr.take());
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if started.elapsed() > timeout {
                    let _ = child.kill();
                    let _ = child.wait();
                    // Detach the reader threads: a grandchild process may still
                    // hold the pipe handles after the launcher is killed, and
                    // we must return the timeout promptly instead of joining.
                    drop(out_handle);
                    drop(err_handle);
                    return Err(CmdFailure::Timeout);
                }
                thread::sleep(Duration::from_millis(10));
            }
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                drop(out_handle);
                drop(err_handle);
                return Err(CmdFailure::Failed(e.to_string()));
            }
        }
    };
    let stdout = out_handle.join().unwrap_or_default();
    let stderr = err_handle.join().unwrap_or_default();
    if status.success() {
        return Ok(());
    }
    let err_text = String::from_utf8_lossy(&stderr).trim().to_owned();
    let out_text = String::from_utf8_lossy(&stdout).trim().to_owned();
    let mut msg = if !err_text.is_empty() {
        err_text
    } else if !out_text.is_empty() {
        out_text
    } else {
        format!("exit {}", status.code().unwrap_or(-1))
    };
    msg = tail_chars(&msg, 400);
    Err(CmdFailure::Failed(msg))
}

pub(crate) fn to_os(s: &str) -> OsString {
    OsString::from(s)
}

/// Python `os.path.splitext(dst)[0] + ".mrz_tmp" + ext` where `ext` is lowercased.
pub(crate) fn tmp_out_path(dst: &Path) -> PathBuf {
    let dst_str = dst.to_string_lossy();
    let name = basename(&dst_str);
    let (stem_name, raw_ext) = split_ext(name);
    let sep_len = dst_str.len() - name.len();
    let ext = raw_ext.to_lowercase();
    PathBuf::from(format!(
        "{}{}.mrz_tmp{}",
        &dst_str[..sep_len],
        stem_name,
        ext
    ))
}

/// Python `resize_core.process_kf8`.
pub fn process_kf8<F: FnMut(&str)>(
    src: &Path,
    dst: &Path,
    target: &Target,
    opts: &Options,
    mut log: F,
) -> ProcessResult {
    let calibre = match &opts.calibre {
        Some(s) if !s.is_empty() => Some(s.clone()),
        _ => env_tools::find_calibre(None),
    };
    process_kf8_with_calibre(src, dst, target, opts, calibre.as_deref(), &mut log)
}

/// Same as [`process_kf8`] but with an explicit resolved Calibre path
/// (`None` or empty = simulate "Calibre missing"; used by tests and callers
/// that already probed the tool).
pub fn process_kf8_with_calibre<F: FnMut(&str)>(
    src: &Path,
    dst: &Path,
    target: &Target,
    opts: &Options,
    calibre: Option<&str>,
    log: &mut F,
) -> ProcessResult {
    let Some(calibre) = calibre.filter(|s| !s.is_empty()) else {
        return ProcessResult::fail(CALIBRE_MISSING_MSG);
    };
    let work = match WorkDir::create("mrz_kf8") {
        Ok(w) => w,
        Err(e) => return ProcessResult::fail(head_chars(&e.to_string(), 200)),
    };

    let mid = work.path().join("in.epub");
    log("      Calibre 转换成 EPUB …");
    match run_tool(
        calibre,
        &[
            src.as_os_str().to_os_string(),
            mid.as_os_str().to_os_string(),
            to_os("--no-default-epub-cover"),
        ],
        CALIBRE_TIMEOUT,
    ) {
        Ok(()) => {}
        Err(CmdFailure::Timeout) => return ProcessResult::fail("Calibre 转换超时"),
        Err(CmdFailure::Failed(msg)) => return ProcessResult::fail(head_chars(&msg, 200)),
    }
    if !mid.exists() {
        return ProcessResult::fail("Calibre 转换未产出文件");
    }

    let out_epub = work.path().join("out.epub");
    let r = process_epub(&mid, &out_epub, target, opts, &mut *log);
    if !r.ok {
        return r;
    }

    let ext = split_ext(basename(&dst.to_string_lossy())).1.to_lowercase();
    log(&format!(
        "      Calibre 转回 {} …",
        ext.trim_start_matches('.').to_uppercase()
    ));
    let tmp_out = tmp_out_path(dst);
    if tmp_out.exists() {
        if let Err(e) = fs::remove_file(&tmp_out) {
            return ProcessResult::fail(head_chars(&e.to_string(), 200));
        }
    }
    let convert_back = run_tool(
        calibre,
        &[
            out_epub.as_os_str().to_os_string(),
            tmp_out.as_os_str().to_os_string(),
        ],
        CALIBRE_TIMEOUT,
    );
    match convert_back {
        Ok(()) => {}
        Err(CmdFailure::Timeout) => {
            let _ = fs::remove_file(&tmp_out);
            return ProcessResult::fail("Calibre 转换超时");
        }
        Err(CmdFailure::Failed(msg)) => {
            let _ = fs::remove_file(&tmp_out);
            return ProcessResult::fail(head_chars(&msg, 200));
        }
    }
    if !tmp_out.exists() {
        return ProcessResult::fail("Calibre 转回失败");
    }
    if let Err(e) = commit_temp(&tmp_out, dst) {
        let _ = fs::remove_file(&tmp_out);
        return ProcessResult::fail(head_chars(&e.to_string(), 200));
    }

    ProcessResult {
        ok: true,
        msg: "完成（经 Calibre 往返）".to_owned(),
        done: r.done,
        skipped: r.skipped,
        size_mb: size_mb_of(dst),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kf8_gate_matches_backend_branches() {
        let files = vec![
            PathBuf::from("book.epub"),
            PathBuf::from("novel.MOBI"),
            PathBuf::from("x.azw3"),
            PathBuf::from("readme.pdf"),
        ];
        assert_eq!(kf8_gate(&files, true, false), Kf8Gate::Proceed);
        assert_eq!(kf8_gate(&files, true, true), Kf8Gate::Proceed);
        assert_eq!(
            kf8_gate(&files, false, false),
            Kf8Gate::NeedsCalibre { count: 2 }
        );
        assert_eq!(
            kf8_gate(&files, false, true),
            Kf8Gate::SkipKf8 {
                files: vec![PathBuf::from("novel.MOBI"), PathBuf::from("x.azw3")]
            }
        );
        // no KF8 files: never needs Calibre
        let only_epub = vec![PathBuf::from("a.epub"), PathBuf::from("b.pdf")];
        assert_eq!(kf8_gate(&only_epub, false, false), Kf8Gate::Proceed);
        assert!(is_kf8_path(Path::new("dir/BOOK.mobi")));
        assert!(is_kf8_path(Path::new("a.azw")));
        assert!(!is_kf8_path(Path::new("a.epub")));
    }

    #[test]
    fn missing_calibre_returns_exact_python_message() {
        let target = Target::new(1440, 1920);
        let opts = Options::new("spline", 2);
        let mut logs: Vec<String> = Vec::new();
        let res = process_kf8_with_calibre(
            Path::new("book.mobi"),
            Path::new("out.mobi"),
            &target,
            &opts,
            None,
            &mut |m| logs.push(m.to_owned()),
        );
        assert!(!res.ok);
        assert_eq!(res.msg, CALIBRE_MISSING_MSG);
        assert_eq!(
            res.msg,
            "需要 Calibre：请在设置里指定 ebook-convert.exe，或先手动转成 EPUB 再处理"
        );
        assert_eq!((res.done, res.skipped), (0, 0));
        assert!(logs.is_empty());
    }

    #[test]
    fn tmp_out_path_matches_python_splitext_rules() {
        assert_eq!(
            tmp_out_path(Path::new("D:/x/out.mobi")),
            PathBuf::from("D:/x/out.mrz_tmp.mobi")
        );
        assert_eq!(
            tmp_out_path(Path::new("D:/x/a.b.MOBI")),
            PathBuf::from("D:/x/a.b.mrz_tmp.mobi")
        );
        assert_eq!(
            tmp_out_path(Path::new("plain.azw3")),
            PathBuf::from("plain.mrz_tmp.azw3")
        );
    }
}
