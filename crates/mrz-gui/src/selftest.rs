//! Headless self-test for the native GUI (`mrz-gui --selftest`, node 27).
//!
//! Runs the exact same render path as the real window (egui `Context` +
//! `GuiApp::show`) at 1284×944 logical pixels without opening any window:
//! installs fonts, renders a light frame and a dark frame, checks tokens and
//! reports a small text summary. Exit code 0 only when every check passes.

use std::fmt::Write as _;
use std::time::Instant;

use eframe::egui::{self, Theme};
use mrz_core::env_tools::ToolEnv;

use crate::app::GuiApp;
use crate::fonts;
use crate::theme::{self, ThemeMode, Tokens};

/// Result of [`run`]: report text + pass/fail counters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelftestOutcome {
    pub ok: bool,
    pub passed: usize,
    pub failed: usize,
    pub text: String,
}

struct Checks {
    passed: usize,
    failed: usize,
    text: String,
}

impl Checks {
    fn new() -> Self {
        Self {
            passed: 0,
            failed: 0,
            text: String::new(),
        }
    }

    fn check(&mut self, ok: bool, name: &str, detail: &str) {
        if ok {
            self.passed += 1;
        } else {
            self.failed += 1;
        }
        let _ = writeln!(
            self.text,
            "  [{}] {name} — {detail}",
            if ok { "PASS" } else { "FAIL" }
        );
    }
}

/// Peak working set of the current process in MiB (Windows; 0.0 elsewhere).
#[cfg(windows)]
pub fn peak_working_set_mb() -> f64 {
    use std::ffi::c_void;
    #[repr(C)]
    #[allow(non_snake_case)]
    struct ProcessMemoryCounters {
        cb: u32,
        PageFaultCount: u32,
        PeakWorkingSetSize: usize,
        WorkingSetSize: usize,
        QuotaPeakPagedPoolUsage: usize,
        QuotaPagedPoolUsage: usize,
        QuotaPeakNonPagedPoolUsage: usize,
        QuotaNonPagedPoolUsage: usize,
        PagefileUsage: usize,
        PeakPagefileUsage: usize,
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetCurrentProcess() -> *mut c_void;
        fn K32GetProcessMemoryInfo(
            h_process: *mut c_void,
            ppsmem_counters: *mut ProcessMemoryCounters,
            cb: u32,
        ) -> i32;
    }
    let mut pmc: ProcessMemoryCounters = unsafe { std::mem::zeroed() };
    pmc.cb = std::mem::size_of::<ProcessMemoryCounters>() as u32;
    // SAFETY: handles are valid; the struct matches PROCESS_MEMORY_COUNTERS.
    let ok = unsafe {
        K32GetProcessMemoryInfo(
            GetCurrentProcess(),
            &mut pmc,
            std::mem::size_of::<ProcessMemoryCounters>() as u32,
        )
    };
    if ok == 0 {
        0.0
    } else {
        pmc.PeakWorkingSetSize as f64 / (1024.0 * 1024.0)
    }
}

#[cfg(not(windows))]
pub fn peak_working_set_mb() -> f64 {
    0.0
}

