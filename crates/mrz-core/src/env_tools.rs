//! External tool probing and environment report (node 8).
//!
//! Since v2.2 ffmpeg is no longer used (images always go through the built-in
//! encoder), so only Calibre and PDFium are probed.
//!
//! Mirrors the Python baseline where still applicable:
//! - `resize_core.find_calibre` probe order, candidate paths, explicit config
//!   override (`calibre` config key, empty = none), `shutil.which` behaviour
//!   (PATH + PATHEXT on Windows);
//! - Studio `_env_logs` fallback messages (warn when a tool is missing);
//! - `StudioApi.redetect` semantics: re-run detection with the current config
//!   explicit paths (pure function, no cached state here).
//!
//! Rust-only PDF probe (`find_pdfium`): Python checks whether `pypdfium2` /
//! `fitz` is importable; the Rust rewrite ships a PDFium DLL. Dev builds
//! resolve the repo-vendored DLL (compile-time path), while packaged
//! single-file EXEs (`bundled-pdfium` feature, node 34) embed the DLL and
//! materialise it to `%LOCALAPPDATA%\MangaResize\runtime\pdfium\<ver>` on
//! first use; a DLL dropped next to the EXE still takes precedence. Missing
//! PDFium is a normal state: detection returns `pdf = false` and never panics.
//!
//! Every search root is a field of [`ProbeContext`], so tests can simulate
//! 「已装 / 空目录缺失 / 伪造路径」 without touching the real system directories
//! (see [`ProbeContext::sandbox`] and the unit tests at the bottom).

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::config::Config;

/// Environment variable that can point at a PDFium library explicitly (tests / portable setups).
pub const PDFIUM_ENV: &str = "MRZ_PDFIUM_PATH";
/// Test/diagnostic hook: redirect all tool probing under this directory as a
/// [`ProbeContext::sandbox`] root (manual missing-tool / fake-tool verification).
pub const PROBE_ROOT_ENV: &str = "MRZ_PROBE_ROOT";
/// PDFium build embedded into packaged single-file EXEs (node 34). Also part
/// of the per-user extraction cache path, so bumping the DLL version never
/// reuses an older extracted copy.
pub const BUNDLED_PDFIUM_VERSION: &str = "156.0.8076";

/// One log line produced by [`ToolEnv::logs`], mirroring Studio `_env_logs` levels.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnvLog {
    pub msg: String,
    /// `"muted"` / `"warn"` (same level names as Python's log events).
    pub level: &'static str,
}

/// Result of probing, semantically identical to Python's bootstrap `env` dict.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolEnv {
    /// Absolute path or `""` when not found (Python `env["calibre"]`).
    pub calibre: String,
    /// True when a PDFium library is available (Python `env["pdf"]`).
    pub pdf: bool,
    /// Resolved PDFium path when `pdf` is true (Rust detail, not in Python env).
    #[serde(skip)]
    pub pdfium: Option<String>,
}

/// Search roots used by tool probing. `from_env()` reads the real machine;
/// `sandbox()` keeps every candidate under one temp root for deterministic tests.
#[derive(Debug, Clone)]
pub struct ProbeContext {
    /// PATH-like variable (`None` / empty = no PATH search).
    pub path_env: Option<OsString>,
    /// PATHEXT for Windows executable suffix probing (`None` uses the Windows default).
    pub pathext: Option<OsString>,
    /// `%LOCALAPPDATA%`.
    pub local_appdata: Option<PathBuf>,
    /// `%USERPROFILE%` (for `~\scoop\...` and `~\AppData\Local\...`).
    pub user_home: Option<PathBuf>,
    /// Directory of the running executable (Python frozen `sys.executable` dir).
    pub exe_dir: Option<PathBuf>,
    /// Program Files roots: `[C:\Program Files, C:\Program Files (x86), D:\Program Files, E:\Program Files]`.
    pub program_files: Vec<PathBuf>,
    /// Explicit PDFium path from `MRZ_PDFIUM_PATH` (empty / `None` = skip).
    pub pdfium_env: Option<PathBuf>,
    /// Development-only fallback: repo-vendored `vendor/pdfium/pdfium.dll`
    /// (set by `from_env` when the file exists; `None` in sandboxes/packages).
    /// Packaged builds carry the DLL inside the EXE instead (node 34).
    pub vendor_pdfium: Option<PathBuf>,
    /// True when this build embeds the vendored PDFium DLL (cargo feature
    /// `bundled-pdfium`, node 34): `find_pdfium_in` then falls back to the
    /// per-user extraction cache under `local_appdata` after the EXE-dir
    /// candidates. Always `false` in sandboxes (`MRZ_PROBE_ROOT`).
    pub bundled_pdfium: bool,
}

/// Repo-vendored PDFium DLL (development / `cargo test` / `cargo run` fallback).
/// Compile-time path only exists on the build machine; packaged EXEs rely on
/// the EXE-directory / bundled embedding / PATH / explicit candidates instead.
fn dev_vendored_pdfium() -> Option<PathBuf> {
    // Node 34: a `bundled-pdfium` build embeds the DLL and must not carry the
    // build machine's repo path as a runtime fallback.
    #[cfg(feature = "bundled-pdfium")]
    {
        None
    }
    #[cfg(not(feature = "bundled-pdfium"))]
    {
        let p = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("vendor")
            .join("pdfium")
            .join(pdfium_file_name());
        p.is_file().then_some(p)
    }
}

#[cfg(feature = "bundled-pdfium")]
fn bundled_pdfium_bytes() -> &'static [u8] {
    // Node 34: embed the vendored DLL so release EXEs are single-file.
    static BYTES: &[u8] = include_bytes!("../../../vendor/pdfium/pdfium.dll");
    BYTES
}

/// Where the embedded PDFium DLL is materialised at runtime:
/// `%LOCALAPPDATA%\MangaResize\runtime\pdfium\<version>\pdfium.dll`.
pub fn bundled_pdfium_cache_path(local_appdata: &Path) -> PathBuf {
    local_appdata
        .join("MangaResize")
        .join("runtime")
        .join("pdfium")
        .join(BUNDLED_PDFIUM_VERSION)
        .join(pdfium_file_name())
}

/// Materialise embedded PDFium `bytes` into the per-user runtime cache and
/// return the cached file path (node 34).
///
/// - An existing file with the expected length is reused as-is (no hashing on
///   every probe; the cache directory is version-scoped).
/// - Otherwise the bytes are written to a PID-scoped temp file and renamed
///   over the target (atomic replace). A concurrent extractor that wins the
///   race still leaves a file of the expected length → success.
/// - Any I/O failure returns `None`; callers fall through to PATH / report
///   PDFium as missing (never panics).
#[cfg_attr(not(feature = "bundled-pdfium"), allow(dead_code))]
fn ensure_bundled_pdfium(local_appdata: &Path, bytes: &[u8]) -> Option<PathBuf> {
    if bytes.is_empty() {
        return None;
    }
    let dst = bundled_pdfium_cache_path(local_appdata);
    let usable = |p: &Path| {
        fs::metadata(p)
            .map(|m| m.is_file() && m.len() == bytes.len() as u64)
            .unwrap_or(false)
    };
    if usable(&dst) {
        return Some(dst);
    }
    let parent = dst.parent()?;
    fs::create_dir_all(parent).ok()?;
    let tmp = parent.join(format!(
        ".{}.{}.tmp",
        dst.file_name()?.to_string_lossy(),
        std::process::id()
    ));
    if fs::write(&tmp, bytes).is_err() {
        let _ = fs::remove_file(&tmp);
        return None;
    }
    if fs::rename(&tmp, &dst).is_err() {
        let _ = fs::remove_file(&tmp);
        // Another process may have materialised it while we were writing.
        if usable(&dst) {
            return Some(dst);
        }
        return None;
    }
    Some(dst)
}