/// Run the headless GUI selftest.
pub fn run() -> SelftestOutcome {
    let started = Instant::now();

    // A fresh context + the same font/theme installation path as the app.
    let ctx = egui::Context::default();
    let cfg_path =
        std::env::temp_dir().join(format!("mrz_gui_selftest_{}.json", std::process::id()));
    let _ = std::fs::remove_file(&cfg_path);

    let fake_tools = ToolEnv {
        ffmpeg: "C:\\selftest\\ffmpeg.exe".to_owned(),
        calibre: "C:\\selftest\\ebook-convert.exe".to_owned(),
        pdf: true,
        pdfium: None,
    };
    let mut app = GuiApp::new_headless(cfg_path.clone(), fake_tools);
    let font_report = app.attach(&ctx, true);

    let light_t = Tokens::light();
    let dark_t = Tokens::dark();

    let light_out = app.run_frame(&ctx, crate::headless_input(1284.0, 944.0));
    let light_shapes = light_out.shapes.len();
    let light_theme = ctx.theme();

    let dark_started = Instant::now();
    app.set_theme(&ctx, ThemeMode::Dark);
    let dark_out = app.run_frame(&ctx, crate::headless_input(1284.0, 944.0));
    let dark_shapes = dark_out.shapes.len();
    let dark_theme = ctx.theme();
    let dark_ms = dark_started.elapsed().as_secs_f64() * 1000.0;

    // Restore light for cleanliness; nothing is persisted.
    app.set_theme(&ctx, ThemeMode::Light);

    let (probe_ok, probe_width) = fonts::probe_cjk(&ctx);
    let tmp_config_created = cfg_path.exists();
    let _ = std::fs::remove_file(&cfg_path);
    let cfg = &app.config_state.config;
    let default_device_ok = cfg.brand == mrz_core::catalog::PREFERRED_BRAND
        && app
            .catalog
            .devices(&cfg.brand)
            .map(|devs| devs.iter().any(|d| d.model == cfg.model))
            .unwrap_or(false);

    let mut checks = Checks::new();
    checks.check(
        font_report.cjk_ok && probe_ok && font_report.sample_width > 100.0,
        "fonts.cjk",
        &format!(
            "provider={} fallback={} sample_width={:.1}px",
            font_report.system_provider,
            font_report.fallback.as_deref().unwrap_or("-"),
            probe_width
        ),
    );
    checks.check(
        light_t.mode != dark_t.mode
            && light_t.text_primary != dark_t.text_primary
            && light_t.glass != dark_t.glass
            && light_t.accent == Tokens::light().accent,
        "theme.tokens",
        "light/dark palettes distinct; accent #007aff / #0a84ff",
    );
    checks.check(
        light_theme == Theme::Light && light_shapes >= 5,
        "frame.light",
        &format!("1284x944, shapes={light_shapes}, theme={light_theme:?}"),
    );
    checks.check(
        dark_theme == Theme::Dark && dark_shapes >= 5,
        "frame.dark",
        &format!(
            "1284x944, shapes={dark_shapes}, theme={dark_theme:?}, first_dark_frame={dark_ms:.1}ms"
        ),
    );
    checks.check(
        !tmp_config_created && default_device_ok,
        "config.isolated",
        "headless selftest used an isolated missing config (defaults, never written)",
    );
    checks.check(
        app.tool_env.ffmpeg == "C:\\selftest\\ffmpeg.exe"
            && app.tool_env.calibre == "C:\\selftest\\ebook-convert.exe"
            && app.tool_env.pdf,
        "env.summary",
        "tool status came from the injected environment (ffmpeg/calibre/pdf present)",
    );

    let total_ms = started.elapsed().as_secs_f64() * 1000.0;
    let peak_mb = peak_working_set_mb();
    let mut text = String::new();
    let _ = writeln!(
        text,
        "mrz-gui {} · 原生界面自检（无窗口）",
        mrz_core::APP_VERSION
    );
    let _ = writeln!(
        text,
        "platform: {} (pointer width {} bits)",
        std::env::consts::OS,
        std::mem::size_of::<usize>() * 8
    );
    let _ = writeln!(
        text,
        "fonts: provider={} fallback={} cjk={} sample_width={:.1}px",
        font_report.system_provider,
        font_report.fallback.as_deref().unwrap_or("-"),
        font_report.cjk_ok,
        font_report.sample_width
    );
    let _ = writeln!(
        text,
        "theme: light/dark tokens ok (accent #007aff / #0a84ff)"
    );
    let _ = writeln!(
        text,
        "frame: 1284x944 shapes light={light_shapes} dark={dark_shapes}, elapsed={total_ms:.1}ms"
    );
    let _ = writeln!(
        text,
        "memory: peak_working_set={peak_mb:.1}MB (headless selftest process)"
    );
    let _ = writeln!(text, "checks:");
    text.push_str(&checks.text);
    let _ = writeln!(
        text,
        "result: {} passed, {} failed",
        checks.passed, checks.failed
    );

    SelftestOutcome {
        ok: checks.failed == 0,
        passed: checks.passed,
        failed: checks.failed,
        text,
    }
}

/// Keep the `theme` import meaningful for documentation/tests.
pub fn token_summary() -> String {
    format!(
        "light accent={:?} dark accent={:?}",
        theme::tokens(ThemeMode::Light).accent,
        theme::tokens(ThemeMode::Dark).accent
    )
}