impl ProbeContext {
    /// Context from the real process environment (production default).
    ///
    /// `MRZ_PROBE_ROOT` is a diagnostic/test hook: when set, detection uses
    /// [`ProbeContext::sandbox`] under that directory instead of the real
    /// machine (lets `mrz-cli --selftest` demonstrate missing/fake tools
    /// without touching system directories).
    pub fn from_env() -> Self {
        if let Some(root) = std::env::var_os(PROBE_ROOT_ENV).filter(|v| !v.is_empty()) {
            return Self::sandbox(Path::new(&root));
        }
        let env_path = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty());
        let exe_dir = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.to_path_buf()));
        let program_files = if cfg!(windows) {
            vec![
                PathBuf::from(r"C:\Program Files"),
                PathBuf::from(r"C:\Program Files (x86)"),
                PathBuf::from(r"D:\Program Files"),
                PathBuf::from(r"E:\Program Files"),
            ]
        } else {
            Vec::new()
        };
        Self {
            path_env: env_path("PATH"),
            pathext: env_path("PATHEXT"),
            local_appdata: env_path("LOCALAPPDATA").map(PathBuf::from),
            user_home: env_path("USERPROFILE")
                .or_else(|| env_path("HOME"))
                .map(PathBuf::from),
            exe_dir,
            program_files,
            pdfium_env: env_path(PDFIUM_ENV).map(PathBuf::from),
            vendor_pdfium: dev_vendored_pdfium(),
            bundled_pdfium: cfg!(feature = "bundled-pdfium"),
        }
    }

    /// Deterministic test sandbox: every search root lives under `root`,
    /// PATH is cleared, and the simulated EXE dir is `root/App`.
    /// Creating files under `root/LocalAppData/...`, `root/ProgramFiles/...`
    /// or `root/App/...` simulates installs; leaving `root` empty simulates a
    /// machine with no tools at all. `root/App/pdfium.dll` simulates a PDFium
    /// library next to the executable.
    pub fn sandbox(root: &Path) -> Self {
        let pf = |suffix: &str| root.join("ProgramFiles").join(suffix);
        Self {
            path_env: None,
            pathext: None,
            local_appdata: Some(root.join("LocalAppData")),
            user_home: Some(root.join("Home")),
            exe_dir: Some(root.join("App")),
            program_files: vec![pf("C"), pf("C86"), pf("D"), pf("E")],
            pdfium_env: None,
            vendor_pdfium: None,
            // Sandboxes simulate a bare machine: the embedded DLL is not part
            // of the simulated environment (keeps missing-tool tests honest).
            bundled_pdfium: false,
        }
    }
}

fn which_in_path(ctx: &ProbeContext, prog: &str) -> Option<String> {
    let path_env = ctx.path_env.as_ref()?;
    if path_env.is_empty() {
        return None;
    }
    let exts: Vec<String> = if cfg!(windows) {
        let raw = ctx
            .pathext
            .clone()
            .unwrap_or_else(|| OsString::from(".COM;.EXE;.BAT;.CMD"));
        raw.to_string_lossy()
            .split(';')
            .filter(|s| !s.is_empty())
            .map(|s| s.to_ascii_lowercase())
            .collect()
    } else {
        Vec::new()
    };
    for dir in std::env::split_paths(path_env) {
        if dir.as_os_str().is_empty() {
            continue;
        }
        if cfg!(windows) {
            for ext in &exts {
                let cand = dir.join(format!("{prog}{ext}"));
                if cand.is_file() {
                    return Some(cand.to_string_lossy().into_owned());
                }
            }
        } else {
            let cand = dir.join(prog);
            if cand.is_file() {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    if let Ok(meta) = cand.metadata() {
                        if meta.permissions().mode() & 0o111 == 0 {
                            continue;
                        }
                    }
                }
                return Some(cand.to_string_lossy().into_owned());
            }
        }
    }
    None
}

fn first_hit(cands: Vec<PathBuf>) -> Option<String> {
    for p in cands {
        if p.is_file() {
            return Some(p.to_string_lossy().into_owned());
        }
    }
    None
}

/// Python `resize_core.find_calibre(explicit)` with an injectable context.
pub fn find_calibre_in(ctx: &ProbeContext, explicit: Option<&str>) -> Option<String> {
    if let Some(p) = explicit {
        if !p.is_empty() && Path::new(p).is_file() {
            return Some(p.to_owned());
        }
    }
    if let Some(p) = which_in_path(ctx, "ebook-convert") {
        return Some(p);
    }
    let pf_root = |idx: usize| -> Option<PathBuf> {
        ctx.program_files
            .get(idx)
            .map(|root| root.join("Calibre2").join("ebook-convert.exe"))
    };
    let mut cands_list: Vec<PathBuf> = Vec::new();
    // Python candidate order: C:\PF, C:\PF(x86), ~\AppData\Local\Programs, D:\PF, E:\PF
    if let Some(p) = pf_root(0) {
        cands_list.push(p);
    }
    if let Some(p) = pf_root(1) {
        cands_list.push(p);
    }
    if let Some(home) = &ctx.user_home {
        cands_list.push(
            home.join("AppData")
                .join("Local")
                .join("Programs")
                .join("Calibre2")
                .join("ebook-convert.exe"),
        );
    }
    if let Some(p) = pf_root(2) {
        cands_list.push(p);
    }
    if let Some(p) = pf_root(3) {
        cands_list.push(p);
    }
    first_hit(cands_list)
}

fn pdfium_file_name() -> &'static str {
    if cfg!(windows) {
        "pdfium.dll"
    } else {
        "libpdfium.so"
    }
}

/// PDFium availability probe: explicit path, `MRZ_PDFIUM_PATH`, EXE dir
/// (`pdfium.dll`, `lib/`, `resources/`), embedded DLL extracted to the
/// per-user runtime cache (only in `bundled-pdfium` builds), dev-vendored
/// `vendor/pdfium/`, then each PATH directory.
pub fn find_pdfium_in(ctx: &ProbeContext, explicit: Option<&str>) -> Option<String> {
    let name = pdfium_file_name();
    if let Some(p) = explicit {
        if !p.is_empty() && Path::new(p).is_file() {
            return Some(p.to_owned());
        }
    }
    if let Some(p) = &ctx.pdfium_env {
        if p.is_file() {
            return Some(p.to_string_lossy().into_owned());
        }
    }
    if let Some(exe) = &ctx.exe_dir {
        for cand in [
            exe.join(name),
            exe.join("lib").join(name),
            exe.join("resources").join(name),
        ] {
            if cand.is_file() {
                return Some(cand.to_string_lossy().into_owned());
            }
        }
    }
    // Node 34: single-file EXE — materialise the embedded DLL on first use.
    #[cfg(feature = "bundled-pdfium")]
    if ctx.bundled_pdfium {
        if let Some(local) = &ctx.local_appdata {
            if let Some(cached) = ensure_bundled_pdfium(local, bundled_pdfium_bytes()) {
                return Some(cached.to_string_lossy().into_owned());
            }
        }
    }
    if let Some(vendor) = &ctx.vendor_pdfium {
        if vendor.is_file() {
            return Some(vendor.to_string_lossy().into_owned());
        }
    }
    if let Some(path_env) = &ctx.path_env {
        for dir in std::env::split_paths(path_env) {
            if dir.as_os_str().is_empty() {
                continue;
            }
            let cand = dir.join(name);
            if cand.is_file() {
                return Some(cand.to_string_lossy().into_owned());
            }
        }
    }
    None
}

/// Real-environment convenience wrappers (same call shapes as Python).
pub fn find_calibre(explicit: Option<&str>) -> Option<String> {
    find_calibre_in(&ProbeContext::from_env(), explicit)
}

/// Real-environment PDFium library path (explicit/MRZ_PDFIUM_PATH/EXE dir/dev vendor/PATH).
pub fn find_pdfium(explicit: Option<&str>) -> Option<String> {
    find_pdfium_in(&ProbeContext::from_env(), explicit)
}

/// Python `resize_core.probe_pdf_renderer()` analogue (PDFium library present).
pub fn probe_pdf_renderer() -> bool {
    probe_pdf_renderer_in(&ProbeContext::from_env())
}

pub fn probe_pdf_renderer_in(ctx: &ProbeContext) -> bool {
    find_pdfium_in(ctx, None).is_some()
}

impl ToolEnv {
    /// Real-environment detection with the optional config override.
    pub fn detect(calibre_override: Option<&str>) -> Self {
        Self::detect_with(&ProbeContext::from_env(), calibre_override, None)
    }

    /// Detection under an injectable context (tests / sandbox).
    pub fn detect_with(
        ctx: &ProbeContext,
        calibre_override: Option<&str>,
        pdfium_override: Option<&str>,
    ) -> Self {
        let calibre = find_calibre_in(ctx, calibre_override).unwrap_or_default();
        let pdfium = find_pdfium_in(ctx, pdfium_override);
        Self {
            calibre,
            pdf: pdfium.is_some(),
            pdfium,
        }
    }

    /// Python `core.find_calibre(cfg.get("calibre") or None)` equivalent.
    pub fn from_config(cfg: &Config) -> Self {
        let cal = if cfg.calibre.is_empty() {
            None
        } else {
            Some(cfg.calibre.as_str())
        };
        Self::detect(cal)
    }

    /// Studio `redetect()` semantics: recompute from the current config's
    /// explicit paths (no cached values used). Pure & side-effect free.
    pub fn redetect(&self, cfg: &Config) -> Self {
        Self::from_config(cfg)
    }

    /// Studio `_env_logs` lines (header line belongs to the GUI / bootstrap layer).
    pub fn logs(&self) -> Vec<EnvLog> {
        let mut out = Vec::new();
        if self.calibre.is_empty() {
            out.push(EnvLog {
                msg: "未找到 Calibre：MOBI / AZW3 无法处理，加入这类文件时会提示。".to_owned(),
                level: "warn",
            });
        } else {
            out.push(EnvLog {
                msg: format!("Calibre：{}", self.calibre),
                level: "muted",
            });
        }
        if !self.pdf {
            out.push(EnvLog {
                msg: "缺少 PDF 组件（PDFium），PDF 无法处理。".to_owned(),
                level: "warn",
            });
        }
        out
    }

    /// Compact status used in self-test reports / logs: `calibre=..., pdf=...`.
    pub fn summary(&self) -> String {
        format!(
            "calibre={}, pdf={}",
            if self.calibre.is_empty() {
                "missing"
            } else {
                "found"
            },
            if self.pdf { "true" } else { "false" }
        )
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
                "mrz_node8_{}_{}_{}",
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

    fn touch(path: &Path) -> PathBuf {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create parent");
        }
        fs::write(path, b"fake tool").expect("write fake tool");
        path.to_path_buf()
    }

    fn same_path(actual: &str, expected: &Path) -> bool {
        actual
            .replace('\\', "/")
            .eq_ignore_ascii_case(&expected.to_string_lossy().replace('\\', "/"))
    }

    #[test]
    fn missing_tools_in_empty_sandbox_never_panic_and_log_fallbacks() {
        let td = TempDir::new("missing");
        let ctx = ProbeContext::sandbox(td.path());
        let env = ToolEnv::detect_with(&ctx, None, None);
        assert_eq!(env.calibre, "");
        assert!(!env.pdf);
        assert_eq!(env.pdfium, None);
        assert_eq!(env.summary(), "calibre=missing, pdf=false");

        let logs = env.logs();
        assert_eq!(logs.len(), 2);
        assert_eq!(logs[0].level, "warn");
        assert_eq!(
            logs[0].msg,
            "未找到 Calibre：MOBI / AZW3 无法处理，加入这类文件时会提示。"
        );
        assert_eq!(logs[1].level, "warn");
        assert_eq!(logs[1].msg, "缺少 PDF 组件（PDFium），PDF 无法处理。");
    }

    #[test]
    fn installed_layout_is_found_via_localappdata_and_program_files() {
        let td = TempDir::new("installed");
        let root = td.path();
        let ctx = ProbeContext::sandbox(root);
        let cal = touch(&root.join("ProgramFiles/C/Calibre2/ebook-convert.exe"));

        let env = ToolEnv::detect_with(&ctx, None, None);
        assert!(same_path(&env.calibre, &cal), "calibre={}", env.calibre);
        // LocalAppData/pdfium.dll would not be a probe location; PDF only via
        // explicit / MRZ_PDFIUM_PATH / EXE dir / PATH.
        assert!(!env.pdf);
        let logs = env.logs();
        assert_eq!(logs[0].level, "muted");
        assert_eq!(logs[0].msg, format!("Calibre：{}", env.calibre));
        assert_eq!(logs[1].level, "warn"); // PDF missing still warns
    }

    #[test]
    fn config_override_paths_win_and_invalid_ones_fall_through() {
        let td = TempDir::new("override");
        let root = td.path();
        let ctx = ProbeContext::sandbox(root);
        let auto_cal = touch(&root.join("ProgramFiles/C/Calibre2/ebook-convert.exe"));
        let explicit_cal = touch(&root.join("custom/my-ebook-convert.exe"));

        // valid explicit path overrides auto-detected one
        let env = ToolEnv::detect_with(&ctx, Some(&explicit_cal.to_string_lossy()), None);
        assert!(
            same_path(&env.calibre, &explicit_cal),
            "calibre={}",
            env.calibre
        );

        // forged / missing / directory explicit paths are ignored -> auto-detected
        let missing = root.join("no-such-tool.exe").to_string_lossy().into_owned();
        let dir = root.join("custom").to_string_lossy().into_owned();
        let env = ToolEnv::detect_with(&ctx, Some(&missing), None);
        assert!(
            same_path(&env.calibre, &auto_cal),
            "calibre={}",
            env.calibre
        );

        // forged explicit path with nothing auto-detected -> missing (no panic)
        let empty = TempDir::new("override-empty");
        let ctx2 = ProbeContext::sandbox(empty.path());
        let env = ToolEnv::detect_with(&ctx2, Some(&dir), Some(&dir));
        assert_eq!(env.calibre, "");
        assert!(!env.pdf);
    }

    #[test]
    fn path_search_precedes_fallback_candidates() {
        let td = TempDir::new("path");
        let root = td.path();
        let mut ctx = ProbeContext::sandbox(root);
        let bin = root.join("bin");
        let _fallback = touch(&root.join("Home/AppData/Local/Programs/Calibre2/ebook-convert.exe"));
        let via_path = touch(&bin.join("ebook-convert.exe"));
        ctx.path_env = Some(OsString::from(bin.to_string_lossy().into_owned()));
        let env = ToolEnv::detect_with(&ctx, None, None);
        assert!(
            same_path(&env.calibre, &via_path),
            "calibre={}",
            env.calibre
        );
    }

    #[test]
    fn pdfium_probe_scenarios() {
        let td = TempDir::new("pdfium");
        let root = td.path();
        // 1) explicit path -> available
        let explicit = touch(&root.join("dll/my-pdfium.dll"));
        let empty_td = TempDir::new("pdfium-empty");
        let ctx = ProbeContext::sandbox(empty_td.path());
        let env = ToolEnv::detect_with(&ctx, None, Some(&explicit.to_string_lossy()));
        assert!(env.pdf);
        assert_eq!(
            env.pdfium.as_deref(),
            Some(explicit.to_string_lossy().as_ref())
        );
        // PDF true means no PDF warning line
        assert!(env.logs().iter().all(|l| !l.msg.contains("PDF")));

        // 2) env override path (MRZ_PDFIUM_PATH equivalent)
        let mut ctx_env = ProbeContext::sandbox(empty_td.path());
        ctx_env.pdfium_env = Some(explicit.clone());
        assert!(probe_pdf_renderer_in(&ctx_env));

        // 3) candidate next to the EXE (pdfium.dll on Windows)
        let exe_dir = root.join("app");
        let dll = touch(&exe_dir.join(pdfium_file_name()));
        let mut ctx_exe = ProbeContext::sandbox(empty_td.path());
        ctx_exe.exe_dir = Some(exe_dir);
        assert!(probe_pdf_renderer_in(&ctx_exe));
        assert_eq!(
            find_pdfium_in(&ctx_exe, None),
            Some(dll.to_string_lossy().into_owned())
        );

        // 4) empty sandbox -> missing
        let missing = ToolEnv::detect_with(&ctx, None, None);
        assert!(!missing.pdf);
        assert_eq!(missing.pdfium, None);
    }

    #[test]
    fn from_config_and_redetect_use_config_overrides() {
        let td = TempDir::new("cfg");
        let root = td.path();
        let cfg = Config::default();
        assert_eq!(cfg.calibre, "");
        // Empty config fields mean "no explicit override" (Python `or None`).
        let env = ToolEnv::detect(None);
        let redetected = env.redetect(&cfg);
        assert_eq!(redetected.calibre, env.calibre);
        assert_eq!(redetected.pdf, env.pdf);

        // Config path override works when the path is a real file.
        let fake = touch(&root.join("cfg-ebook-convert.exe"));
        let cfg2 = Config {
            calibre: fake.to_string_lossy().into_owned(),
            ..Config::default()
        };
        let env2 = env.redetect(&cfg2);
        assert!(same_path(&env2.calibre, &fake), "calibre={}", env2.calibre);

        // Invalid calibre override falls back to auto detection (not the fake path).
        let cfg3 = Config {
            calibre: root
                .join("does-not-exist.exe")
                .to_string_lossy()
                .into_owned(),
            ..Config::default()
        };
        let env3 = env.redetect(&cfg3);
        assert_ne!(env3.calibre, cfg3.calibre);
    }

    #[test]
    fn real_environment_detection_is_safe_and_serializes_env() {
        let env = ToolEnv::detect(None);
        let json = serde_json::to_value(&env).expect("serialize env");
        let obj = json.as_object().expect("env is object");
        assert_eq!(obj.len(), 2, "calibre + pdf (ffmpeg removed in v2.2)");
        assert_eq!(
            obj["calibre"],
            serde_json::Value::String(env.calibre.clone())
        );
        assert_eq!(obj["pdf"], serde_json::Value::Bool(env.pdf));
        assert!(env.calibre.is_empty() || Path::new(&env.calibre).is_file());
    }

    #[test]
    fn bundled_pdfium_extraction_is_atomic_and_reuses_cache() {
        // Node 34: single-file EXE cache logic (payload synthetic here; the
        // real bundled build extracts the vendored PDFium DLL).
        let td = TempDir::new("bundled");
        let local = td.path().join("LocalAppData");
        let payload = b"fake pdfium dll payload";
        let p1 = ensure_bundled_pdfium(&local, payload).expect("extract");
        assert_eq!(p1, bundled_pdfium_cache_path(&local));
        assert_eq!(p1.file_name().unwrap(), "pdfium.dll");
        assert!(p1.to_string_lossy().contains("MangaResize"));
        assert!(p1.to_string_lossy().contains(BUNDLED_PDFIUM_VERSION));
        assert_eq!(fs::read(&p1).unwrap(), payload);

        // Existing cache with the expected length is reused (no rewrite) and
        // no temp file is left behind.
        let stamp = fs::metadata(&p1).unwrap().modified().unwrap();
        let p2 = ensure_bundled_pdfium(&local, payload).expect("reuse");
        assert_eq!(p1, p2);
        assert_eq!(fs::metadata(&p2).unwrap().modified().unwrap(), stamp);
        let leftovers: Vec<_> = fs::read_dir(p1.parent().unwrap())
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty(), "temp files left: {leftovers:?}");

        // Wrong-length cache is rewritten atomically with the new payload.
        let payload2 = b"new longer pdfium payload bytes";
        let p3 = ensure_bundled_pdfium(&local, payload2).expect("rewrite");
        assert_eq!(fs::read(&p3).unwrap(), payload2);

        // Unwritable / blocked cache location and empty payload -> None.
        let blocked = td.path().join("blocked");
        fs::write(&blocked, b"x").unwrap();
        assert_eq!(ensure_bundled_pdfium(&blocked, payload), None);
        assert_eq!(ensure_bundled_pdfium(&local, b""), None);

        // Sandbox / default dev probes never enable the bundled path.
        assert!(!ProbeContext::sandbox(td.path()).bundled_pdfium);
    }
}
